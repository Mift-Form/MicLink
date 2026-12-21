//! Floating UI: create-channel / create-output / add-app menus, the channel editor (Apps, Audio effects) and Settings.
use crate::theme::{caption, glyph_at, glyph_button, icon_tile, p, tile_hue, Glyph};
use crate::{kind_of, App, Job, Pending, Popup, Target};
use eframe::egui::{self, Align, Align2, Color32, Layout, RichText, Sense, Vec2};
use miclink_core::autostart;
use miclink_core::config::{AppRef, BandCfg, BandKind, FxCfg, SourceKind};
use miclink_core::EngineHandle;

fn is_virtual(name: &str) -> bool { name.contains("MicLink") || name.contains("Virtual Audio") }

/// One selectable row inside a menu: glyph + label (+ muted detail).
fn menu_row(ui: &mut egui::Ui, glyph: Glyph, label: &str, detail: Option<&str>) -> egui::Response {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() { ui.painter().rect_filled(rect, 4.0, c.tile_hover); }
    glyph_at(ui, rect.left_center() + Vec2::new(18.0, 0.0), glyph, c.muted);
    ui.painter().text(rect.left_center() + Vec2::new(38.0, 0.0), Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), c.text);
    if let Some(d) = detail { ui.painter().text(rect.right_center() - Vec2::new(10.0, 0.0), Align2::RIGHT_CENTER, d, egui::FontId::proportional(12.0), c.muted); }
    resp
}

fn section(ui: &mut egui::Ui, title: &str) {
    let c = p(ui);
    ui.add_space(4.0);
    ui.label(RichText::new(title).size(12.0).color(c.muted));
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, c.tile_border));
    ui.add_space(4.0);
}

fn matches(q: &str, s: &str) -> bool { q.is_empty() || s.to_lowercase().contains(&q.to_lowercase()) }

/// Floating menu at `pos`; returns its rect so the caller can close it on an outside click.
fn popup_area(ctx: &egui::Context, id: &str, pos: egui::Pos2, width: f32, anchor_above: bool, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    let c = pal_of(ctx);
    let mut area = egui::Area::new(egui::Id::new(id)).order(egui::Order::Foreground).constrain(true);
    area = if anchor_above { area.pivot(Align2::LEFT_BOTTOM).fixed_pos(pos) } else { area.fixed_pos(pos) };
    area.show(ctx, |ui| {
        egui::Frame::new().fill(c.tile).stroke(egui::Stroke::new(1.0, c.tile_border)).corner_radius(8.0).inner_margin(8.0).show(ui, |ui| {
            ui.set_width(width);
            add(ui);
        });
    }).response.rect
}

fn pal_of(ctx: &egui::Context) -> crate::theme::Pal { crate::theme::pal(ctx.theme() == egui::Theme::Dark) }

fn search_box(ui: &mut egui::Ui, q: &mut String) {
    let r = ui.add(egui::TextEdit::singleline(q).hint_text("Search").desired_width(f32::INFINITY));
    if ui.ctx().memory(|m| m.focused().is_none()) { r.request_focus(); }
}

pub fn draw(app: &mut App, ctx: &egui::Context, pend: &mut Pending) {
    app.refresh_apps();
    draw_popups(app, ctx, pend);
    draw_settings(app, ctx, pend);
    draw_editor(app, ctx, pend);
}

