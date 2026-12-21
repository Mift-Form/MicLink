//! Flat Wave-Link-like theme: dark/light follow the system, tiles on a quiet background, pill faders,
//! drawn glyphs (no emoji, no bitmaps, no gradients, no shadows). 8px-ish grid.
use eframe::egui::{self, epaint::Shadow, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Theme, Vec2};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub sidebar: Color32,
    pub tile: Color32,
    pub tile_hover: Color32,
    pub tile_border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub danger: Color32,
    pub danger_tile: Color32,
    pub elevated: Color32,
    pub card: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub track: Color32,
    pub track_fill: Color32,
    pub thumb: Color32,
    // aliases used by generic widgets
    pub surface: Color32,
    pub raised: Color32,
    pub border: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 { Color32::from_rgb(r, g, b) }

pub fn pal(dark: bool) -> Pal {
    let mut p = if dark {
        Pal { bg: rgb(0x23, 0x23, 0x23), sidebar: rgb(0x1C, 0x1C, 0x1C), tile: rgb(0x2D, 0x2D, 0x2D), tile_hover: rgb(0x36, 0x36, 0x36), tile_border: rgb(0x2D, 0x2D, 0x2D),
              text: rgb(0xF2, 0xF2, 0xF2), muted: rgb(0xA0, 0xA0, 0xA0), accent: rgb(0x7B, 0xA6, 0xFF),
              danger: rgb(0xFF, 0x6B, 0x62), danger_tile: rgb(0x4A, 0x22, 0x22), elevated: rgb(0x1F, 0x1F, 0x1F), card: rgb(0x2B, 0x2B, 0x2B), ok: rgb(0x4C, 0xD0, 0x7A), warn: rgb(0xE3, 0xB3, 0x41),
              track: rgb(0x45, 0x45, 0x45), track_fill: rgb(0x5E, 0x5E, 0x5E), thumb: rgb(0xB0, 0xB0, 0xB0),
              surface: rgb(0x2D, 0x2D, 0x2D), raised: rgb(0x38, 0x38, 0x38), border: rgb(0x3D, 0x3D, 0x3D) }
    } else {
        Pal { bg: rgb(0xF3, 0xF3, 0xF3), sidebar: rgb(0xEA, 0xEA, 0xEA), tile: rgb(0xFF, 0xFF, 0xFF), tile_hover: rgb(0xF7, 0xF7, 0xF7), tile_border: rgb(0xE2, 0xE2, 0xE2),
              text: rgb(0x16, 0x16, 0x16), muted: rgb(0x5C, 0x5C, 0x5C), accent: rgb(0x2B, 0x5B, 0xD7),
              danger: rgb(0xC4, 0x30, 0x2B), danger_tile: rgb(0xF9, 0xDD, 0xDA), elevated: rgb(0xFF, 0xFF, 0xFF), card: rgb(0xF2, 0xF2, 0xF2), ok: rgb(0x1B, 0x8A, 0x4C), warn: rgb(0xA8, 0x74, 0x0B),
              track: rgb(0xD4, 0xD4, 0xD4), track_fill: rgb(0xA8, 0xA8, 0xA8), thumb: rgb(0x6A, 0x6A, 0x6A),
              surface: rgb(0xFF, 0xFF, 0xFF), raised: rgb(0xEE, 0xEE, 0xEE), border: rgb(0xDD, 0xDD, 0xDD) }
    };
    if glass() {
        let a = Color32::from_rgba_unmultiplied;
        if dark {
            p.bg = a(16, 16, 20, 228); p.sidebar = a(0, 0, 0, 205); p.tile = a(255, 255, 255, 17); p.tile_hover = a(255, 255, 255, 32); p.tile_border = a(255, 255, 255, 30);
            p.card = a(255, 255, 255, 15); p.elevated = a(30, 30, 35, 255); p.raised = a(255, 255, 255, 26); p.border = a(255, 255, 255, 34); p.danger_tile = a(255, 96, 86, 62);
        } else {
            p.bg = a(246, 246, 249, 218); p.sidebar = a(236, 236, 240, 200); p.tile = a(255, 255, 255, 150); p.tile_hover = a(255, 255, 255, 214); p.tile_border = a(0, 0, 0, 20);
            p.card = a(255, 255, 255, 120); p.elevated = a(252, 252, 255, 255); p.raised = a(255, 255, 255, 170); p.border = a(0, 0, 0, 26); p.danger_tile = a(214, 64, 54, 44);
        }
    }
    p.surface = p.tile;
    p
}

static GLASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static REDUCED_MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Translucent glass surfaces (needs the window backdrop); off = opaque surfaces.
pub fn glass() -> bool { GLASS.load(std::sync::atomic::Ordering::Relaxed) }
pub fn set_glass(on: bool) { GLASS.store(on, std::sync::atomic::Ordering::Relaxed); }
/// Honour Windows "Animation effects = off": every transition becomes instant.
pub fn reduced_motion() -> bool { REDUCED_MOTION.load(std::sync::atomic::Ordering::Relaxed) }
pub fn set_reduced_motion(on: bool) { REDUCED_MOTION.store(on, std::sync::atomic::Ordering::Relaxed); }

pub fn p(ui: &egui::Ui) -> Pal { pal(ui.visuals().dark_mode) }

fn style_for(theme: Theme) -> impl FnOnce(&mut egui::Style) {
    move |s: &mut egui::Style| {
        let c = pal(theme == Theme::Dark);
        let r = CornerRadius::same(8);
        let v = &mut s.visuals;
        v.panel_fill = c.bg;
        v.window_fill = c.tile;
        v.extreme_bg_color = c.raised;
        v.faint_bg_color = c.tile;
        v.window_stroke = Stroke::new(1.0, c.tile_border);
        v.window_corner_radius = CornerRadius::same(18);
        v.menu_corner_radius = CornerRadius::same(12);
        v.window_shadow = Shadow::NONE;
        v.popup_shadow = Shadow::NONE;
        // selected rows/tabs: soft accent wash with normal-contrast text (selection.stroke colours the text)
        v.selection.bg_fill = if theme == Theme::Dark { rgb(0x3A, 0x55, 0x8C) } else { rgb(0xC9, 0xD8, 0xF8) };
        v.selection.stroke = Stroke::new(1.0, c.text);
        v.hyperlink_color = c.accent;
        v.widgets.noninteractive.bg_fill = c.tile;
        v.widgets.noninteractive.weak_bg_fill = c.tile;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c.tile_border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.inactive.bg_fill = c.track;
        v.widgets.inactive.weak_bg_fill = c.tile;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, c.tile_border);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.hovered.bg_fill = c.track_fill;
        v.widgets.hovered.weak_bg_fill = c.tile_hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, c.tile_border);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.active.bg_fill = c.accent;
        v.widgets.active.weak_bg_fill = c.tile_hover;
        v.widgets.active.bg_stroke = Stroke::new(1.0, c.accent);
        v.widgets.active.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.open.weak_bg_fill = c.tile;
        v.widgets.open.bg_stroke = Stroke::new(1.0, c.tile_border);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.interact_size = Vec2::new(32.0, 28.0);
        s.spacing.combo_width = 120.0;
        s.spacing.window_margin = egui::Margin::same(16);
        s.spacing.menu_margin = egui::Margin::same(8);
        use egui::{FontFamily::Proportional, FontId, TextStyle::*};
        s.text_styles.insert(Heading, FontId::new(28.0, Proportional));
        s.text_styles.insert(Body, FontId::new(14.0, Proportional));
        s.text_styles.insert(Button, FontId::new(14.0, Proportional));
        s.text_styles.insert(Small, FontId::new(12.0, Proportional));
    }
}

