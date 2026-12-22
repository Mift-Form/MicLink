//! Floating UI: menus (create channel / output / add app), the channel editor and Settings.
//! Dialogs are opaque (own colour, border, dimmed backdrop) and animate in; effects get one hue each.
use crate::theme::{appear, caption, ease, fx_color, toggle, glyph_at, glyph_button, lerp_color, p, paint_texture, param_row, param_slider, reveal, tile_hue, unfold, Glyph, Pal};
use crate::{kind_of, App, Pending, Popup, Target};
use eframe::egui::{self, Align, Align2, Color32, Layout, Pos2, Rect, RichText, Sense, Stroke, TextureId, Vec2};
use miclink_core::autostart;
use miclink_core::config::{AppRef, BandCfg, BandKind, FxCfg, SourceKind};
use miclink_core::plugin::Format;
use miclink_core::EngineHandle;

fn is_virtual(name: &str) -> bool { name.contains("MicLink") || name.contains("Virtual Audio") }
fn matches(q: &str, s: &str) -> bool { q.is_empty() || s.to_lowercase().contains(&q.to_lowercase()) }
fn pal_of(ctx: &egui::Context) -> Pal { crate::theme::pal(ctx.theme() == egui::Theme::Dark) }

/// Opaque dialog frame that fades in.
pub fn dialog_frame(c: &Pal, t: f32) -> egui::Frame {
    egui::Frame::new().fill(c.elevated.gamma_multiply(t)).stroke(Stroke::new(1.0, c.tile_border.gamma_multiply(t))).corner_radius(20.0).inner_margin(22.0)
}

/// One selectable row inside a menu: icon + label (+ muted detail). Hover fades in.
fn menu_row(ui: &mut egui::Ui, tex: Option<TextureId>, glyph: Glyph, label: &str, detail: Option<&str>) -> egui::Response {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered(), 0.12);
    ui.painter().rect_filled(rect, 10.0, c.tile_hover.gamma_multiply(hv));
    let icon_c = rect.left_center() + Vec2::new(22.0, 0.0);
    match tex {
        Some(t) => paint_texture(ui.painter(), t, Rect::from_center_size(icon_c, Vec2::splat(22.0)), 1.0),
        None => glyph_at(ui, icon_c, glyph, c.muted),
    }
    ui.painter().text(rect.left_center() + Vec2::new(44.0, 0.0), Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), c.text);
    if let Some(d) = detail { ui.painter().text(rect.right_center() - Vec2::new(12.0, 0.0), Align2::RIGHT_CENTER, d, egui::FontId::proportional(12.0), c.muted); }
    resp
}

fn section(ui: &mut egui::Ui, title: &str) {
    let c = p(ui);
    ui.add_space(6.0);
    ui.label(RichText::new(title).size(12.0).color(c.muted));
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, c.tile_border));
    ui.add_space(4.0);
}

/// Floating menu at `pos`, fading and sliding in; returns its rect.
/// A click raises whatever it lands on: without this, the backdrop clicked to close one dialog would cover the next
/// one, dimming it and swallowing its clicks.
fn keep_above_scrim<R>(ctx: &egui::Context, window: Option<egui::InnerResponse<R>>) {
    if let Some(w) = window { ctx.move_to_top(w.response.layer_id); }
}

fn popup_area(ctx: &egui::Context, id: &str, pos: Pos2, width: f32, above: bool, add: impl FnOnce(&mut egui::Ui)) -> Rect {
    let c = pal_of(ctx);
    let t = appear(ctx, egui::Id::unique(("popup_in", id)), 0.26);
    let key = egui::Id::unique(("popup_rect", id));
    let last: Option<Rect> = ctx.data(|d| d.get_temp(key));
    let mut area = egui::Area::new(egui::Id::unique(id)).order(egui::Order::Foreground).constrain(true);
    area = if above { area.pivot(Align2::LEFT_BOTTOM).fixed_pos(pos) } else { area.fixed_pos(pos) };
    let rect = area.show(ctx, |ui| {
        // unrolls away from the button that opened it
        if let Some(r) = last.filter(|_| t < 1.0) {
            let mut clip = r.expand(2.0);
            if above { clip.min.y = r.bottom() - r.height() * t; } else { clip.max.y = r.top() + r.height() * t; }
            ui.set_clip_rect(clip);
            ui.set_opacity((t * 2.0).min(1.0));
        }
        egui::Frame::new().fill(c.elevated).stroke(Stroke::new(1.0, c.tile_border)).corner_radius(16.0).inner_margin(8.0).show(ui, |ui| {
            ui.set_width(width);
            add(ui);
        });
    }).response.rect;
    ctx.data_mut(|d| d.insert_temp(key, rect));
    rect
}

fn search_box(ui: &mut egui::Ui, q: &mut String) {
    let r = ui.add(egui::TextEdit::singleline(q).hint_text("Search").desired_width(f32::INFINITY));
    if ui.ctx().memory(|m| m.focused().is_none()) { r.request_focus(); }
}

pub fn draw(app: &mut App, ctx: &egui::Context, pend: &mut Pending) {
    app.refresh_apps();
    crate::sounds::draw_add(app, ctx);
    draw_editor(app, ctx, pend);
    draw_popups(app, ctx, pend);
    draw_settings(app, ctx, pend);
    draw_error(app, ctx);
}

