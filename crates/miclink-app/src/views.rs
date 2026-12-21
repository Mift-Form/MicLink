//! Main screen: sidebar, title with the "listening to" controls, and the inputs x outputs matrix.
//! Every strip uses the same fixed slots (icon | name | mute | fader | action) so rows line up exactly,
//! and crosspoint content is centred in its tile.
use crate::theme::{activity_color, appear, caption, ease, fader, glyph_at, glyph_button, icon_tile, left_label, lerp_color, p, spinner, strip_icon, tile, tile_hue, Glyph};
use crate::{App, Pending, Popup, Target};
use eframe::egui::{self, Align, Color32, Layout, Pos2, Rect, RichText, Sense, Vec2};
use miclink_core::config::SourceKind;

const SIDEBAR_W: f32 = 220.0;
const LABEL_W: f32 = 318.0;
const CELL_W: f32 = 220.0;
const TILE_H: f32 = 58.0;
const GAP: f32 = 10.0;

// fixed slots (px) inside tiles; each tile has 10 px side padding
const ICON: f32 = 36.0;
const BTN: f32 = 28.0;
const NAME_W: f32 = 100.0;
const ROW_FADER: f32 = 66.0;
const CELL_FADER: f32 = 92.0;

fn nav_item(ui: &mut egui::Ui, glyph: Glyph, label: &str, selected: bool) -> egui::Response {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered(), 0.12);
    let sel = ease(ui.ctx(), resp.id.with("sel"), selected, 0.18);
    ui.painter().rect_filled(rect, 10.0, lerp_color(c.tile_hover.gamma_multiply(hv), c.tile, sel));
    ui.painter().rect_filled(Rect::from_min_size(rect.left_center() - Vec2::new(0.0, 8.0 * sel), Vec2::new(3.0, 16.0 * sel)), 2.0, c.accent);
    if resp.has_focus() { ui.painter().rect_stroke(rect, 10.0, egui::Stroke::new(2.0, c.accent), egui::StrokeKind::Inside); }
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
        ui.painter().with_clip_rect(r).text(r.left_center() + Vec2::new(36.0, 0.0), egui::Align2::LEFT_CENTER, crate::short_name(&n), egui::FontId::proportional(13.0), c.text);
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
        if app.busy > 0 {
            ui.add_space(6.0);
            ui.horizontal(|ui| { ui.add_space(14.0); let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover()); spinner(ui, r.center(), 6.0, c.muted); caption(ui, "Working…"); });
        }
    });
}