/// Install fonts + both themes. The active one follows the system (override for testing: MICLINK_THEME=light|dark).
/// (Re)build both themes from the current palette (call again after toggling glass).
pub fn apply_styles(ctx: &egui::Context) {
    ctx.style_mut_of(Theme::Dark, style_for(Theme::Dark));
    ctx.style_mut_of(Theme::Light, style_for(Theme::Light));
}

pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts.font_data.insert("segoeui".into(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoeui".into());
    }
    ctx.set_fonts(fonts);
    ctx.style_mut_of(Theme::Dark, style_for(Theme::Dark));
    ctx.style_mut_of(Theme::Light, style_for(Theme::Light));
    ctx.set_theme(match std::env::var("MICLINK_THEME").as_deref() {
        Ok("light") => egui::ThemePreference::Light,
        Ok("dark") => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    });
}

// ---------------------------------------------------------------- glyphs (drawn)

#[derive(Clone, Copy, PartialEq)]
pub enum Glyph { ChevronUp, Apps, Trash, Search, Speaker, SpeakerOff, Plus, Close, Mic, Monitor, Headphones, Bars, Gear, Mixer, Device, Chevron }

fn paint_glyph(painter: &egui::Painter, c: Pos2, g: Glyph, col: Color32, scale: f32) {
    let at = |x: f32, y: f32| Pos2::new(c.x + x * scale, c.y + y * scale);
    let st = Stroke::new(1.6 * scale.max(0.9), col);
    let arc = |cx: f32, cy: f32, r: f32, a0: f32, a1: f32, n: usize| -> Vec<Pos2> {
        (0..=n).map(|i| { let a = a0 + (a1 - a0) * i as f32 / n as f32; at(cx + r * a.cos(), cy + r * a.sin()) }).collect()
    };
    match g {
        Glyph::Speaker | Glyph::SpeakerOff => {
            painter.rect_filled(Rect::from_min_max(at(-7.0, -2.5), at(-3.5, 2.5)), 1.0, col);
            painter.add(egui::Shape::convex_polygon(vec![at(-3.5, -2.5), at(0.5, -6.0), at(0.5, 6.0), at(-3.5, 2.5)], col, Stroke::NONE));
            if g == Glyph::Speaker {
                for r in [3.5f32, 6.5] { painter.add(egui::Shape::line(arc(1.5, 0.0, r, -0.8, 0.8, 8), st)); }
            } else {
                painter.line_segment([at(3.0, -3.0), at(8.0, 3.0)], st);
                painter.line_segment([at(8.0, -3.0), at(3.0, 3.0)], st);
            }
        }
        Glyph::Plus => { painter.line_segment([at(-6.0, 0.0), at(6.0, 0.0)], st); painter.line_segment([at(0.0, -6.0), at(0.0, 6.0)], st); }
        Glyph::Close => { painter.line_segment([at(-5.0, -5.0), at(5.0, 5.0)], st); painter.line_segment([at(5.0, -5.0), at(-5.0, 5.0)], st); }
        Glyph::Chevron => { painter.add(egui::Shape::line(vec![at(-4.0, -2.0), at(0.0, 2.0), at(4.0, -2.0)], st)); }
        Glyph::ChevronUp => { painter.add(egui::Shape::line(vec![at(-4.0, 2.0), at(0.0, -2.0), at(4.0, 2.0)], st)); }
        Glyph::Mic => {
            painter.rect_filled(Rect::from_min_max(at(-3.0, -8.0), at(3.0, 2.0)), 3.0 * scale, col);
            painter.add(egui::Shape::line(arc(0.0, 0.0, 6.0, 0.15, std::f32::consts::PI - 0.15, 12), st));
            painter.line_segment([at(0.0, 6.0), at(0.0, 9.0)], st);
            painter.line_segment([at(-3.0, 9.0), at(3.0, 9.0)], st);
        }
        Glyph::Monitor => {
            painter.rect_stroke(Rect::from_min_max(at(-8.0, -6.0), at(8.0, 3.5)), 1.5, st, egui::StrokeKind::Middle);
            painter.line_segment([at(0.0, 3.5), at(0.0, 7.0)], st);
            painter.line_segment([at(-4.0, 7.0), at(4.0, 7.0)], st);
        }
        Glyph::Headphones => {
            painter.add(egui::Shape::line(arc(0.0, 1.0, 7.0, std::f32::consts::PI, std::f32::consts::TAU, 14), st));
            painter.rect_filled(Rect::from_min_max(at(-9.0, 1.0), at(-5.0, 8.0)), 2.0, col);
            painter.rect_filled(Rect::from_min_max(at(5.0, 1.0), at(9.0, 8.0)), 2.0, col);
        }
        Glyph::Bars => {
            for (i, h) in [3.0f32, 7.0, 10.0, 6.0, 3.0].iter().enumerate() {
                let x = -7.0 + i as f32 * 3.5;
                painter.line_segment([at(x, -h), at(x, *h)], Stroke::new(1.8 * scale.max(0.9), col));
            }
        }
        Glyph::Apps => {
            for (x, y) in [(-6.0f32, -6.0f32), (1.0, -6.0), (-6.0, 1.0), (1.0, 1.0)] { painter.rect_filled(Rect::from_min_max(at(x, y), at(x + 5.0, y + 5.0)), 1.5, col); }
        }
        Glyph::Trash => {
            painter.line_segment([at(-7.0, -5.0), at(7.0, -5.0)], st);
            painter.line_segment([at(-2.5, -5.0), at(-2.5, -7.5)], st);
            painter.line_segment([at(2.5, -5.0), at(2.5, -7.5)], st);
            painter.add(egui::Shape::line(vec![at(-5.5, -2.5), at(-4.5, 8.0), at(4.5, 8.0), at(5.5, -2.5)], st));
            painter.line_segment([at(-1.5, 0.0), at(-1.5, 5.5)], st);
            painter.line_segment([at(1.5, 0.0), at(1.5, 5.5)], st);
        }
        Glyph::Search => {
            painter.circle_stroke(at(-1.5, -1.5), 5.0 * scale, st);
            painter.line_segment([at(2.2, 2.2), at(7.5, 7.5)], Stroke::new(2.0 * scale.max(0.9), col));
        }
        Glyph::Gear => {
            painter.circle_stroke(c, 3.0 * scale, st);
            for i in 0..8 { let a = i as f32 * std::f32::consts::TAU / 8.0; painter.line_segment([at(5.0 * a.cos(), 5.0 * a.sin()), at(7.5 * a.cos(), 7.5 * a.sin())], Stroke::new(2.2 * scale.max(0.9), col)); }
            painter.circle_stroke(c, 5.2 * scale, Stroke::new(1.4 * scale.max(0.9), col));
        }
        Glyph::Mixer => {
            for (i, k) in [-4.0f32, 0.0, 4.0].iter().enumerate() {
                painter.line_segment([at(-7.0, *k), at(7.0, *k)], st);
                painter.circle_filled(at([-2.0, 3.0, -4.0][i], *k), 2.2 * scale, col);
            }
        }
        Glyph::Device => {
            painter.rect_stroke(Rect::from_min_max(at(-5.0, -8.0), at(5.0, 8.0)), 3.0, st, egui::StrokeKind::Middle);
            painter.circle_stroke(at(0.0, 2.0), 2.5 * scale, st);
            painter.line_segment([at(-2.0, -5.0), at(2.0, -5.0)], st);
        }
    }
}