/// Problems appear at the bottom, above everything else (a dialog may be open), until dismissed.
fn draw_error(app: &mut App, ctx: &egui::Context) {
    let id = egui::Id::unique("error_toast");
    let Some(e) = app.error.clone() else { return };
    let c = pal_of(ctx);
    let t = appear(ctx, id, 0.2);
    let w = (ctx.content_rect().width() - 80.0).min(560.0);
    egui::Area::new(egui::Id::unique("error_toast_area")).order(egui::Order::Tooltip).anchor(Align2::CENTER_BOTTOM, [0.0, -20.0 + (1.0 - t) * 12.0]).show(ctx, |ui| {
        ui.set_opacity(t);
        egui::Frame::new().fill(c.elevated).stroke(Stroke::new(1.0, c.danger)).corner_radius(12.0).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
            ui.set_width(w);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(w - 40.0, 28.0), Layout::left_to_right(Align::Center), |ui| { ui.set_min_width(w - 40.0); ui.add(egui::Label::new(RichText::new(e).size(13.0).color(c.text)).wrap()); });
                if glyph_button(ui, Glyph::Close, None, "Dismiss").clicked() { app.error = None; }
            });
        });
    });
}

fn app_icons(app: &mut App, ctx: &egui::Context, list: &[miclink_core::policy::AppInfo]) -> Vec<Option<TextureId>> {
    list.iter().map(|a| app.icon(ctx, &a.path)).collect()
}

fn draw_popups(app: &mut App, ctx: &egui::Context, pend: &mut Pending) {
    let Some(po) = app.popup else { return };
    let active = app.apps_active.clone();
    let running = app.apps_running.clone();
    let active_icons = app_icons(app, ctx, &active);
    let running_icons = app_icons(app, ctx, &running);
    let mut close = false;
    let rect = match po {
        // above "Add input" when there is room for the whole list, otherwise below it
        Popup::Channel(pos) => { let above = pos.y > ctx.content_rect().center().y + 60.0; popup_area(ctx, "popup_channel", if above { pos } else { pos + Vec2::new(0.0, 58.0) }, 360.0, above, |ui| {
            search_box(ui, &mut app.create_query);
            let q = app.create_query.clone();
            // the list scrolls, so that with the search box and "New" the menu fits without covering the button
            let room = if above { 300.0 } else { (ctx.content_rect().bottom() - pos.y - 58.0 - 150.0).clamp(150.0, 300.0) };
            egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                let mics: Vec<&String> = app.in_names.iter().filter(|n| !is_virtual(n) && matches(&q, n)).collect();
                if !mics.is_empty() { section(ui, "Input devices"); }
                for n in mics { if menu_row(ui, None, Glyph::Mic, n, None).clicked() { pend.new_device_channel = Some(n.clone()); close = true; } }
                let apps: Vec<usize> = (0..active.len()).filter(|&i| matches(&q, &active[i].name)).collect();
                if !apps.is_empty() { section(ui, "Active apps"); }
                for i in apps {
                    let a = &active[i];
                    if menu_row(ui, active_icons[i], Glyph::Apps, &a.name, None).clicked() {
                        pend.add_channel = Some((a.name.clone(), vec![AppRef { exe: a.exe.clone(), name: a.name.clone(), path: Some(a.path.clone()) }], false));
                        close = true;
                    }
                }
            });
            section(ui, "New");
            if menu_row(ui, None, Glyph::Plus, "Add empty channel", None).clicked() { pend.add_channel = Some(("New channel".into(), vec![], true)); close = true; }
        }) }
        Popup::Output(pos) => popup_area(ctx, "popup_output", pos, 360.0, false, |ui| {
            search_box(ui, &mut app.create_query);
            let q = app.create_query.clone();
            egui::ScrollArea::vertical().max_height(320.0).min_scrolled_height(320.0).show(ui, |ui| {
                let outs: Vec<&String> = app.out_names.iter().filter(|n| !is_virtual(n) && matches(&q, n)).collect();
                if !outs.is_empty() { section(ui, "Output devices"); }
                for n in outs { if menu_row(ui, None, Glyph::Headphones, n, None).clicked() { pend.new_output_device = Some(n.clone()); close = true; } }
            });
            section(ui, "New");
            if menu_row(ui, None, Glyph::Plus, "Add empty output", None).clicked() { pend.add_output = Some("New output".into()); close = true; }
        }),
        Popup::AddApp(pos) => popup_area(ctx, "popup_app", pos, 360.0, true, |ui| {
            search_box(ui, &mut app.app_query);
            let q = app.app_query.clone();
            let Some(Target::Channel(ci)) = app.edit_open else { close = true; return };
            let mut picked: Option<AppRef> = None;
            egui::ScrollArea::vertical().max_height(340.0).min_scrolled_height(340.0).show(ui, |ui| {
                for (title, list, icons) in [("Active apps", &active, &active_icons), ("Running apps", &running, &running_icons)] {
                    let idx: Vec<usize> = (0..list.len()).filter(|&i| matches(&q, &list[i].name)).collect();
                    if idx.is_empty() { continue; }
                    section(ui, title);
                    for i in idx {
                        if menu_row(ui, icons[i], Glyph::Apps, &list[i].name, None).clicked() { picked = Some(AppRef { exe: list[i].exe.clone(), name: list[i].name.clone(), path: Some(list[i].path.clone()) }); }
                    }
                }
            });
            if let Some(a) = picked {
                if let Some(ch) = app.cfg.channels.get_mut(ci) { if !ch.apps.iter().any(|x| x.exe == a.exe) { ch.apps.push(a); } }
                pend.router_dirty = true; pend.live = true; close = true;
            }
        }),
        Popup::Emoji(pos) => { let above = pos.y > ctx.content_rect().center().y; popup_area(ctx, "popup_emoji", if above { pos - Vec2::new(0.0, 6.0) } else { pos + Vec2::new(0.0, 40.0) }, 308.0, above, |ui| {
            search_box(ui, &mut app.create_query);
            ui.add_space(4.0);
            close |= crate::sounds::emoji_menu(app, ui);
        }) }
        // above its button, or below it when there is more room there
        Popup::AddEffect(pos) => { let above = pos.y > ctx.content_rect().center().y; popup_area(ctx, "popup_effect", if above { pos } else { pos + Vec2::new(0.0, 52.0) }, 380.0, above, |ui| {
            search_box(ui, &mut app.app_query);
            let q = app.app_query.clone();
            let dark = ctx.theme() == egui::Theme::Dark;
            let room = (ctx.content_rect().height() - 330.0).max(360.0);
            egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                let built: [(&str, &str, FxCfg); 4] = [
                    ("eq", "Equalizer", FxCfg::Eq { bands: vec![BandCfg { kind: BandKind::HighPass, freq: 80.0, gain_db: 0.0, q: 0.707 }, BandCfg { kind: BandKind::Peak, freq: 3000.0, gain_db: 3.0, q: 1.0 }] }),
                    ("gate", "Noise gate", FxCfg::Gate { threshold_db: -50.0, release_ms: 150.0 }),
                    ("comp", "Compressor", FxCfg::Compressor { threshold_db: -18.0, ratio: 3.0, attack_ms: 10.0, release_ms: 120.0, makeup_db: 3.0 }),
                    ("gain", "Gain", FxCfg::Gain { db: 0.0 }),
                ];
                let shown: Vec<_> = built.into_iter().filter(|(_, n, _)| matches(&q, n)).collect();
                if !shown.is_empty() { section(ui, "Built-in"); }
                for (k, n, cfg) in shown {
                    if fx_row(ui, fx_color(k, dark), n, fx_hint(k)).clicked() { pend.add_effect = Some(cfg); close = true; }
                }
                for (format, title) in [(Format::Vst3, "VST3 plugins"), (Format::Vst2, "VST2 plugins")] {
                    let list: Vec<_> = app.plugins.plugins.iter().filter(|pl| pl.format == format && matches(&q, &pl.name)).collect();
                    if !list.is_empty() { section(ui, title); }
                    for pl in list {
                        if fx_row(ui, fx_color("vst", dark), &pl.name, "").on_hover_text(pl.path.to_string_lossy()).clicked() { pend.add_effect = Some(FxCfg::plugin(format, pl.path.to_string_lossy().into_owned())); close = true; }
                    }
                }
                ui.add_space(6.0);
                if menu_row(ui, None, Glyph::Folder, "Add a VST2 folder", None).on_hover_text("VST3 plugins are found by themselves. VST2 plugins can be in any folder.").clicked() { pend.pick_folder = true; }
                if app.plugins.skipped_32bit > 0 { caption(ui, format!("{} 32-bit plugins cannot be used: MicLink is 64-bit.", app.plugins.skipped_32bit)); }
            });
        }) }
    };
    let clicked_away = ctx.input(|i| i.pointer.primary_clicked()) && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !rect.contains(p));
    if close || clicked_away || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.popup = None;
    }
}