fn draw_popups(app: &mut App, ctx: &egui::Context, pend: &mut Pending) {
    let Some(po) = app.popup else { return };
    let mut close = false;
    let rect = match po {
        Popup::Channel(pos) => popup_area(ctx, "popup_channel", pos, 340.0, true, |ui| {
            let q = &mut app.create_query;
            search_box(ui, q);
            let q = app.create_query.clone();
            egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                let mics: Vec<&String> = app.in_names.iter().filter(|n| !is_virtual(n) && matches(&q, n)).collect();
                if !mics.is_empty() { section(ui, "Input devices"); }
                for n in mics { if menu_row(ui, Glyph::Mic, n, None).clicked() { pend.new_device_channel = Some(n.clone()); close = true; } }
                let apps: Vec<_> = app.apps_active.iter().filter(|a| matches(&q, &a.name)).collect();
                if !apps.is_empty() { section(ui, "Active apps"); }
                for a in apps {
                    if menu_row(ui, Glyph::Apps, &a.name, None).clicked() {
                        pend.jobs.push(Job::AddChannelCable { name: a.name.clone(), apps: vec![AppRef { exe: a.exe.clone(), name: a.name.clone() }], edit: false });
                        close = true;
                    }
                }
                let outs: Vec<&String> = app.out_names.iter().filter(|n| !is_virtual(n) && matches(&q, n)).collect();
                if !outs.is_empty() { section(ui, "Playback devices (capture what plays on them)"); }
                for n in outs { if menu_row(ui, Glyph::Monitor, n, None).clicked() { pend.new_loopback_channel = Some(n.clone()); close = true; } }
            });
            section(ui, "New");
            if menu_row(ui, Glyph::Plus, "Add empty channel", None).clicked() {
                pend.jobs.push(Job::AddChannelCable { name: "New channel".into(), apps: vec![], edit: true });
                close = true;
            }
        }),
        Popup::Output(pos) => popup_area(ctx, "popup_output", pos, 340.0, false, |ui| {
            let q = &mut app.create_query;
            search_box(ui, q);
            let q = app.create_query.clone();
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                let outs: Vec<&String> = app.out_names.iter().filter(|n| !is_virtual(n) && matches(&q, n)).collect();
                if !outs.is_empty() { section(ui, "Output devices"); }
                for n in outs { if menu_row(ui, Glyph::Headphones, n, None).clicked() { pend.new_output_device = Some(n.clone()); close = true; } }
            });
            section(ui, "New");
            if menu_row(ui, Glyph::Plus, "Add empty output", None).clicked() {
                pend.jobs.push(Job::AddOutputCable { name: "New output".into() });
                close = true;
            }
        }),
        Popup::AddApp(pos) => popup_area(ctx, "popup_app", pos, 340.0, true, |ui| {
            let q = &mut app.app_query;
            search_box(ui, q);
            let q = app.app_query.clone();
            let Some(Target::Channel(ci)) = app.edit_open else { close = true; return };
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                let sets: [(&str, Vec<_>); 2] = [
                    ("Active apps", app.apps_active.iter().filter(|a| matches(&q, &a.name)).cloned().collect()),
                    ("Running apps", app.apps_running.iter().filter(|a| matches(&q, &a.name)).cloned().collect()),
                ];
                for (title, list) in sets {
                    if list.is_empty() { continue; }
                    section(ui, title);
                    for a in list {
                        if menu_row(ui, Glyph::Apps, &a.name, None).clicked() {
                            if let Some(ch) = app.cfg.channels.get_mut(ci) {
                                if !ch.apps.iter().any(|x| x.exe == a.exe) { ch.apps.push(AppRef { exe: a.exe.clone(), name: a.name.clone() }); }
                            }
                            pend.router_dirty = true; pend.live = true; close = true;
                        }
                    }
                }
            });
        }),
    };
    let clicked_away = ctx.input(|i| i.pointer.primary_clicked()) && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !rect.contains(p));
    if close || clicked_away || ctx.input(|i| i.key_pressed(egui::Key::Escape)) { app.popup = None; }
}

fn draw_settings(app: &mut App, ctx: &egui::Context, pend: &mut Pending) {
    if !app.settings_open { return; }
    let mut open = true;
    egui::Window::new("Settings").open(&mut open).collapsible(false).resizable(false).default_width(340.0).show(ctx, |ui| {
        if ui.checkbox(&mut app.autostart, "Start with Windows").changed() {
            let r = if app.autostart {
                std::env::current_exe().map(|e| format!("\"{}\"", e.display())).map_err(Into::into).and_then(|c| autostart::enable(&c))
            } else { autostart::disable() };
            if let Err(e) = r { app.error = Some(format!("autostart: {e}")); app.autostart = !app.autostart; }
            app.cfg.autostart = app.autostart; pend.live = true;
        }
        if ui.checkbox(&mut app.cfg.auto_update, "Update automatically").changed() { pend.live = true; }
        ui.add_space(4.0);
        let st = app.upd.lock().unwrap().0.clone();
        ui.horizontal(|ui| {
            caption(ui, format!("Version {}{}", miclink_core::update::VERSION, if st.is_empty() { String::new() } else { format!(" · {st}") }));
            if ui.button("Check for updates").clicked() { let _ = app.upd_check.send(()); }
        });
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Restart audio engine").clicked() { pend.structural = true; }
            if app.xruns > 0 { caption(ui, format!("{} glitches so far", app.xruns)); }
        });
        if let Some(e) = app.router.last_error() { caption(ui, format!("App routing: {e}")); }
    });
    if !open { app.settings_open = false; }
}