/// Flat 28px glyph button: hover background and a visible keyboard focus ring.
pub fn glyph_button(ui: &mut egui::Ui, g: Glyph, tint: Option<Color32>, tip: &str) -> egui::Response {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered(), 0.12);
    ui.painter().rect_filled(rect, 8.0, c.tile_hover.gamma_multiply(hv));
    if resp.has_focus() { ui.painter().rect_stroke(rect, 4.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Inside); }
    paint_glyph(ui.painter(), rect.center(), g, tint.unwrap_or(c.text), 1.0);
    resp
}

/// Rounded-square icon tile (strip identity).
pub fn icon_tile(ui: &mut egui::Ui, size: f32, fill: Color32, glyph: Glyph, glyph_col: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    ui.painter().rect_filled(rect, size * 0.28, fill);
    paint_glyph(ui.painter(), rect.center(), glyph, glyph_col, size / 36.0 * 1.15);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Palette for channel tiles: flat, mid-saturation, readable glyph on top.
pub fn tile_hue(i: usize, dark: bool) -> Color32 {
    let hues: [(u8, u8, u8); 7] = [(0xE0, 0xB9, 0x3A), (0xC8, 0x56, 0x7F), (0xD0, 0x60, 0x5E), (0x3B, 0xA3, 0xE0), (0x8E, 0x6B, 0xD1), (0x4D, 0xB5, 0xA0), (0xE0, 0x8A, 0x3A)];
    let (r, g, b) = hues[i % hues.len()];
    if dark { Color32::from_rgb(r, g, b) } else { Color32::from_rgb((r as f32 * 0.92) as u8, (g as f32 * 0.92) as u8, (b as f32 * 0.92) as u8) }
}

/// Flat tile with a background response (for click-to-edit); `inner` lays out left-to-right, vertically centred.
pub fn tile<R>(ui: &mut egui::Ui, size: Vec2, fill: Color32, id: egui::Id, inner: impl FnOnce(&mut egui::Ui, bool) -> R) -> (egui::Response, R) {
    let c = p(ui);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let hovered = ui.rect_contains_pointer(rect);
    let bg = ui.interact(rect, id, Sense::click());
    let hv = ease(ui.ctx(), id.with("hov"), bg.hovered() && fill == c.tile, 0.14);
    let fill = if fill == c.tile { lerp_color(c.tile, c.tile_hover, hv) } else { fill };
    ui.painter().rect_filled(rect, 12.0, fill);
    ui.painter().rect_stroke(rect, 12.0, Stroke::new(1.0, c.tile_border), egui::StrokeKind::Inside);
    if glass() { // specular edge: a faint light catching the top of the glass
        let hl = if ui.visuals().dark_mode { Color32::from_white_alpha(46) } else { Color32::from_white_alpha(230) };
        ui.painter().line_segment([rect.left_top() + Vec2::new(13.0, 1.0), rect.right_top() + Vec2::new(-13.0, 1.0)], Stroke::new(1.0, hl));
    }
    let inner_rect = rect.shrink2(Vec2::new(10.0, 0.0));
    // a child ui draws on top without moving the parent layout cursor (scope_builder would)
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let r = inner(&mut child, hovered);
    (bg, r)
}

pub fn db_text(v: f32) -> String {
    if v < 0.001 { "-inf dB".into() } else { format!("{:+.1} dB", 20.0 * v.log10()) }
}

/// Pill fader 0..1.5 (1.0 = 0 dB): flat track, quiet fill, round thumb. Double-click resets to 0 dB.
pub fn fader(ui: &mut egui::Ui, v: &mut f32, width: f32) -> bool {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click_and_drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let (x0, x1) = (rect.left() + 7.0, rect.right() - 7.0);
    let mut changed = false;
    if (resp.dragged() || resp.clicked()) && !resp.double_clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let mut n = ((pos.x - x0) / (x1 - x0) * 1.5).clamp(0.0, 1.5);
            if (n - 1.0).abs() < 0.03 { n = 1.0; }
            if (n - *v).abs() > 1e-4 { *v = n; changed = true; }
        }
    }
    if resp.double_clicked() { *v = 1.0; changed = true; }
    if resp.has_focus() {
        let step = ui.input(|i| (i.key_pressed(egui::Key::ArrowRight) as i32 - i.key_pressed(egui::Key::ArrowLeft) as i32) as f32 * 0.02);
        if step != 0.0 { *v = (*v + step).clamp(0.0, 1.5); changed = true; }
    }
    let cy = rect.center().y;
    let track = Rect::from_min_max(Pos2::new(rect.left(), cy - 4.0), Pos2::new(rect.right(), cy + 4.0));
    ui.painter().rect_filled(track, 4.0, c.track);
    let tx = x0 + (x1 - x0) * (*v / 1.5);
    let mut fill = track;
    fill.set_right(tx);
    if *v > 0.001 { ui.painter().rect_filled(fill, 4.0, c.track_fill); }
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered() || resp.dragged(), 0.12);
    ui.painter().circle_filled(Pos2::new(tx, cy), 6.5 + 1.5 * hv, c.thumb);
    if resp.has_focus() { ui.painter().rect_stroke(rect, 4.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Outside); }
    if resp.hovered() || resp.dragged() { resp.on_hover_text(db_text(*v)); }
    changed
}