fn draw_settings(app: &mut App, ctx: &egui::Context, pend: &mut Pending) {
    if !app.settings_open { return; }
    let c = pal_of(ctx);
    let t = appear(ctx, egui::Id::unique("settings_in"), 0.18);
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.popup.is_none() && app.edit_open.is_none();
    egui::Window::new("settings").title_bar(false).resizable(false).collapsible(false)
        .anchor(Align2::CENTER_CENTER, [0.0, (1.0 - t) * 12.0]).fixed_size([420.0, 0.0]).frame(dialog_frame(&c, t)).show(ctx, |ui| {
        ui.set_opacity(t);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Settings").strong().size(18.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if glyph_button(ui, Glyph::Close, None, "Close").clicked() { close = true; } });
        });
        ui.add_space(8.0);
        let mut auto = app.autostart;
        if toggle(ui, &mut auto, "Start with Windows") {
            let r = if auto {
                std::env::current_exe().map(|e| format!("\"{}\"", e.display())).map_err(Into::into).and_then(|c| autostart::enable(&c))
            } else { autostart::disable() };
            match r { Ok(()) => { app.autostart = auto; app.cfg.autostart = auto; pend.live = true; } Err(e) => app.error = Some(format!("autostart: {e}")) }
        }
        if toggle(ui, &mut app.cfg.auto_update, "Update automatically") { pend.live = true; }
        ui.add_space(6.0);
        let y = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, c.tile_border));
        ui.add_space(10.0);
        let st = app.upd.lock().unwrap().0.clone();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("MicLink {}", miclink_core::update::VERSION)).size(14.0));
                caption(ui, if st.is_empty() { "Updates are checked at start and every 6 hours".to_string() } else { st });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if ui.button("Check now").clicked() { let _ = app.upd_check.send(()); } });
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Audio engine").size(14.0));
                caption(ui, if app.xruns > 0 { format!("{} glitches so far", app.xruns) } else { "Running without glitches".to_string() });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if ui.button("Restart").clicked() { pend.structural = true; } });
        });
        if let Some(e) = app.router.last_error() { ui.add_space(6.0); caption(ui, format!("App routing: {e}")); }
    });
    if close { app.settings_open = false; }
}