/// Source picker for plain input channels (microphones first, then playback devices captured as loopback).
fn in_combo(ui: &mut egui::Ui, id: &str, kind: &mut SourceKind, dev: &mut Option<String>, ins: &[String], outs: &[String]) -> bool {
    let (bk, bd) = (*kind, dev.clone());
    let label = match (&*kind, &*dev) { (SourceKind::Capture, None) => "Default microphone".to_string(), (SourceKind::Capture, Some(d)) => d.clone(), (SourceKind::Loopback, None) => "Default playback".into(), (SourceKind::Loopback, Some(d)) => format!("Playback: {d}") };
    egui::ComboBox::from_id_salt(id).width(320.0).selected_text(RichText::new(label).size(13.0)).show_ui(ui, |ui| {
        caption(ui, "Inputs");
        if ui.selectable_label(*kind == SourceKind::Capture && dev.is_none(), "Default microphone").clicked() { *kind = SourceKind::Capture; *dev = None; }
        for n in ins.iter().filter(|n| !is_virtual(n)) { if ui.selectable_label(*kind == SourceKind::Capture && dev.as_deref() == Some(n), n).clicked() { *kind = SourceKind::Capture; *dev = Some(n.clone()); } }
        ui.separator();
        caption(ui, "Playback devices (what plays on them)");
        for n in outs.iter().filter(|n| !is_virtual(n)) { if ui.selectable_label(*kind == SourceKind::Loopback && dev.as_deref() == Some(n), n).clicked() { *kind = SourceKind::Loopback; *dev = Some(n.clone()); } }
    });
    *kind != bk || *dev != bd
}

fn out_combo(ui: &mut egui::Ui, id: &str, cur: &mut Option<String>, names: &[String]) -> bool {
    let before = cur.clone();
    let label = cur.clone().unwrap_or_else(|| "System default".into());
    egui::ComboBox::from_id_salt(id).width(320.0).selected_text(RichText::new(label).size(13.0)).show_ui(ui, |ui| {
        ui.selectable_value(cur, None, "System default");
        for n in names.iter().filter(|n| !is_virtual(n)) { ui.selectable_value(cur, Some(n.clone()), n); }
    });
    *cur != before
}

fn drag(ui: &mut egui::Ui, label: &str, v: &mut f32, r: std::ops::RangeInclusive<f32>) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| { ui.label(label); ch = ui.add(egui::DragValue::new(v).range(r).speed(0.1)).drag_stopped(); });
    ch
}