/// Level indicator glyph: green when there is signal.
pub fn activity_color(ui: &egui::Ui, db: f32) -> Color32 { if db > -50.0 { p(ui).ok } else { p(ui).muted } }

pub fn caption(ui: &mut egui::Ui, text: impl Into<String>) {
    let c = p(ui);
    ui.label(egui::RichText::new(text.into()).size(12.0).color(c.muted));
}

pub fn text_at(painter: &egui::Painter, pos: Pos2, align: Align2, s: &str, size: f32, col: Color32) {
    painter.text(pos, align, s, FontId::proportional(size), col);
}

/// Paint a glyph at a point (for custom-laid-out spots such as sidebar rows).
pub fn glyph_at(ui: &egui::Ui, center: Pos2, g: Glyph, col: Color32) { paint_glyph(ui.painter(), center, g, col, 1.0); }

/// Left-aligned, truncating label in a fixed box.
pub fn left_label(ui: &mut egui::Ui, w: f32, h: f32, text: egui::RichText) -> egui::Response {
    ui.allocate_ui_with_layout(Vec2::new(w, h), egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(text).truncate().sense(Sense::click()))).inner
}

// ================================================================= motion
/// 0 -> 1 over `secs` since the first time this id was seen (for entrance animations). Keeps repainting while running.
pub fn appear(ctx: &egui::Context, id: egui::Id, secs: f32) -> f32 {
    let t0 = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, std::time::Instant::now));
    let t = (t0.elapsed().as_secs_f32() / secs).clamp(0.0, 1.0);
    if t < 1.0 { ctx.request_repaint(); }
    if reduced_motion() { return 1.0; }
    1.0 - 2.0f32.powf(-10.0 * t) // ease-out expo: arrives fast, settles softly
}