/// Source picker for plain input channels (microphones first, then playback devices captured as loopback).
fn in_combo(ui: &mut egui::Ui, id: &str, kind: &mut SourceKind, dev: &mut Option<String>, ins: &[String], outs: &[String]) -> bool {
    let (bk, bd) = (*kind, dev.clone());
    let label = match (&*kind, &*dev) { (SourceKind::Capture, None) => "Default microphone".to_string(), (SourceKind::Capture, Some(d)) => d.clone(), (SourceKind::Loopback, None) => "Default playback".into(), (SourceKind::Loopback, Some(d)) => format!("Playback: {d}") };
    egui::ComboBox::from_id_salt(id).width(380.0).selected_text(RichText::new(label).size(13.0)).show_ui(ui, |ui| { unfold(ui);
        // an input is a source that feeds the mixer: only capture devices belong here (playback devices are outputs)
        caption(ui, "Input devices");
        if ui.selectable_label(*kind == SourceKind::Capture && dev.is_none(), "Default microphone").clicked() { *kind = SourceKind::Capture; *dev = None; }
        for n in ins.iter().filter(|n| !is_virtual(n)) { if ui.selectable_label(*kind == SourceKind::Capture && dev.as_deref() == Some(n), n).clicked() { *kind = SourceKind::Capture; *dev = Some(n.clone()); } }
        let _ = outs;
    });
    *kind != bk || *dev != bd
}

fn out_combo(ui: &mut egui::Ui, id: &str, cur: &mut Option<String>, names: &[String]) -> bool {
    let before = cur.clone();
    let label = cur.clone().unwrap_or_else(|| "System default".into());
    egui::ComboBox::from_id_salt(id).width(380.0).selected_text(RichText::new(label).size(13.0)).show_ui(ui, |ui| { unfold(ui);
        ui.selectable_value(cur, None, "System default");
        for n in names.iter().filter(|n| !is_virtual(n)) { ui.selectable_value(cur, Some(n.clone()), n); }
    });
    *cur != before
}

/// Underlined tab bar; the underline fades between tabs.
fn tabs(ui: &mut egui::Ui, current: &mut usize, labels: &[&str]) {
    let c = p(ui);
    for (i, l) in labels.iter().enumerate() {
        let g = ui.painter().layout_no_wrap(l.to_string(), egui::FontId::proportional(14.0), c.text);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 28.0, 34.0), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() { *current = i; }
        let t = ease(ui.ctx(), resp.id.with("sel"), *current == i, 0.18);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, l, egui::FontId::proportional(14.0), lerp_color(c.muted, c.text, t));
        let w = (rect.width() - 20.0) * t;
        ui.painter().rect_filled(Rect::from_center_size(Pos2::new(rect.center().x, rect.bottom() - 2.0), Vec2::new(w, 2.0)), 1.0, c.accent);
    }
}

fn card_frame(c: &Pal) -> egui::Frame { egui::Frame::new().fill(c.card).stroke(Stroke::new(1.0, c.tile_border)).corner_radius(14.0).inner_margin(egui::Margin::symmetric(12, 10)) }

fn fx_kind(e: &FxCfg) -> (&'static str, String) {
    match e {
        FxCfg::Gain { .. } => ("gain", "Gain".into()),
        FxCfg::Eq { .. } => ("eq", "Equalizer".into()),
        FxCfg::Gate { .. } => ("gate", "Noise gate".into()),
        FxCfg::Compressor { .. } => ("comp", "Compressor".into()),
        FxCfg::Vst3 { path, .. } | FxCfg::Vst2 { path, .. } => ("vst", std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned()),
    }
}

/// EQ response plot: log frequency axis 20 Hz - 20 kHz, +-18 dB.
fn eq_plot(ui: &mut egui::Ui, bands: &[BandCfg], col: Color32) {
    let c = p(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 120.0), Sense::hover());
    ui.painter().rect_filled(rect, 6.0, c.elevated);
    let fx = |f: f32| rect.left() + (f / 20.0).ln() / (1000.0f32).ln() * rect.width();
    let dy = |db: f32| rect.center().y - db.clamp(-18.0, 18.0) / 18.0 * (rect.height() / 2.0 - 8.0);
    for f in [100.0, 1000.0, 10000.0] { ui.painter().vline(fx(f), rect.y_range(), Stroke::new(1.0, c.tile_border)); }
    for db in [-12.0, 0.0, 12.0] { ui.painter().hline(rect.x_range(), dy(db), Stroke::new(1.0, if db == 0.0 { c.muted.gamma_multiply(0.5) } else { c.tile_border })); }
    let pts: Vec<Pos2> = (0..=120).map(|i| { let f = 20.0 * (1000.0f32).powf(i as f32 / 120.0); Pos2::new(fx(f), dy(miclink_core::dsp::eq_response_db(bands, 48000.0, f))) }).collect();
    ui.painter().add(egui::Shape::line(pts, Stroke::new(2.0, col)));
    for b in bands {
        let y = dy(miclink_core::dsp::eq_response_db(std::slice::from_ref(b), 48000.0, b.freq) + 0.0);
        let _ = y;
        ui.painter().circle_filled(Pos2::new(fx(b.freq.clamp(20.0, 20000.0)), dy(miclink_core::dsp::eq_response_db(bands, 48000.0, b.freq))), 4.5, col);
    }
    for (f, l) in [(100.0, "100"), (1000.0, "1k"), (10000.0, "10k")] { ui.painter().text(Pos2::new(fx(f) + 3.0, rect.bottom() - 3.0), Align2::LEFT_BOTTOM, l, egui::FontId::proportional(10.0), c.muted); }
}

/// One-line description shown next to each effect in the add menu.
fn fx_hint(k: &str) -> &'static str {
    match k { "eq" => "Shape the tone", "gate" => "Cut background noise", "comp" => "Even out loudness", "gain" => "Volume trim", _ => "" }
}

