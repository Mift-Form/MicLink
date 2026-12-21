//! Main screen: sidebar, title with the "listening to" controls, and the inputs x outputs matrix.
use crate::theme::{activity_color, caption, fader, glyph_at, glyph_button, icon_tile, left_label, p, tile, tile_hue, Glyph};
use crate::{App, Pending, Popup, Target};
use eframe::egui::{self, Align, Color32, Layout, Pos2, Rect, RichText, Sense, Vec2};
use miclink_core::config::SourceKind;

const SIDEBAR_W: f32 = 220.0;
const LABEL_W: f32 = 318.0;
const CELL_W: f32 = 220.0;
const TILE_H: f32 = 58.0;
const GAP: f32 = 10.0;

/// Sidebar row: glyph + label, selected = tile with an accent bar on the left.
fn nav_item(ui: &mut egui::Ui, glyph: Glyph, label: &str, selected: bool) -> egui::Response {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if selected || resp.hovered() { ui.painter().rect_filled(rect, 4.0, if selected { c.tile } else { c.tile_hover }); }
    if selected { ui.painter().rect_filled(Rect::from_min_size(rect.left_center() - Vec2::new(0.0, 8.0), Vec2::new(3.0, 16.0)), 2.0, c.accent); }
    if resp.has_focus() { ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(2.0, c.accent), egui::StrokeKind::Inside); }
    glyph_at(ui, rect.left_center() + Vec2::new(22.0, 0.0), glyph, c.text);
    ui.painter().text(rect.left_center() + Vec2::new(42.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), c.text);
    resp
}

fn sidebar(app: &mut App, ui: &mut egui::Ui, pend: &mut Pending) {
    let c = p(ui);
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.label(RichText::new("Devices").strong().size(14.0));
    ui.add_space(4.0);
    let hw: Vec<String> = app.in_names.iter().filter(|n| !n.contains("MicLink") && !n.contains("Virtual Audio")).take(4).cloned().collect();
    if hw.is_empty() { caption(ui, "No microphones found"); }
    for n in hw {
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
        glyph_at(ui, r.left_center() + Vec2::new(18.0, 0.0), Glyph::Mic, c.muted);
        let clip = ui.painter().with_clip_rect(r.shrink2(Vec2::new(0.0, 0.0)));
        clip.text(r.left_center() + Vec2::new(36.0, 0.0), egui::Align2::LEFT_CENTER, crate::short_name(&n), egui::FontId::proportional(13.0), c.text);
    }
    ui.add_space(8.0);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, c.tile_border));
    ui.add_space(10.0);
    ui.label(RichText::new("Tools").strong().size(14.0));
    ui.add_space(4.0);
    nav_item(ui, Glyph::Mixer, "Mixer", true);
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        if nav_item(ui, Glyph::Gear, "Settings", app.settings_open).clicked() { pend.toggle_settings = true; }
        if app.busy > 0 { ui.add_space(4.0); caption(ui, "  Working…"); }
    });
}

/// "Listening to <mix> on <device>" + volume, on the right of the title.
fn listening(app: &mut App, ui: &mut egui::Ui, pend: &mut Pending) {
    let c = p(ui);
    let App { cfg, engine, out_names, .. } = app;
    let Some(mon) = cfg.monitor.as_mut() else { return };
    let (mut toggled, mut changed) = (false, false);
    changed |= fader(ui, &mut mon.volume, 90.0);
    let (g, tint) = if mon.muted { (Glyph::SpeakerOff, Some(c.danger)) } else { (Glyph::Speaker, None) };
    if glyph_button(ui, g, tint, if mon.muted { "Unmute" } else { "Mute" }).clicked() { mon.muted = !mon.muted; toggled = true; }
    if toggled { pend.live = true; if let Some(h) = engine { h.set_monitor_mute(mon.muted); } }
    if changed { pend.live = true; if let Some(h) = engine { h.set_monitor_volume(mon.volume); } }
    let before = mon.device.clone();
    let label = mon.device.clone().unwrap_or_else(|| "System default".into());
    egui::ComboBox::from_id_salt("mondev").width(230.0).selected_text(RichText::new(label).size(13.0)).show_ui(ui, |ui| {
        ui.selectable_value(&mut mon.device, None, "System default");
        for n in out_names.iter() { ui.selectable_value(&mut mon.device, Some(n.clone()), n); }
    });
    if mon.device != before { pend.structural = true; }
    caption(ui, "on");
    let cur = mon.mix.as_ref().and_then(|id| cfg.mixes.iter().find(|m| &m.id == id)).map(|m| m.name.clone()).unwrap_or_else(|| "No mix selected".into());
    egui::ComboBox::from_id_salt("monmix").selected_text(RichText::new(cur).size(13.0)).show_ui(ui, |ui| {
        let mut sel = mon.mix.clone();
        ui.selectable_value(&mut sel, None, "No mix selected");
        for m in &cfg.mixes { ui.selectable_value(&mut sel, Some(m.id.clone()), &m.name); }
        if sel != mon.mix { mon.mix = sel; pend.live = true; if let Some(h) = engine { let _ = h.set_monitor_mix(mon.mix.as_deref()); } }
    });
    caption(ui, "Listening to");
}