/// Forget an `appear` id so the animation plays again next time.
pub fn reset_appear(ctx: &egui::Context, id: egui::Id) { ctx.data_mut(|d| d.remove::<std::time::Instant>(id)); }

/// Smooth 0..1 follower of a bool (hover, selection...).
pub fn ease(ctx: &egui::Context, id: egui::Id, on: bool, secs: f32) -> f32 {
    let target = if on { 1.0 } else { 0.0 };
    if reduced_motion() { return target; }
    // exponential smoothing: fast start, soft landing, interruptible (no restart when the target flips)
    let key = id.with("smooth");
    let cur: f32 = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(key, || target));
    let dt = ctx.input(|i| i.stable_dt).min(0.05);
    let mut next = cur + (target - cur) * (1.0 - (-(5.0 / secs.max(0.01)) * dt).exp());
    if (next - target).abs() < 0.002 { next = target; } else { ctx.request_repaint(); }
    ctx.data_mut(|d| d.insert_temp(key, next));
    next
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Rotating arc for "working" states.
pub fn spinner(ui: &egui::Ui, center: Pos2, radius: f32, col: Color32) {
    let t = ui.input(|i| i.time) as f32;
    let a0 = t * 5.0;
    let pts: Vec<Pos2> = (0..=18).map(|i| { let a = a0 + i as f32 * 0.22; Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin()) }).collect();
    ui.painter().add(egui::Shape::line(pts, Stroke::new(2.0, col)));
    ui.ctx().request_repaint();
}