fn matrix(app: &mut App, ui: &mut egui::Ui, pend: &mut Pending) {
    let c = p(ui);
    let dark = ui.visuals().dark_mode;
    let ctx = ui.ctx().clone();
    ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);

    // icons of the first app of each category channel (loaded once, cached)
    let chan_icons: Vec<Option<egui::TextureId>> = (0..app.cfg.channels.len()).map(|i| app.cfg.channels[i].apps.first().and_then(|a| a.path.clone()).and_then(|p| app.icon(&ctx, &p))).collect();

    // axis labels: rows are inputs, columns are outputs
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(LABEL_W, 14.0), Sense::hover());
        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, "Inputs", egui::FontId::proportional(12.0), c.muted);
        caption(ui, "Outputs");
    });
    // ---- output columns
    ui.horizontal(|ui| {
        ui.add_space(LABEL_W);
        for mi in 0..app.cfg.mixes.len() {
            let m = &app.cfg.mixes[mi];
            let t_in = appear(&ctx, egui::Id::new(("mixin", &m.id)), 0.25);
            let level = *app.peaks.get(&format!("mix:{}", m.id)).unwrap_or(&-90.0);
            let gone = app.unavailable.contains(&format!("m:{}", m.id));
            let sub = if m.pending { "Creating…".to_string() } else if gone { "Unavailable".to_string() } else if m.cable.is_some() { "Virtual output".to_string() } else { crate::short_name(&m.device.clone().unwrap_or_else(|| "System default".into())) };
            let glyph = if m.cable.is_some() || m.pending { Glyph::Apps } else { Glyph::Headphones };
            ui.scope(|ui| {
                ui.set_opacity(t_in);
                let (bg, _) = tile(ui, Vec2::new(CELL_W, TILE_H), c.tile, egui::Id::new(("mixhead", mi)), |ui, _| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    icon_tile(ui, ICON, c.text, glyph, c.bg);
                    ui.add_space(10.0);
                    ui.allocate_ui_with_layout(Vec2::new(118.0, ICON), Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_space(1.0);
                        left_label(ui, 118.0, 18.0, RichText::new(&m.name).strong().size(14.0));
                        let col = if gone { c.danger } else { c.muted };
                        left_label(ui, 118.0, 16.0, RichText::new(sub).size(12.0).color(col));
                    });
                    ui.add_space(8.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, BTN), Sense::hover());
                    if m.pending { spinner(ui, r.center(), 7.0, c.muted); } else { glyph_at(ui, r.center(), Glyph::Bars, activity_color(ui, level)); }
                });
                if bg.clicked() { pend.edit = Some(Target::Mix(mi)); }
            });
        }
        let (add, _) = tile(ui, Vec2::new(38.0, TILE_H), c.tile, egui::Id::new("addmix"), |ui, _| { ui.add_space(0.0); });
        glyph_at(ui, add.rect.center(), Glyph::Plus, c.muted);
        let add = add.on_hover_text("Add output");
        if add.clicked() { pend.popup = Some(Popup::Output(add.rect.left_bottom() + Vec2::new(0.0, 6.0))); }
    });

    // ---- input rows
    for ci in 0..app.cfg.channels.len() {
        let row_icon = chan_icons[ci];
        let t_in = appear(&ctx, egui::Id::new(("rowin", &app.cfg.channels[ci].id)), 0.28);
        ui.horizontal(|ui| {
            ui.set_opacity(t_in);
            let hue = tile_hue(ci, dark);
            let App { cfg, engine, peaks, unavailable, .. } = &mut *app;
            let level = *peaks.get(&format!("channel:{}", cfg.channels[ci].id)).unwrap_or(&-90.0);
            {
                let c0 = &mut cfg.channels[ci];
                let gone = unavailable.contains(&format!("c:{}", c0.id));
                let glyph = if c0.cable.is_some() || c0.pending { Glyph::Apps } else if c0.kind == SourceKind::Loopback { Glyph::Monitor } else { Glyph::Mic };
                let sub = if c0.pending { "Creating…".to_string() } else if gone { "Unavailable".to_string() }
                    else if c0.cable.is_some() { match c0.apps.len() { 0 => "No apps".to_string(), 1 => c0.apps[0].name.clone(), n => format!("{n} apps") } }
                    else { crate::short_name(&c0.device.clone().unwrap_or_else(|| "Default".into())) };
                tile(ui, Vec2::new(LABEL_W, TILE_H), c.tile, egui::Id::new(("chrow", ci)), |ui, _| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let fill = if c0.muted { c.track } else { hue };
                    let ink = if c0.muted { c.muted } else { Color32::from_rgb(0x1B, 0x1B, 0x1B) };
                    if strip_icon(ui, ICON, row_icon, fill, glyph, ink).clicked() { pend.edit = Some(Target::Channel(ci)); }
                    ui.add_space(10.0);
                    let nm = ui.allocate_ui_with_layout(Vec2::new(NAME_W, ICON), Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_space(1.0);
                        let n = left_label(ui, NAME_W, 18.0, RichText::new(&c0.name).strong().size(14.0));
                        let col = if gone { c.danger } else { c.muted };
                        left_label(ui, NAME_W, 16.0, RichText::new(sub).size(12.0).color(col));
                        n
                    }).inner;
                    if nm.clicked() { pend.edit = Some(Target::Channel(ci)); }
                    ui.add_space(8.0);
                    let (g, tint) = if c0.muted { (Glyph::SpeakerOff, Some(c.danger)) } else { (Glyph::Speaker, None) };
                    if glyph_button(ui, g, tint, if c0.muted { "Unmute" } else { "Mute" }).clicked() { c0.muted = !c0.muted; pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_channel_mute(&c0.id, c0.muted); } }
                    ui.add_space(8.0);
                    if fader(ui, &mut c0.volume, ROW_FADER) { pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_channel_volume(&c0.id, c0.volume); } }
                    ui.add_space(8.0);
                    if c0.pending {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(BTN), Sense::hover());
                        spinner(ui, r.center(), 7.0, c.muted);
                    } else if glyph_button(ui, Glyph::Bars, Some(activity_color(ui, level)), "Effects").clicked() { pend.fx = Some(Target::Channel(ci)); }
                });
            }
            let (cid, ncol) = (cfg.channels[ci].id.clone(), cfg.mixes.len());
            for mi in 0..ncol {
                let mid = cfg.mixes[mi].id.clone();
                let pending = cfg.channels[ci].pending || cfg.mixes[mi].pending;
                let off = unavailable.contains(&format!("c:{cid}")) || unavailable.contains(&format!("m:{mid}"));
                let blocked = engine.as_ref().is_some_and(|h| h.route_blocked(&cid, &mid));
                let Some(r) = cfg.routes.iter_mut().find(|r| r.channel == cid && r.mix == mid) else { continue };
                let on = r.enabled.unwrap_or(r.gain > 0.0);
                let tid = egui::Id::new(("cell", ci, mi));
                let red = ease(&ctx, tid.with("red"), on && r.muted && !blocked && !pending, 0.18);
                let fill = if red > 0.01 { lerp_color(c.tile, c.danger_tile, red) } else { c.tile };
                let (bg, ()) = tile(ui, Vec2::new(CELL_W, TILE_H), fill, tid, |ui, hovered| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if pending { caption(ui, "Creating…"); return; }
                    if off { caption(ui, "Unavailable"); return; }
                    if blocked { caption(ui, "Blocked: would feed back"); return; }
                    if !on { if hovered { caption(ui, "Click to route here"); } return; }
                    // [mute 28][8][fader 92][8][effects 28][8][remove 28] = exactly the 200 px inside the tile: centred
                    let (g, tint) = if r.muted { (Glyph::SpeakerOff, Some(c.danger)) } else { (Glyph::Speaker, None) };
                    let b = glyph_button(ui, g, tint, if r.muted { "Unmute" } else { "Mute" });
                    if r.muted { ui.painter().rect_stroke(b.rect.shrink(1.0), 4.0, egui::Stroke::new(1.0, c.danger), egui::StrokeKind::Inside); }
                    if b.clicked() { r.muted = !r.muted; pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_route_mute(&cid, &mid, r.muted); } }
                    ui.add_space(8.0);
                    if fader(ui, &mut r.gain, CELL_FADER) { pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_route_gain(&cid, &mid, r.gain); } }
                    ui.add_space(8.0);
                    // effects for this one crosspoint (accent colour when it has any)
                    let fxc = if r.fx.is_empty() { c.muted } else { c.accent };
                    if glyph_button(ui, Glyph::Bars, Some(fxc), "Effects on this path").clicked() { pend.fx = Some(Target::Cell(ci, mi)); }
                    ui.add_space(8.0);
                    let hv = ease(&ctx, tid.with("x"), hovered, 0.12);
                    if hv > 0.02 {
                        if glyph_button(ui, Glyph::Close, Some(c.muted.gamma_multiply(hv)), "Remove from this output").clicked() {
                            r.enabled = Some(false); pend.live = true;
                            if let Some(h) = engine.as_ref() { let _ = h.set_route_mute(&cid, &mid, true); }
                        }
                    } else { ui.allocate_exact_size(Vec2::splat(BTN), Sense::hover()); }
                });
                if !pending && !off && !blocked && !on && bg.clicked() {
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
        let title = Rect::from_min_size(full.min, Vec2::new(full.width(), TITLE_H));
        let body_top = full.top() + TITLE_H;
        let side = Rect::from_min_max(Pos2::new(full.left(), body_top), Pos2::new(full.left() + SIDEBAR_W, full.bottom()));
        ui.painter().rect_filled(side, 0.0, c.sidebar);
        title_bar(ui, title);
        ui.scope_builder(egui::UiBuilder::new().max_rect(side.shrink2(Vec2::new(8.0, 16.0))), |ui| sidebar(app, ui, pend));

        let main = Rect::from_min_max(Pos2::new(full.left() + SIDEBAR_W + 24.0, body_top + 18.0), Pos2::new(full.right() - 24.0, full.bottom() - 12.0));
        if !ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false)) { ui.painter().rect_stroke(full, 0.0, egui::Stroke::new(1.0, c.tile_border), egui::StrokeKind::Inside); }
        ui.scope_builder(egui::UiBuilder::new().max_rect(main), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Mixer").size(28.0).strong());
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

const TITLE_H: f32 = 38.0;

/// Our own window title bar: app mark + name, drag area (double-click maximises), and the three window buttons.
fn title_bar(ui: &mut egui::Ui, rect: Rect) {
    let c = p(ui);
    let ctx = ui.ctx().clone();
    ui.painter().rect_filled(rect, 0.0, c.sidebar);
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, c.tile_border));
    // mark + name
    let mark = Rect::from_center_size(rect.left_center() + Vec2::new(26.0, 0.0), Vec2::splat(20.0));
    ui.painter().rect_filled(mark, 6.0, c.accent);
    glyph_at(ui, mark.center(), Glyph::Mic, if ui.visuals().dark_mode { Color32::from_rgb(0x0B, 0x12, 0x20) } else { Color32::WHITE });
    ui.painter().text(rect.left_center() + Vec2::new(46.0, 0.0), egui::Align2::LEFT_CENTER, "MicLink", egui::FontId::proportional(13.0), c.text);

    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let bw = 46.0;
    // drag area = everything left of the buttons
    let drag = Rect::from_min_max(rect.min, Pos2::new(rect.right() - 3.0 * bw, rect.bottom()));
    let dresp = ui.interact(drag, egui::Id::new("title_drag"), Sense::click_and_drag());
    if dresp.drag_started_by(egui::PointerButton::Primary) { ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
    if dresp.double_clicked() { ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized)); }

    let buttons = [("Minimize", 0), ("Maximize", 1), ("Close", 2)];
    for (k, (tip, kind)) in buttons.into_iter().enumerate() {
        let br = Rect::from_min_size(Pos2::new(rect.right() - (3 - k) as f32 * bw, rect.top()), Vec2::new(bw, rect.height() - 1.0));
        let resp = ui.interact(br, egui::Id::new(("title_btn", kind)), Sense::click()).on_hover_text(if kind == 1 && maximized { "Restore" } else { tip });
        let hv = ease(&ctx, resp.id.with("hov"), resp.hovered(), 0.12);
        let (fill, ink) = if kind == 2 { (lerp_color(Color32::TRANSPARENT, c.danger, hv), lerp_color(c.text, Color32::WHITE, hv)) } else { (c.tile_hover.gamma_multiply(hv), c.text) };
        ui.painter().rect_filled(br, 0.0, fill);
        let ctr = br.center();
        let st = egui::Stroke::new(1.2, ink);
        match kind {
            0 => { ui.painter().line_segment([ctr + Vec2::new(-5.0, 0.0), ctr + Vec2::new(5.0, 0.0)], st); }
            1 if maximized => {
                ui.painter().rect_stroke(Rect::from_center_size(ctr + Vec2::new(-1.0, 1.0), Vec2::splat(8.0)), 1.0, st, egui::StrokeKind::Middle);
                ui.painter().line_segment([ctr + Vec2::new(-1.0, -4.5), ctr + Vec2::new(5.0, -4.5)], st);
                ui.painter().line_segment([ctr + Vec2::new(5.0, -4.5), ctr + Vec2::new(5.0, 3.0)], st);
            }
            1 => { ui.painter().rect_stroke(Rect::from_center_size(ctr, Vec2::splat(10.0)), 1.5, st, egui::StrokeKind::Middle); }
            _ => { ui.painter().line_segment([ctr + Vec2::new(-5.0, -5.0), ctr + Vec2::new(5.0, 5.0)], st); ui.painter().line_segment([ctr + Vec2::new(5.0, -5.0), ctr + Vec2::new(-5.0, 5.0)], st); }
        }
        if resp.clicked() {
            match kind {
                0 => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                1 => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized)),
                _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }
}