/// Menu row for an effect: its colour dot, name and a short hint.
fn fx_row(ui: &mut egui::Ui, col: Color32, label: &str, detail: &str) -> egui::Response {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered(), 0.12);
    ui.painter().rect_filled(rect, 10.0, c.tile_hover.gamma_multiply(hv));
    ui.painter().circle_filled(rect.left_center() + Vec2::new(22.0, 0.0), 5.0, col);
    ui.painter().text(rect.left_center() + Vec2::new(44.0, 0.0), Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), c.text);
    if !detail.is_empty() { ui.painter().text(rect.right_center() - Vec2::new(12.0, 0.0), Align2::RIGHT_CENTER, detail, egui::FontId::proportional(12.0), c.muted); }
    resp
}

/// Effects of one strip, laid out like the apps list: one card per effect with an on/off switch,
/// click a card to open its controls, and a "+ Add effect" button that opens a menu.
/// Returns where the add menu should open, if the button was pressed.
fn fx_tab(ui: &mut egui::Ui, fx: &mut Vec<FxCfg>, fx_on: &mut Vec<bool>, engine: Option<&EngineHandle>, t: Target, id: &str,
          expanded: &mut std::collections::HashSet<(String, usize)>, dark: bool, pend: &mut Pending, err: &mut Option<String>) -> Option<Pos2> {
    let c = p(ui);
    let kind = kind_of(t);
    fx_on.resize(fx.len(), true);
    let mut remove = None;
    if fx.is_empty() { caption(ui, "No effects yet. Add one to shape this sound."); }
    for i in 0..fx.len() {
        let (k, mut name) = fx_kind(&fx[i]);
        let plugin = fx[i].as_plugin().and_then(|f| engine?.fx_plugin(kind, id, i, f.1)).filter(|h| !h.is_down());
        if let Some(h) = &plugin { if !h.name.is_empty() { name = h.name.clone(); } }
        let loading = pend.loading_or_rebuilding;
        let col = fx_color(k, dark);
        let key = (id.to_string(), i);
        let open = expanded.contains(&key);
        let mut ch = false;
        reveal(ui, egui::Id::unique(("fxcard", id, i, k)), |ui| {
            card_frame(&c).show(ui, |ui| {
                ui.set_width(ui.available_width());
                // header: dot, name, then switch / chevron / trash on the right (same slots on every card)
                let (hr, hresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
                let hresp = hresp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if hresp.clicked() { if open { expanded.remove(&key); } else { expanded.insert(key.clone()); } }
                let dim = if fx_on[i] { 1.0 } else { 0.45 };
                ui.painter().circle_filled(hr.left_center() + Vec2::new(8.0, 0.0), 5.0, col.gamma_multiply(dim));
                ui.painter().text(hr.left_center() + Vec2::new(26.0, 0.0), Align2::LEFT_CENTER, &name, egui::FontId::proportional(14.5), c.text.gamma_multiply(dim));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(hr).layout(Layout::right_to_left(Align::Center)));
                if glyph_button(&mut child, Glyph::Trash, None, "Remove effect").clicked() { remove = Some(i); }
                let mut on = fx_on[i];
                if crate::theme::switch(&mut child, &mut on, col) {
                    fx_on[i] = on;
                    if let Some(h) = engine { let _ = h.fx_set_enabled(kind, id, i, on); }
                    pend.live = true;
                }
                if plugin.is_some() && glyph_button(&mut child, Glyph::Window, None, "Open the plugin's window").clicked() { pend.plugin_window = Some((t, i)); }
                if fx[i].as_plugin().is_some() && plugin.is_none() && !loading { ui.painter().text(hr.right_center() - Vec2::new(160.0, 0.0), Align2::RIGHT_CENTER, "Not loaded", egui::FontId::proportional(12.0), c.danger); }
                glyph_at(&child, hr.right_center() - Vec2::new(142.0, 0.0), if open { Glyph::ChevronUp } else { Glyph::Chevron }, c.muted);
                let mut body = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), egui::Id::unique(("fxbody", id, i)), false);
                body.set_open(open);
                body.show_body_unindented(ui, |ui| {
                    ui.add_space(6.0);
                    ui.scope(|ui| {
                        ui.set_opacity(dim.max(0.6));
                        match &mut fx[i] {
                            FxCfg::Gain { db } => { ch |= param_slider(ui, "Gain", db, -60.0, 24.0, "dB", col, false); }
                            FxCfg::Gate { threshold_db, release_ms } => {
                                ch |= param_slider(ui, "Threshold", threshold_db, -90.0, 0.0, "dB", col, false);
                                ch |= param_slider(ui, "Release", release_ms, 10.0, 1000.0, "ms", col, true);
                            }
                            FxCfg::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => {
                                ch |= param_slider(ui, "Threshold", threshold_db, -60.0, 0.0, "dB", col, false);
                                ch |= param_slider(ui, "Ratio", ratio, 1.0, 20.0, ":1", col, false);
                                ch |= param_slider(ui, "Attack", attack_ms, 0.1, 200.0, "ms", col, true);
                                ch |= param_slider(ui, "Release", release_ms, 10.0, 1000.0, "ms", col, true);
                                ch |= param_slider(ui, "Makeup gain", makeup_db, 0.0, 24.0, "dB", col, false);
                            }
                            FxCfg::Eq { bands } => {
                                eq_plot(ui, bands, col);
                                let mut rm_band = None;
                                for (bi, b) in bands.iter_mut().enumerate() {
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        caption(ui, format!("Band {}", bi + 1));
                                        egui::ComboBox::from_id_salt(("band", id, i, bi)).selected_text(format!("{:?}", b.kind)).width(110.0).show_ui(ui, |ui| { unfold(ui);
                                            for kd in [BandKind::LowShelf, BandKind::Peak, BandKind::HighShelf, BandKind::HighPass, BandKind::LowPass] { ch |= ui.selectable_value(&mut b.kind, kd, format!("{kd:?}")).changed(); }
                                        });
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if glyph_button(ui, Glyph::Close, None, "Remove band").clicked() { rm_band = Some(bi); } });
                                    });
                                    ch |= param_slider(ui, "Frequency", &mut b.freq, 20.0, 20000.0, "Hz", col, true);
                                    if matches!(b.kind, BandKind::Peak | BandKind::LowShelf | BandKind::HighShelf) { ch |= param_slider(ui, "Gain", &mut b.gain_db, -18.0, 18.0, "dB", col, false); }
                                    ch |= param_slider(ui, "Q", &mut b.q, 0.2, 10.0, "", col, false);
                                }
                                if let Some(bi) = rm_band { bands.remove(bi); ch = true; }
                                if ui.button("Add band").clicked() { bands.push(BandCfg { kind: BandKind::Peak, freq: 1000.0, gain_db: 0.0, q: 1.0 }); ch = true; }
                            }
                            FxCfg::Vst3 { .. } | FxCfg::Vst2 { .. } => {
                                // still loading looks like nothing; only a plugin that failed says so
                                if plugin.is_none() && !loading { caption(ui, "This plugin could not be loaded. Sound passes through unchanged."); return; }
                                let b = ui.add_sized([ui.available_width(), 36.0], egui::Button::new("      Open the plugin's window"));
                                glyph_at(ui, b.rect.center() - Vec2::new(92.0, 0.0), Glyph::Window, col);
                                if b.clicked() { pend.plugin_window = Some((t, i)); }
                                if let Some(h) = &plugin { plugin_params(ui, h, &(kind, id.to_string(), i), col, pend); }
                            }
                        }
                    });
                });
            });
        });
        if ch { if let Some(h) = engine { if let Err(x) = h.fx_replace(kind, id, i, &fx[i]) { *err = Some(x.to_string()); } } pend.live = true; }
        ui.add_space(2.0);
    }
    if let Some(i) = remove {
        fx.remove(i);
        if i < fx_on.len() { fx_on.remove(i); }
        expanded.retain(|(sid, _)| sid != id);
        if let Some(h) = engine { let _ = h.fx_remove(kind, id, i); }
        pend.fx_removed = Some((kind, id.to_string()));
        pend.live = true;
    }
    ui.add_space(6.0);
    let b = ui.add_sized([ui.available_width(), 40.0], egui::Button::new("      Add effect"));
    glyph_at(ui, b.rect.center() - Vec2::new(40.0, 0.0), Glyph::Plus, c.accent);
    if b.clicked() { Some(b.rect.left_top() + Vec2::new(0.0, -6.0)) } else { None }
}