/// Effect colours: each kind has its own hue so a chain reads at a glance.
pub fn fx_color(kind: &str, dark: bool) -> Color32 {
    let (d, l) = match kind {
        "eq" => ((0x6E, 0xA8, 0xFF), (0x2B, 0x5B, 0xD7)),
        "gate" => ((0x5C, 0xD0, 0x8A), (0x1B, 0x8A, 0x4C)),
        "comp" => ((0xF0, 0xB4, 0x4A), (0xB0, 0x72, 0x0B)),
        "gain" => ((0xC4, 0xC4, 0xC4), (0x55, 0x55, 0x55)),
        _ => ((0xB4, 0x8C, 0xFF), (0x6B, 0x45, 0xC9)), // plugin
    };
    let (r, g, b) = if dark { d } else { l };
    Color32::from_rgb(r, g, b)
}

/// Labelled parameter slider: `label  ───●───  value unit`. Returns true while the value changes.
pub fn param_slider(ui: &mut egui::Ui, label: &str, v: &mut f32, min: f32, max: f32, unit: &str, color: Color32, log: bool) -> bool {
    let c = p(ui);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(96.0, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| { ui.label(egui::RichText::new(label).size(13.0).color(c.muted)); });
        let w = (ui.available_width() - 84.0).max(60.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::click_and_drag());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let (x0, x1) = (rect.left() + 7.0, rect.right() - 7.0);
        let to_t = |x: f32| ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
        let from_t = |t: f32| if log { (min.ln() + t * (max.ln() - min.ln())).exp() } else { min + t * (max - min) };
        let cur_t = if log { ((*v).max(min).ln() - min.ln()) / (max.ln() - min.ln()) } else { (*v - min) / (max - min) };
        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() { let n = from_t(to_t(pos.x)); if (n - *v).abs() > 1e-6 { *v = n; changed = true; } }
        }
        if resp.double_clicked() { /* keep: no default known here */ }
        let hover = ease(ui.ctx(), resp.id.with("h"), resp.hovered() || resp.dragged(), 0.12);
        let cy = rect.center().y;
        let track = Rect::from_min_max(Pos2::new(rect.left(), cy - 3.0), Pos2::new(rect.right(), cy + 3.0));
        ui.painter().rect_filled(track, 3.0, c.track);
        let tx = x0 + (x1 - x0) * cur_t.clamp(0.0, 1.0);
        let mut fill = track;
        fill.set_right(tx);
        ui.painter().rect_filled(fill, 3.0, color);
        ui.painter().circle_filled(Pos2::new(tx, cy), 6.0 + 2.0 * hover, c.text);
        ui.painter().circle_stroke(Pos2::new(tx, cy), 6.0 + 2.0 * hover, Stroke::new(2.0, color));
        let txt = if unit.is_empty() { format!("{:.2}", *v) } else if unit == "Hz" && *v >= 1000.0 { format!("{:.1} kHz", *v / 1000.0) } else if unit == ":1" { format!("{:.1}:1", *v) } else if unit == "ms" || unit == "Hz" { format!("{:.0} {unit}", *v) } else { format!("{:+.1} {unit}", *v) };
        ui.allocate_ui_with_layout(Vec2::new(76.0, 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(egui::RichText::new(txt).size(13.0).monospace()); });
    });
    changed
}