/// Effects list (live: no engine restart).
fn fx_tab(ui: &mut egui::Ui, fx: &mut Vec<FxCfg>, engine: Option<&EngineHandle>, t: Target, id: &str, plugins: &[miclink_core::vst3::PluginEntry], pend: &mut Pending, err: &mut Option<String>) {
    let kind = kind_of(t);
    let mut remove = None;
    if fx.is_empty() { caption(ui, "No effects yet. Add one below."); }
    for (i, e) in fx.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let name = match e {
                FxCfg::Gain { .. } => "Gain".to_string(), FxCfg::Eq { .. } => "EQ".into(), FxCfg::Gate { .. } => "Gate".into(), FxCfg::Compressor { .. } => "Compressor".into(),
                FxCfg::Vst3 { path, .. } => format!("VST3 · {}", std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy()),
            };
            ui.label(RichText::new(name).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if glyph_button(ui, Glyph::Trash, None, "Remove effect").clicked() { remove = Some(i); }
                if matches!(e, FxCfg::Vst3 { .. }) && ui.small_button("Open editor").clicked() { pend.plugin_editor = Some((t, i)); }
            });
        });
        let mut ch = false;
        match e {
            FxCfg::Gain { db } => { ch |= drag(ui, "Gain (dB)", db, -60.0..=24.0); }
            FxCfg::Gate { threshold_db, release_ms } => { ch |= drag(ui, "Threshold (dB)", threshold_db, -90.0..=0.0); ch |= drag(ui, "Release (ms)", release_ms, 10.0..=1000.0); }
            FxCfg::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => {
                ch |= drag(ui, "Threshold (dB)", threshold_db, -60.0..=0.0); ch |= drag(ui, "Ratio", ratio, 1.0..=20.0);
                ch |= drag(ui, "Attack (ms)", attack_ms, 0.1..=200.0); ch |= drag(ui, "Release (ms)", release_ms, 10.0..=1000.0); ch |= drag(ui, "Makeup (dB)", makeup_db, 0.0..=24.0);
            }
            FxCfg::Eq { bands } => {
                for (bi, b) in bands.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt(("band", i, bi)).selected_text(format!("{:?}", b.kind)).width(96.0).show_ui(ui, |ui| {
                            for k in [BandKind::LowShelf, BandKind::Peak, BandKind::HighShelf, BandKind::HighPass, BandKind::LowPass] { ch |= ui.selectable_value(&mut b.kind, k, format!("{k:?}")).changed(); }
                        });
                        ch |= ui.add(egui::DragValue::new(&mut b.freq).range(20.0..=20000.0).suffix(" Hz").speed(5.0)).drag_stopped();
                        ch |= ui.add(egui::DragValue::new(&mut b.gain_db).range(-18.0..=18.0).suffix(" dB").speed(0.1)).drag_stopped();
                        ch |= ui.add(egui::DragValue::new(&mut b.q).range(0.2..=10.0).prefix("Q ").speed(0.02)).drag_stopped();
                    });
                }
                if ui.small_button("Add band").clicked() { bands.push(BandCfg { kind: BandKind::Peak, freq: 1000.0, gain_db: 0.0, q: 1.0 }); ch = true; }
            }
            FxCfg::Vst3 { .. } => {}
        }
        if ch { if let Some(h) = engine { if let Err(x) = h.fx_replace(kind, id, i, e) { *err = Some(x.to_string()); } } pend.live = true; }
        ui.separator();
    }
    if let Some(i) = remove {
        fx.remove(i);
        if let Some(h) = engine { let _ = h.fx_remove(kind, id, i); }
        pend.live = true;
    }
    let mut add: Option<FxCfg> = None;
    ui.horizontal_wrapped(|ui| {
        caption(ui, "Add");
        if ui.button("EQ").clicked() { add = Some(FxCfg::Eq { bands: vec![BandCfg { kind: BandKind::HighPass, freq: 80.0, gain_db: 0.0, q: 0.707 }, BandCfg { kind: BandKind::Peak, freq: 3000.0, gain_db: 3.0, q: 1.0 }] }); }
        if ui.button("Gate").clicked() { add = Some(FxCfg::Gate { threshold_db: -50.0, release_ms: 150.0 }); }
        if ui.button("Compressor").clicked() { add = Some(FxCfg::Compressor { threshold_db: -18.0, ratio: 3.0, attack_ms: 10.0, release_ms: 120.0, makeup_db: 3.0 }); }
        if ui.button("Gain").clicked() { add = Some(FxCfg::Gain { db: 0.0 }); }
        ui.menu_button("VST3 plugin", |ui| {
            if plugins.is_empty() { ui.label("No .vst3 plugins found in Common Files/VST3"); }
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for pl in plugins { if ui.button(&pl.name).clicked() { add = Some(FxCfg::Vst3 { path: pl.path.to_string_lossy().into_owned(), state: None }); ui.close(); } }
            });
        });
    });
    if let Some(a) = add {
        match engine.map(|h| h.fx_add(kind, id, &a)) { Some(Err(x)) => *err = Some(x.to_string()), _ => { fx.push(a); pend.live = true; } }
    }
}