fn draw_editor(app: &mut App, ctx: &egui::Context, pend: &mut Pending) {
    let Some(t) = app.edit_open else { return };
    if let Target::Cell(ci, mi) = t { return draw_cell_editor(app, ctx, pend, ci, mi); }
    let valid = match t { Target::Channel(i) => i < app.cfg.channels.len(), Target::Mix(i) | Target::Cell(_, i) => i < app.cfg.mixes.len() };
    if !valid { app.edit_open = None; return; }
    let c = pal_of(ctx);
    let dark = ctx.theme() == egui::Theme::Dark;
    let key = match t { Target::Channel(i) => ("ch", i), Target::Mix(i) | Target::Cell(_, i) => ("mx", i) };
    let anim_id = egui::Id::unique(("editor_in", key));
    let t_in = appear(ctx, anim_id, 0.2);

    // dimmed backdrop: the matrix behind no longer competes with the dialog; clicking it closes
    let screen = ctx.content_rect();
    let scrim = egui::Area::new(egui::Id::unique("scrim")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(((if dark { 150.0 } else { 90.0 }) * t_in) as u8));
        resp
    }).inner;

    let apps_list: Vec<AppRef> = match t { Target::Channel(i) => app.cfg.channels[i].apps.clone(), _ => vec![] };
    let icon_ids: Vec<Option<TextureId>> = apps_list.iter().map(|a| a.path.clone().and_then(|p| app.icon(ctx, &p))).collect();
    let running: Vec<String> = app.apps_active.iter().chain(app.apps_running.iter()).map(|a| a.exe.clone()).collect();

    let mut close = scrim.clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.popup.is_none();
    let mut remove = false;
    let mut add_app_at: Option<Pos2> = None;
    let mut add_fx_at: Option<Pos2> = None;
    let mut err: Option<String> = None;
    let mut route_dirty = false;
    let App { cfg, engine, in_names, out_names, edit_tab, fx_expanded, sounds, page, .. } = &mut *app;
    let is_category = matches!(t, Target::Channel(i) if cfg.channels[i].cable.is_some() || cfg.channels[i].pending);
    let is_board = matches!(t, Target::Channel(i) if cfg.channels[i].soundboard);
    let first_tab = match t { Target::Channel(_) if is_board => "Sounds", Target::Channel(_) if is_category => "Apps", Target::Channel(_) => "Source", Target::Mix(_) | Target::Cell(..) => "Device" };
    let (hue, glyph, kind_text) = match t {
        Target::Channel(i) => (tile_hue(cfg.channel_hues()[i] as usize, dark), if is_board { Glyph::Wave } else if is_category { Glyph::Apps } else if cfg.channels[i].kind == SourceKind::Loopback { Glyph::Monitor } else { Glyph::Mic }, if is_board { "Soundboard" } else if is_category { "Category" } else { "Input" }),
        Target::Mix(i) | Target::Cell(_, i) => (c.text, if cfg.mixes[i].cable.is_some() { Glyph::Apps } else { Glyph::Headphones }, if cfg.mixes[i].cable.is_some() { "Virtual output" } else { "Output" }),
    };
    let ink = if matches!(t, Target::Mix(_) | Target::Cell(..)) { c.bg } else { Color32::from_rgb(0x1B, 0x1B, 0x1B) };
    let first_icon = icon_ids.first().copied().flatten();

    let window = egui::Window::new("editor").title_bar(false).resizable(false).collapsible(false)
        .anchor(Align2::CENTER_CENTER, [0.0, (1.0 - t_in) * 14.0]).fixed_size([860.0, 520.0]).frame(dialog_frame(&c, t_in)).show(ctx, |ui| {
        ui.set_opacity(t_in);
        ui.horizontal_top(|ui| {
            // ================= left: identity
            ui.allocate_ui_with_layout(Vec2::new(300.0, 480.0), Layout::top_down(Align::Min), |ui| {
                let name = match t { Target::Channel(i) => &mut cfg.channels[i].name, Target::Mix(i) | Target::Cell(_, i) => &mut cfg.mixes[i].name };
                if ui.add(egui::TextEdit::singleline(name).desired_width(300.0).font(egui::FontId::proportional(16.0)).margin(egui::Margin::symmetric(12, 8))).changed() { pend.live = true; }
                caption(ui, kind_text);
                ui.add_space(22.0);
                // identity: the app's own icon straight on the dialog (no second container), else a flat hue tile
                let (rect, _) = ui.allocate_exact_size(Vec2::new(300.0, 150.0), Sense::hover());
                let tile_r = Rect::from_center_size(rect.center(), Vec2::splat(132.0));
                match first_icon {
                    Some(tex) => paint_texture(ui.painter(), tex, tile_r, 1.0),
                    None => { ui.painter().rect_filled(tile_r, 34.0, hue); crate::theme::glyph_scaled(ui, tile_r.center(), glyph, ink.gamma_multiply(0.6), 4.2); }
                }
                ui.add_space(22.0);
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let b = ui.add(egui::Button::new(RichText::new("     Remove").color(c.danger)).fill(c.danger_tile).min_size(Vec2::new(120.0, 34.0)));
                    glyph_at(ui, b.rect.left_center() + Vec2::new(20.0, 0.0), Glyph::Trash, c.danger);
                    if b.clicked() { remove = true; }
                });
            });
            ui.add_space(16.0);
            // ================= right: tabs
            ui.allocate_ui_with_layout(Vec2::new(480.0, 480.0), Layout::top_down(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    tabs(ui, edit_tab, &[first_tab, "Audio effects"]);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| { if glyph_button(ui, Glyph::Close, None, "Close").clicked() { close = true; } });
                });
                let y = ui.cursor().top();
                ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, c.tile_border));
                ui.add_space(8.0);
                egui::ScrollArea::vertical().id_salt(("editor_scroll", *edit_tab)).auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded).show(ui, |ui| {
                    if *edit_tab == 1 {
                        let (id, fx, fx_on) = match t { Target::Channel(i) => { let c0 = &mut cfg.channels[i]; (c0.id.clone(), &mut c0.fx, &mut c0.fx_on) } Target::Mix(i) | Target::Cell(_, i) => { let m0 = &mut cfg.mixes[i]; (m0.id.clone(), &mut m0.fx, &mut m0.fx_on) } };
                        add_fx_at = fx_tab(ui, fx, fx_on, engine.as_deref(), t, &id, fx_expanded, dark, pend, &mut err);
                        return;
                    }
                    match t {
                        Target::Channel(_) if is_board => if crate::sounds::channel_tab(ui, sounds) { *page = crate::Page::Soundboard; close = true; },
                        Target::Channel(i) if is_category => {
                            let ch = &mut cfg.channels[i];
                            if ch.apps.is_empty() { caption(ui, "No apps yet. Add apps and their sound plays in this channel."); }
                            let mut rm = None;
                            for (ai, a) in ch.apps.iter().enumerate() {
                                let alive = running.contains(&a.exe);
                                reveal(ui, egui::Id::unique(("approw", i, &a.exe)), |ui| {
                                    card_frame(&c).show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                                            match icon_ids.get(ai).copied().flatten() { Some(tex) => paint_texture(ui.painter(), tex, r, 1.0), None => { ui.painter().rect_filled(r, 8.0, c.tile_hover); glyph_at(ui, r.center(), Glyph::Apps, c.muted); } }
                                            ui.add_space(4.0);
                                            ui.label(RichText::new(&a.name).size(14.0));
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if glyph_button(ui, Glyph::Trash, None, "Remove app").clicked() { rm = Some(ai); }
                                                ui.label(RichText::new(if alive { "Running" } else { "Not running" }).size(12.0).color(if alive { c.ok } else { c.muted }));
                                            });
                                        });
                                    });
                                });
                                ui.add_space(2.0);
                            }
                            if let Some(ai) = rm { ch.apps.remove(ai); route_dirty = true; pend.live = true; }
                            ui.add_space(6.0);
                            let b = ui.add_sized([ui.available_width(), 40.0], egui::Button::new("      Add app"));
                            glyph_at(ui, b.rect.center() - Vec2::new(36.0, 0.0), Glyph::Plus, c.accent);
                            if b.clicked() { add_app_at = Some(b.rect.left_top() + Vec2::new(0.0, -6.0)); }
                        }
                        Target::Channel(i) => {
                            let ch = &mut cfg.channels[i];
                            caption(ui, "Source");
                            if in_combo(ui, "edit_in", &mut ch.kind, &mut ch.device, in_names, out_names) { pend.structural = true; }
                        }
                        Target::Mix(i) | Target::Cell(_, i) => {
                            let m = &mut cfg.mixes[i];
                            if m.cable.is_some() {
                                caption(ui, format!("Virtual output. Apps such as OBS or Discord can record from \"{} (MicLink)\".", m.name.trim()));
                            } else if m.pending {
                                caption(ui, "Virtual output. Apps such as OBS or Discord can record from it.");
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
    keep_above_scrim(ctx, window);
    if err.is_some() { app.error = err; }
    if route_dirty { pend.router_dirty = true; }
    if let Some(pos) = add_app_at { pend.popup = Some(Popup::AddApp(pos)); }
    if let Some(pos) = add_fx_at { pend.popup = Some(Popup::AddEffect(pos)); }
    if remove { pend.remove = Some(t); }
    else if close { app.edit_open = None; pend.live = true; }
}

/// Effects on one crosspoint of the table (applied to this input -> output path only).
fn draw_cell_editor(app: &mut App, ctx: &egui::Context, pend: &mut Pending, ci: usize, mi: usize) {
    let t = Target::Cell(ci, mi);
    let Some((_, id)) = app.target_id(t) else { app.edit_open = None; return };
    let (Some(chan), Some(mix)) = (app.cfg.channels.get(ci), app.cfg.mixes.get(mi)) else { app.edit_open = None; return };
    let (chan_name, mix_name) = (chan.name.clone(), mix.name.clone());
    let c = pal_of(ctx);
    let dark = ctx.theme() == egui::Theme::Dark;
    let anim_id = egui::Id::unique(("cell_editor_in", ci, mi));
    let t_in = appear(ctx, anim_id, 0.2);
    let screen = ctx.content_rect();
    let scrim = egui::Area::new(egui::Id::unique("scrim")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(((if dark { 150.0 } else { 90.0 }) * t_in) as u8));
        resp
    }).inner;
    let mut close = scrim.clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.popup.is_none();
    let mut err: Option<String> = None;
    let mut add_fx_at: Option<Pos2> = None;
    let (cid, mid) = (app.cfg.channels[ci].id.clone(), app.cfg.mixes[mi].id.clone());
    let App { cfg, engine, fx_expanded, .. } = &mut *app;
    let window = egui::Window::new("cell_editor").title_bar(false).resizable(false).collapsible(false)
        .anchor(Align2::CENTER_CENTER, [0.0, (1.0 - t_in) * 14.0]).fixed_size([560.0, 520.0]).frame(dialog_frame(&c, t_in)).show(ctx, |ui| {
        ui.set_opacity(t_in);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Effects on this path").strong().size(18.0));
                caption(ui, format!("{chan_name}  →  {mix_name}. Only this input going to this output."));
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| { if glyph_button(ui, Glyph::Close, None, "Close").clicked() { close = true; } });
        });
        let y = ui.cursor().top() + 6.0;
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, c.tile_border));
        ui.add_space(14.0);
        egui::ScrollArea::vertical().id_salt(("cell_scroll", ci, mi)).auto_shrink([false, false]).show(ui, |ui| {
            if let Some(r) = cfg.routes.iter_mut().find(|r| r.channel == cid && r.mix == mid) {
                add_fx_at = fx_tab(ui, &mut r.fx, &mut r.fx_on, engine.as_deref(), t, &id, fx_expanded, dark, pend, &mut err);
            }
        });
    });
    keep_above_scrim(ctx, window);
    if err.is_some() { app.error = err; }
    if let Some(pos) = add_fx_at { pend.popup = Some(Popup::AddEffect(pos)); }
    if close { app.edit_open = None; pend.live = true; }
}