fn matrix(app: &mut App, ui: &mut egui::Ui, pend: &mut Pending) {
    let c = p(ui);
    let dark = ui.visuals().dark_mode;
    ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);

    // ---- output columns
    ui.horizontal(|ui| {
        ui.add_space(LABEL_W);
        for mi in 0..app.cfg.mixes.len() {
            let m = &app.cfg.mixes[mi];
            let level = *app.peaks.get(&format!("mix:{}", m.id)).unwrap_or(&-90.0);
            let gone = app.unavailable.contains(&format!("m:{}", m.id));
            let sub = if gone { "Unavailable".to_string() } else if m.cable.is_some() { "Virtual output".to_string() } else { crate::short_name(&m.device.clone().unwrap_or_else(|| "System default".into())) };
            let glyph = if m.cable.is_some() { Glyph::Apps } else { Glyph::Headphones };
            let (bg, _) = tile(ui, Vec2::new(CELL_W, TILE_H), c.tile, egui::Id::new(("mixhead", mi)), |ui, _| {
                icon_tile(ui, 36.0, c.text, glyph, c.bg);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(11.0);
                    left_label(ui, CELL_W - 96.0, 18.0, RichText::new(&m.name).strong().size(14.0));
                    let col = if gone { c.danger } else { c.muted };
                    left_label(ui, CELL_W - 96.0, 16.0, RichText::new(sub).size(12.0).color(col));
                });
                let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 28.0), Sense::hover());
                glyph_at(ui, r.center(), Glyph::Bars, activity_color(ui, level));
            });
            if bg.clicked() { pend.edit = Some(Target::Mix(mi)); }
        }
        let (add, _) = tile(ui, Vec2::new(38.0, TILE_H), c.tile, egui::Id::new("addmix"), |ui, _| { ui.add_space(0.0); });
        glyph_at(ui, add.rect.center(), Glyph::Plus, c.muted);
        let add = add.on_hover_text("Add output");
        if add.clicked() { pend.popup = Some(Popup::Output(add.rect.left_bottom() + Vec2::new(0.0, 6.0))); }
    });

    // ---- input rows
    for ci in 0..app.cfg.channels.len() {
        ui.horizontal(|ui| {
            let hue = tile_hue(ci, dark);
            let App { cfg, engine, peaks, unavailable, .. } = &mut *app;
            let level = *peaks.get(&format!("channel:{}", cfg.channels[ci].id)).unwrap_or(&-90.0);
            {
                let c0 = &mut cfg.channels[ci];
                let gone = unavailable.contains(&format!("c:{}", c0.id));
                let glyph = if c0.cable.is_some() { Glyph::Apps } else if c0.kind == SourceKind::Loopback { Glyph::Monitor } else { Glyph::Mic };
                let sub = if gone { "Unavailable".to_string() }
                    else if c0.cable.is_some() { match c0.apps.len() { 0 => "No apps".to_string(), 1 => c0.apps[0].name.clone(), n => format!("{n} apps") } }
                    else { crate::short_name(&c0.device.clone().unwrap_or_else(|| "Default".into())) };
                tile(ui, Vec2::new(LABEL_W, TILE_H), c.tile, egui::Id::new(("chrow", ci)), |ui, _| {
                    let fill = if c0.muted { c.track } else { hue };
                    let ink = if c0.muted { c.muted } else { Color32::from_rgb(0x1B, 0x1B, 0x1B) };
                    if icon_tile(ui, 36.0, fill, glyph, ink).clicked() { pend.edit = Some(Target::Channel(ci)); }
                    let nm = ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.vertical(|ui| {
                            ui.add_space(11.0);
                            let n = left_label(ui, 96.0, 18.0, RichText::new(&c0.name).strong().size(14.0));
                            let col = if gone { c.danger } else { c.muted };
                            left_label(ui, 96.0, 16.0, RichText::new(sub).size(12.0).color(col));
                            n
                        }).inner
                    }).inner;
                    if nm.clicked() { pend.edit = Some(Target::Channel(ci)); }
                    let (g, tint) = if c0.muted { (Glyph::SpeakerOff, Some(c.danger)) } else { (Glyph::Speaker, None) };
                    if glyph_button(ui, g, tint, if c0.muted { "Unmute" } else { "Mute" }).clicked() { c0.muted = !c0.muted; pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_channel_mute(&c0.id, c0.muted); } }
                    if fader(ui, &mut c0.volume, 62.0) { pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_channel_volume(&c0.id, c0.volume); } }
                    if glyph_button(ui, Glyph::Bars, Some(activity_color(ui, level)), "Effects").clicked() { pend.fx = Some(Target::Channel(ci)); }
                });
            }
            let (cid, ncol) = (cfg.channels[ci].id.clone(), cfg.mixes.len());
            for mi in 0..ncol {
                let mid = cfg.mixes[mi].id.clone();
                let off = unavailable.contains(&format!("c:{cid}")) || unavailable.contains(&format!("m:{mid}"));
                let blocked = engine.as_ref().is_some_and(|h| h.route_blocked(&cid, &mid));
                let Some(r) = cfg.routes.iter_mut().find(|r| r.channel == cid && r.mix == mid) else { continue };
                let on = r.enabled.unwrap_or(r.gain > 0.0);
                let fill = if on && r.muted && !blocked { c.danger_tile } else { c.tile };
                let (bg, ()) = tile(ui, Vec2::new(CELL_W, TILE_H), fill, egui::Id::new(("cell", ci, mi)), |ui, hovered| {
                    if off { caption(ui, "Unavailable"); return; }
                    if blocked { caption(ui, "Blocked: would feed back"); return; }
                    if !on { if hovered { caption(ui, "Click to route here"); } return; }
                    ui.add_space(2.0);
                    let (g, tint) = if r.muted { (Glyph::SpeakerOff, Some(c.danger)) } else { (Glyph::Speaker, None) };
                    let b = glyph_button(ui, g, tint, if r.muted { "Unmute" } else { "Mute" });
                    if r.muted { ui.painter().rect_stroke(b.rect.shrink(1.0), 4.0, egui::Stroke::new(1.0, c.danger), egui::StrokeKind::Inside); }
                    if b.clicked() { r.muted = !r.muted; pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_route_mute(&cid, &mid, r.muted); } }
                    if fader(ui, &mut r.gain, 116.0) { pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_route_gain(&cid, &mid, r.gain); } }
                    if hovered && glyph_button(ui, Glyph::Close, None, "Remove from this output").clicked() {
                        r.enabled = Some(false); pend.live = true;
                        if let Some(h) = engine.as_ref() { let _ = h.set_route_mute(&cid, &mid, true); }
                    }
                });
                if !off && !blocked && !on && bg.clicked() {
                    r.enabled = Some(true); r.muted = false; if r.gain <= 0.0 { r.gain = 1.0; }
                    pend.live = true;
                    if let Some(h) = engine.as_ref() { let _ = h.set_route_gain(&cid, &mid, r.gain); let _ = h.set_route_mute(&cid, &mid, false); }
                }
            }
        });
    }
    let (add, _) = tile(ui, Vec2::new(LABEL_W, 46.0), c.tile, egui::Id::new("addin"), |ui, _| { ui.add_space(0.0); });
    glyph_at(ui, add.rect.center() - Vec2::new(46.0, 0.0), Glyph::Plus, c.muted);
    ui.painter().text(add.rect.center() + Vec2::new(-26.0, 0.0), egui::Align2::LEFT_CENTER, "Add input", egui::FontId::proportional(14.0), c.text);
    if add.clicked() { pend.popup = Some(Popup::Channel(add.rect.left_top() + Vec2::new(0.0, -6.0))); }
}

pub fn draw(app: &mut App, ui: &mut egui::Ui, pend: &mut Pending) {
    let c = p(ui);
    egui::CentralPanel::default().frame(egui::Frame::new().fill(c.bg)).show(ui, |ui| {
        let full = ui.max_rect();
        let side = Rect::from_min_size(full.min, Vec2::new(SIDEBAR_W, full.height()));
        ui.painter().rect_filled(side, 0.0, c.sidebar);
        ui.scope_builder(egui::UiBuilder::new().max_rect(side.shrink2(Vec2::new(8.0, 16.0))), |ui| sidebar(app, ui, pend));

        let main = Rect::from_min_max(Pos2::new(full.left() + SIDEBAR_W + 24.0, full.top() + 18.0), Pos2::new(full.right() - 24.0, full.bottom() - 12.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(main), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Mixer").size(28.0).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| listening(app, ui, pend));
            });
            if let Some(e) = app.error.clone() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(e).color(c.danger));
                    if glyph_button(ui, Glyph::Close, None, "Dismiss").clicked() { app.error = None; }
                });
            }
            ui.add_space(14.0);
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| matrix(app, ui, pend));
        });
    });
}