fn draw_editor(app: &mut App, ctx: &egui::Context, pend: &mut Pending) {
    let Some(t) = app.edit_open else { return };
    let valid = match t { Target::Channel(i) => i < app.cfg.channels.len(), Target::Mix(i) => i < app.cfg.mixes.len() };
    if !valid { app.edit_open = None; return; }
    let c = pal_of(ctx);
    let dark = ctx.theme() == egui::Theme::Dark;
    let mut close = false;
    let mut remove = false;
    let mut add_app_at: Option<egui::Pos2> = None;
    let mut err: Option<String> = None;
    let mut route_dirty = false;
    let App { cfg, engine, plugins, in_names, out_names, apps_active, apps_running, edit_tab, .. } = &mut *app;
    let is_category = matches!(t, Target::Channel(i) if cfg.channels[i].cable.is_some());
    let first_tab = match t { Target::Channel(_) if is_category => "Apps", Target::Channel(_) => "Source", Target::Mix(_) => "Device" };
    let (hue, glyph) = match t {
        Target::Channel(i) => (tile_hue(i, dark), if is_category { Glyph::Apps } else if cfg.channels[i].kind == SourceKind::Loopback { Glyph::Monitor } else { Glyph::Mic }),
        Target::Mix(i) => (c.text, if cfg.mixes[i].cable.is_some() { Glyph::Apps } else { Glyph::Headphones }),
    };
    let ink = if matches!(t, Target::Mix(_)) { c.bg } else { Color32::from_rgb(0x1B, 0x1B, 0x1B) };
    egui::Window::new("editor").title_bar(false).resizable(false).collapsible(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).fixed_size([780.0, 460.0]).show(ctx, |ui| {
        ui.horizontal_top(|ui| {
            // ---- left: name, big icon, remove
            ui.allocate_ui_with_layout(Vec2::new(300.0, 428.0), Layout::top_down(Align::Min), |ui| {
                let name = match t { Target::Channel(i) => &mut cfg.channels[i].name, Target::Mix(i) => &mut cfg.mixes[i].name };
                if ui.add(egui::TextEdit::singleline(name).desired_width(300.0).font(egui::TextStyle::Button)).changed() { pend.live = true; }
                ui.add_space(24.0);
                ui.vertical_centered(|ui| { icon_tile(ui, 168.0, hue, glyph, ink.gamma_multiply(0.55)); });
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let b = ui.add(egui::Button::new(RichText::new("   Remove").color(c.danger)).fill(c.danger_tile));
                    glyph_at(ui, b.rect.left_center() + Vec2::new(14.0, 0.0), Glyph::Trash, c.danger);
                    if b.clicked() { remove = true; }
                });
            });
            ui.add_space(12.0);
            // ---- right: tabs
            ui.allocate_ui_with_layout(Vec2::new(440.0, 428.0), Layout::top_down(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(edit_tab, 0usize, first_tab);
                    ui.selectable_value(edit_tab, 1usize, "Audio effects");
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| { if glyph_button(ui, Glyph::Close, None, "Close").clicked() { close = true; } });
                });
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    if *edit_tab == 1 {
                        let (id, fx) = match t { Target::Channel(i) => (cfg.channels[i].id.clone(), &mut cfg.channels[i].fx), Target::Mix(i) => (cfg.mixes[i].id.clone(), &mut cfg.mixes[i].fx) };
                        fx_tab(ui, fx, engine.as_ref(), t, &id, plugins, pend, &mut err);
                        return;
                    }
                    match t {
                        Target::Channel(i) if is_category => {
                            let ch = &mut cfg.channels[i];
                            if ch.apps.is_empty() { caption(ui, "No apps yet. Add apps and their sound plays in this channel."); }
                            let mut rm = None;
                            for (ai, a) in ch.apps.iter().enumerate() {
                                let running = apps_active.iter().chain(apps_running.iter()).any(|x| x.exe == a.exe);
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                                    glyph_at(ui, r.center(), Glyph::Apps, c.muted);
                                    ui.label(RichText::new(&a.name).size(14.0));
                                    if !running { caption(ui, "(Unavailable)"); }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if glyph_button(ui, Glyph::Trash, None, "Remove app").clicked() { rm = Some(ai); } });
                                });
                            }
                            if let Some(ai) = rm { ch.apps.remove(ai); route_dirty = true; pend.live = true; }
                            ui.add_space(8.0);
                            let b = ui.add_sized([ui.available_width(), 36.0], egui::Button::new("      Add app"));
                            glyph_at(ui, b.rect.center() - Vec2::new(34.0, 0.0), Glyph::Plus, c.text);
                            if b.clicked() { add_app_at = Some(b.rect.left_top() + Vec2::new(0.0, -6.0)); }
                        }
                        Target::Channel(i) => {
                            let ch = &mut cfg.channels[i];
                            caption(ui, "Source");
                            if in_combo(ui, "edit_in", &mut ch.kind, &mut ch.device, in_names, out_names) { pend.structural = true; }
                        }
                        Target::Mix(i) => {
                            let m = &mut cfg.mixes[i];
                            if let Some(cb) = &m.cable {
                                caption(ui, format!("Virtual output. Apps such as OBS or Discord can record from \"Microphone ({})\".", cb.name));
                            } else {
                                caption(ui, "Plays on");
                                if out_combo(ui, "edit_out", &mut m.device, out_names) { pend.structural = true; }
                            }
                        }
                    }
                });
            });
        });
    });
    if err.is_some() { app.error = err; }
    if route_dirty { pend.router_dirty = true; }
    if let Some(pos) = add_app_at { pend.popup = Some(Popup::AddApp(pos)); }
    if remove { pend.remove = Some(t); }
    else if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.popup.is_none() { app.edit_open = None; pend.live = true; }
}