/// "Band 1 Filter Gain" -> ("Band 1", "Filter Gain"): plugins number their sections this way.
fn split_group(name: &str) -> (&str, &str) {
    let mut end = 0;
    for w in name.split_inclusive(' ').take(3) {
        end += w.len();
        if w.trim().parse::<u32>().is_ok() && end < name.len() && end > w.len() { return (name[..end].trim(), name[end..].trim()); }
    }
    ("", name)
}

/// MicLink's own controls for a plugin: one row per parameter, with the value as the plugin itself words it.
fn plugin_params(ui: &mut egui::Ui, h: &miclink_core::plugin::Handle, key: &crate::FxKey, col: Color32, pend: &mut Pending) {
    let params = h.params();
    if params.is_empty() { caption(ui, "This plugin has no adjustable parameters here. Use its window."); return; }
    let qid = egui::Id::unique(("plugin_filter", &key.1, key.2));
    let mut q: String = ui.data(|d| d.get_temp(qid)).unwrap_or_default();
    if params.len() > 12 {
        if ui.add(egui::TextEdit::singleline(&mut q).hint_text(format!("Search {} parameters", params.len())).desired_width(f32::INFINITY)).changed() { ui.data_mut(|d| d.insert_temp(qid, q.clone())); }
    }
    let shown: Vec<_> = params.iter().filter(|x| matches(&q, &x.name)).take(300).collect();
    if shown.is_empty() { caption(ui, "Nothing matches"); }
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut group = "";
    for x in shown {
        let (g, label) = split_group(&x.name);
        if g != group { group = g; ui.add_space(8.0); if !g.is_empty() { ui.label(RichText::new(g).size(13.0).strong()); } }
        let mut v = x.value;
        let changed = ui.push_id(x.id, |ui| {
            if x.steps != 1 { return param_row(ui, label, &mut v, &x.text, col, x.steps); }
            let c = p(ui);
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
            ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), c.muted);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::right_to_left(Align::Center)));
            let mut on = v > 0.5;
            let ch = crate::theme::switch(&mut child, &mut on, col);
            v = on as u8 as f32;
            ch
        }).inner;
        if changed { h.set_param(x.id, v as f64); pend.plugin_param = Some((key.clone(), x.id, v)); }
    }
}