/// Horizontal level meter with a dB readout, flat colours.
pub fn level_bar(ui: &mut egui::Ui, db: f32, width: f32, height: f32) {
    let c = p(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter().rect_filled(rect, height / 2.0, c.track);
    let f = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let col = if db > -3.0 { c.danger } else if db > -12.0 { c.warn } else { c.ok };
    let mut r = rect;
    r.set_width((rect.width() * f).max(if f > 0.0 { height } else { 0.0 }));
    ui.painter().rect_filled(r, height / 2.0, col);
}

/// Draw a texture (app icon) filling `rect`.
pub fn paint_texture(painter: &egui::Painter, tex: egui::TextureId, rect: Rect) {
    painter.image(tex, rect, Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)), Color32::WHITE);
}

/// Glyph drawn at an arbitrary scale (big icon in dialogs).
pub fn glyph_scaled(ui: &egui::Ui, center: Pos2, g: Glyph, col: Color32, scale: f32) { paint_glyph(ui.painter(), center, g, col, scale); }

/// Square tile showing an app icon (texture) or, without one, a flat hue with a glyph.
pub fn strip_icon(ui: &mut egui::Ui, size: f32, tex: Option<egui::TextureId>, fill: Color32, glyph: Glyph, ink: Color32) -> egui::Response {
    let c = p(ui);
    match tex {
        Some(t) => {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
            ui.painter().rect_filled(rect, 6.0, c.card);
            paint_texture(ui.painter(), t, Rect::from_center_size(rect.center(), Vec2::splat(size * 0.72)));
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        }
        None => icon_tile(ui, size, fill, glyph, ink),
    }
}

/// Pill switch with a gliding knob: `label` on the left, switch on the right. Returns true when toggled.
pub fn toggle(ui: &mut egui::Ui, on: &mut bool, label: &str) -> bool {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut changed = false;
    if resp.clicked() { *on = !*on; changed = true; }
    let t = ease(ui.ctx(), resp.id.with("on"), *on, 0.18);
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered(), 0.12);
    ui.painter().rect_filled(rect, 10.0, c.tile_hover.gamma_multiply(hv * 0.6));
    ui.painter().text(rect.left_center() + Vec2::new(10.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), c.text);
    let sw = Rect::from_center_size(rect.right_center() - Vec2::new(36.0, 0.0), Vec2::new(40.0, 22.0));
    ui.painter().rect_filled(sw, 11.0, lerp_color(c.track, c.accent, t));
    let knob_x = sw.left() + 11.0 + (sw.width() - 22.0) * t;
    ui.painter().circle_filled(Pos2::new(knob_x, sw.center().y), 8.5, if ui.visuals().dark_mode && t > 0.5 { Color32::from_rgb(0x0B, 0x12, 0x20) } else { Color32::WHITE });
    if resp.has_focus() { ui.painter().rect_stroke(rect, 10.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Inside); }
    changed
}

/// Compact on/off switch (no label) in the effect's own colour.
pub fn switch(ui: &mut egui::Ui, on: &mut bool, accent: Color32) -> bool {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if *on { "On: click to bypass" } else { "Off: click to enable" });
    let mut changed = false;
    if resp.clicked() { *on = !*on; changed = true; }
    let t = ease(ui.ctx(), resp.id.with("on"), *on, 0.18);
    let sw = Rect::from_center_size(rect.center(), Vec2::new(40.0, 22.0));
    ui.painter().rect_filled(sw, 11.0, lerp_color(c.track, accent, t));
    let knob_x = sw.left() + 11.0 + (sw.width() - 22.0) * t;
    ui.painter().circle_filled(Pos2::new(knob_x, sw.center().y), 8.5, if ui.visuals().dark_mode && t > 0.5 { Color32::from_rgb(0x0B, 0x12, 0x20) } else { Color32::WHITE });
    if resp.has_focus() { ui.painter().rect_stroke(sw.expand(2.0), 13.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Inside); }
    changed
}
