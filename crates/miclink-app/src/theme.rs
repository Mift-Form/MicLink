//! Flat Wave-Link-like theme: dark/light follow the system, tiles on a quiet background, pill faders,
//! drawn glyphs (no emoji, no bitmaps, no gradients, no shadows). 8px-ish grid.
use eframe::egui::{self, epaint::Shadow, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Theme, Vec2};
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
    pub track: Color32,
    pub track_fill: Color32,
    pub thumb: Color32,
    // aliases used by generic widgets
    pub surface: Color32,
    pub raised: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 { Color32::from_rgb(r, g, b) }

pub fn pal(dark: bool) -> Pal {
    let mut p = if dark {
        Pal { bg: rgb(0x23, 0x23, 0x23), sidebar: rgb(0x1C, 0x1C, 0x1C), tile: rgb(0x2D, 0x2D, 0x2D), tile_hover: rgb(0x36, 0x36, 0x36), tile_border: rgb(0x2D, 0x2D, 0x2D),
              text: rgb(0xF2, 0xF2, 0xF2), muted: rgb(0xA0, 0xA0, 0xA0), accent: rgb(0x7B, 0xA6, 0xFF),
              danger: rgb(0xFF, 0x6B, 0x62), danger_tile: rgb(0x4A, 0x22, 0x22), elevated: rgb(0x1F, 0x1F, 0x1F), card: rgb(0x2B, 0x2B, 0x2B), ok: rgb(0x4C, 0xD0, 0x7A),
              track: rgb(0x45, 0x45, 0x45), track_fill: rgb(0x5E, 0x5E, 0x5E), thumb: rgb(0xB0, 0xB0, 0xB0),
              surface: rgb(0x2D, 0x2D, 0x2D), raised: rgb(0x38, 0x38, 0x38) }
    } else {
        Pal { bg: rgb(0xF3, 0xF3, 0xF3), sidebar: rgb(0xEA, 0xEA, 0xEA), tile: rgb(0xFF, 0xFF, 0xFF), tile_hover: rgb(0xF7, 0xF7, 0xF7), tile_border: rgb(0xE2, 0xE2, 0xE2),
              text: rgb(0x16, 0x16, 0x16), muted: rgb(0x5C, 0x5C, 0x5C), accent: rgb(0x2B, 0x5B, 0xD7),
              danger: rgb(0xC4, 0x30, 0x2B), danger_tile: rgb(0xF9, 0xDD, 0xDA), elevated: rgb(0xFF, 0xFF, 0xFF), card: rgb(0xF2, 0xF2, 0xF2), ok: rgb(0x1B, 0x8A, 0x4C),
              track: rgb(0xD4, 0xD4, 0xD4), track_fill: rgb(0xA8, 0xA8, 0xA8), thumb: rgb(0x6A, 0x6A, 0x6A),
              surface: rgb(0xFF, 0xFF, 0xFF), raised: rgb(0xEE, 0xEE, 0xEE) }
    };
    p.surface = p.tile;
    p
}

static REDUCED_MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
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
pub enum Glyph { ChevronUp, Apps, Trash, Speaker, SpeakerOff, Plus, Close, Mic, Monitor, Headphones, Bars, Gear, Mixer, Chevron, Window, Folder, Flow, Wave, Stop, Play, Pencil, Shuffle, Note, Grip, Upload }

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
        Glyph::Window => {
            painter.rect_stroke(Rect::from_min_max(at(-7.5, -6.0), at(7.5, 6.5)), 2.0, st, egui::StrokeKind::Middle);
            painter.line_segment([at(-7.5, -2.5), at(7.5, -2.5)], st);
        }
        Glyph::Wave => {
            for (i, h) in [2.0f32, 5.0, 8.0, 3.5, 6.5, 4.0, 1.5].iter().enumerate() {
                let x = -7.5 + i as f32 * 2.5;
                painter.line_segment([at(x, -h), at(x, *h)], Stroke::new(1.4 * scale.max(0.9), col));
            }
        }
        Glyph::Stop => { painter.rect_stroke(Rect::from_min_max(at(-5.0, -5.0), at(5.0, 5.0)), 1.5, st, egui::StrokeKind::Middle); }
        Glyph::Play => { painter.add(egui::Shape::closed_line(vec![at(-4.0, -6.0), at(6.0, 0.0), at(-4.0, 6.0)], st)); }
        Glyph::Pencil => {
            painter.add(egui::Shape::closed_line(vec![at(-6.5, 6.5), at(-5.5, 2.5), at(3.5, -6.5), at(6.5, -3.5), at(-2.5, 5.5)], st));
            painter.line_segment([at(1.2, -4.2), at(4.2, -1.2)], st);
        }
        Glyph::Shuffle => {
            painter.add(egui::Shape::line(vec![at(-7.0, -4.0), at(-3.5, -4.0), at(2.0, 4.0), at(6.0, 4.0)], st));
            painter.line_segment([at(-7.0, 4.0), at(-3.5, 4.0)], st);
            painter.line_segment([at(-3.5, 4.0), at(-1.8, 1.6)], st);
            painter.line_segment([at(0.4, -1.6), at(2.0, -4.0)], st);
            painter.line_segment([at(2.0, -4.0), at(6.0, -4.0)], st);
            for y in [-4.0, 4.0] { painter.add(egui::Shape::line(vec![at(4.5, y - 2.5), at(7.0, y), at(4.5, y + 2.5)], st)); }
        }
        Glyph::Note => {
            painter.circle_stroke(at(-4.0, 5.0), 2.4 * scale, st);
            painter.circle_stroke(at(4.5, 3.5), 2.4 * scale, st);
            painter.add(egui::Shape::line(vec![at(-1.6, 5.0), at(-1.6, -5.0), at(6.9, -6.5), at(6.9, 3.5)], st));
        }
        Glyph::Grip => { for x in [-2.5, 2.5] { for y in [-4.5, 0.0, 4.5] { painter.circle_filled(at(x, y), 1.2 * scale, col); } } }
        Glyph::Upload => {
            painter.line_segment([at(0.0, 4.0), at(0.0, -7.0)], st);
            painter.add(egui::Shape::line(vec![at(-4.0, -3.0), at(0.0, -7.0), at(4.0, -3.0)], st));
            painter.add(egui::Shape::line(vec![at(-7.0, 3.0), at(-7.0, 7.0), at(7.0, 7.0), at(7.0, 3.0)], st));
        }
        Glyph::Flow => {
            painter.add(egui::Shape::line(vec![at(5.5, -5.0), at(1.0, -5.0), at(-2.5, 0.0), at(1.0, 5.0), at(5.5, 5.0)], st));
            painter.line_segment([at(-6.0, 0.0), at(-2.5, 0.0)], st);
            for (x, y) in [(-6.5, 0.0), (6.0, -5.0), (6.0, 5.0)] { painter.circle_filled(at(x, y), 2.4 * scale, col); }
        }
        Glyph::Folder => { painter.add(egui::Shape::closed_line(vec![at(-7.5, -5.5), at(-2.0, -5.5), at(0.0, -3.0), at(7.5, -3.0), at(7.5, 6.0), at(-7.5, 6.0)], st)); }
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

/// Flat tile with a background response (for click-to-edit) that lights up green by `glow` (0..1, the sound in it); `inner` lays out left-to-right, vertically centred.
pub fn tile<R>(ui: &mut egui::Ui, size: Vec2, fill: Color32, glow: f32, id: egui::Id, inner: impl FnOnce(&mut egui::Ui, bool) -> R) -> (egui::Response, R) {
    let c = p(ui);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let hovered = ui.rect_contains_pointer(rect);
    let bg = ui.interact(rect, id, Sense::click());
    let hv = ease(ui.ctx(), id.with("hov"), bg.hovered() && fill == c.tile, 0.14);
    let fill = if fill == c.tile { lerp_color(c.tile, c.tile_hover, hv) } else { fill };
    ui.painter().rect_filled(rect, 12.0, lerp_color(fill, c.ok, GLOW * glow));
    ui.painter().rect_stroke(rect, 12.0, Stroke::new(1.0, lerp_color(c.tile_border, c.ok, 0.8 * glow)), egui::StrokeKind::Inside);
    let inner_rect = rect.shrink2(Vec2::new(10.0, 0.0));
    // a child ui draws on top without moving the parent layout cursor (scope_builder would)
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let r = inner(&mut child, hovered);
    (bg, r)
}

/// Share of green in a tile at full level: clearly lit, with its text still easy to read.
const GLOW: f32 = 0.42;
/// Secondary text on a tile, kept readable while the tile is lit.
pub fn muted_on(c: &Pal, glow: f32) -> Color32 { lerp_color(c.muted, c.text, glow) }

/// Where a level sits on a meter, 0..1.
pub fn meter_pos(db: f32) -> f32 { ((db + 54.0) / 54.0).clamp(0.0, 1.0) }

pub fn db_text(v: f32) -> String {
    if v < 0.001 { "-inf dB".into() } else { format!("{:+.1} dB", 20.0 * v.log10()) }
}

/// Pill fader 0..1.5 (1.0 = 0 dB) with the live level inside its track: a green bar per side and a mark at the last
/// peak. Double-click resets to 0 dB.
pub fn fader(ui: &mut egui::Ui, v: &mut f32, width: f32, level: &crate::Level) -> bool {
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
    let track = Rect::from_min_max(Pos2::new(rect.left(), cy - 6.0), Pos2::new(rect.right(), cy + 6.0));
    ui.painter().rect_filled(track, 6.0, c.track);
    let tx = x0 + (x1 - x0) * (*v / 1.5);
    let at = |db: f32| track.left() + track.width() * meter_pos(db);
    for (db, top) in level.sides.into_iter().zip([track.top() + 0.5, cy + 0.5]) {
        // cut from a full-length bar, so it keeps the round ends of the track
        let full = Rect::from_min_max(Pos2::new(track.left() + 0.5, top), Pos2::new(track.right() - 0.5, top + 5.0));
        let clip = full.with_max_x(at(db)).intersect(ui.clip_rect());
        let round = if top < cy { CornerRadius { nw: 5, ne: 5, sw: 1, se: 1 } } else { CornerRadius { nw: 1, ne: 1, sw: 5, se: 5 } };
        if clip.width() > 0.5 { ui.painter().with_clip_rect(clip).rect_filled(full, round, c.ok); }
    }
    if meter_pos(level.hold) > 0.02 { ui.painter().vline(at(level.hold).min(track.right() - 3.0), track.y_range(), Stroke::new(1.5, c.text)); }
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered() || resp.dragged(), 0.12);
    ui.painter().circle_filled(Pos2::new(tx, cy), 6.5 + 1.5 * hv, c.thumb);
    if resp.has_focus() { ui.painter().rect_stroke(rect, 4.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Outside); }
    if resp.hovered() || resp.dragged() { resp.on_hover_text(db_text(*v)); }
    changed
}

pub fn caption(ui: &mut egui::Ui, text: impl Into<String>) {
    let c = p(ui);
    ui.label(egui::RichText::new(text.into()).size(12.0).color(c.muted));
}

/// Paint a glyph at a point (for custom-laid-out spots such as sidebar rows).
pub fn glyph_at(ui: &egui::Ui, center: Pos2, g: Glyph, col: Color32) { paint_glyph(ui.painter(), center, g, col, 1.0); }

/// Left-aligned, truncating label in a fixed box.
pub fn left_label(ui: &mut egui::Ui, w: f32, h: f32, text: egui::RichText) -> egui::Response {
    ui.allocate_ui_with_layout(Vec2::new(w, h), egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(text).truncate().selectable(false))).inner
}

// ================================================================= motion
/// Test hook: MICLINK_SLOWMO=10 stretches entrance animations so they can be captured half way.
fn slowmo() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("MICLINK_SLOWMO").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0))
}

/// 0 -> 1 over `secs` from the moment this id shows up; starts over if it was gone for a frame (closed, removed
/// and added again). Keeps repainting while running.
pub fn appear(ctx: &egui::Context, id: egui::Id, secs: f32) -> f32 {
    let pass = ctx.cumulative_pass_nr();
    let t0 = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_insert_with(id, || (std::time::Instant::now(), pass));
        if pass > s.1 + 1 { s.0 = std::time::Instant::now(); }
        s.1 = pass;
        s.0
    });
    let t = (t0.elapsed().as_secs_f32() / (secs * slowmo())).clamp(0.0, 1.0);
    if t < 1.0 { ctx.request_repaint(); }
    if reduced_motion() { return 1.0; }
    1.0 - (1.0 - t).powi(3) // ease-out: quick start, soft landing, slow enough to be seen
}

/// Where something that glides towards `target` is right now. It starts there when it (re)appears; `held` puts it
/// there at once (while it follows the pointer).
pub fn glide(ctx: &egui::Context, id: egui::Id, target: f32, held: bool) -> f32 {
    let pass = ctx.cumulative_pass_nr();
    let dt = ctx.input(|i| i.stable_dt).min(0.05) / slowmo();
    let (now, moving) = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_insert_with(id, || (target, pass));
        if held || reduced_motion() || pass > s.1 + 1 { s.0 = target; }
        else { s.0 += (target - s.0) * (1.0 - (-18.0 * dt).exp()); if (target - s.0).abs() < 0.5 { s.0 = target; } }
        s.1 = pass;
        (s.0, s.0 != target)
    });
    if moving { ctx.request_repaint(); }
    now
}

/// A fixed-size tile that unfolds: `k` is how much of its width and height is there yet (1 = all). It is drawn
/// `offset` away from its place in the layout; `lifted` draws it above the others, outlined (it is being dragged).
pub fn grow<R>(ui: &mut egui::Ui, full: Vec2, k: Vec2, offset: Vec2, lifted: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (r, _) = ui.allocate_exact_size(full * k, Sense::hover());
    let at = Rect::from_min_size(r.min + offset, full);
    let mut builder = egui::UiBuilder::new().max_rect(at).layout(egui::Layout::left_to_right(egui::Align::Min));
    if lifted { builder = builder.layer_id(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("lifted"))); }
    let mut child = ui.new_child(builder);
    if k.x < 1.0 || k.y < 1.0 { child.set_clip_rect(r.translate(offset).intersect(ui.clip_rect())); child.multiply_opacity(k.x.min(k.y)); }
    let out = add(&mut child);
    if lifted { let c = p(&child); child.painter().rect_stroke(at, 12.0, Stroke::new(1.5, c.accent), egui::StrokeKind::Outside); }
    out
}

/// The same for a block whose height is only known once drawn (cards in a list): it opens downwards, pushing the rest.
pub fn reveal(ui: &mut egui::Ui, id: egui::Id, add: impl FnOnce(&mut egui::Ui)) {
    let t = appear(ui.ctx(), id, 0.3);
    let key = id.with("height");
    let known: f32 = ui.ctx().data(|d| d.get_temp(key)).unwrap_or(0.0);
    let (start, w) = (ui.cursor().min, ui.available_width());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(start, Vec2::new(w, 10_000.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    if t < 1.0 {
        let mut clip = child.clip_rect();
        clip.max.y = clip.max.y.min(start.y + known * t);
        child.set_clip_rect(clip);
        child.multiply_opacity(t);
    }
    add(&mut child);
    let full = child.min_rect().height();
    ui.ctx().data_mut(|d| d.insert_temp(key, full));
    ui.advance_cursor_after_rect(Rect::from_min_size(start, Vec2::new(w, full * t)));
}

/// Call first inside a drop-down list: its rows unroll from the top.
pub fn unfold(ui: &mut egui::Ui) {
    let t = appear(ui.ctx(), ui.scope_id().with("unfold"), 0.22);
    if t >= 1.0 { return; }
    let mut clip = ui.clip_rect();
    clip.max.y = clip.max.y.min(ui.cursor().top() + 260.0 * t);
    ui.set_clip_rect(clip);
}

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

/// Labelled parameter slider: `label  â”€â”€â”€â—â”€â”€â”€  value unit`. Returns true while the value changes.
pub fn param_slider(ui: &mut egui::Ui, label: &str, v: &mut f32, min: f32, max: f32, unit: &str, color: Color32, log: bool) -> bool {
    let mut t = if log { ((*v).max(min).ln() - min.ln()) / (max.ln() - min.ln()) } else { (*v - min) / (max - min) };
    let txt = if unit.is_empty() { format!("{:.2}", *v) } else if unit == "Hz" && *v >= 1000.0 { format!("{:.1} kHz", *v / 1000.0) } else if unit == ":1" { format!("{:.1}:1", *v) } else if unit == "ms" || unit == "Hz" { format!("{:.0} {unit}", *v) } else { format!("{:+.1} {unit}", *v) };
    if !param_row(ui, label, &mut t, &txt, color, 0) { return false; }
    *v = if log { (min.ln() + t * (max.ln() - min.ln())).exp() } else { min + t * (max - min) };
    true
}

/// One parameter: name, slider and value in fixed columns, so every row of every effect lines up.
/// `t` is 0..1; `steps` > 0 makes it snap to that many intervals. Arrow keys move it when focused.
pub fn param_row(ui: &mut egui::Ui, label: &str, t: &mut f32, value: &str, color: Color32, steps: i32) -> bool {
    const LABEL: f32 = 112.0;
    const VALUE: f32 = 78.0;
    let c = p(ui);
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
    let clipped = |s: &str, w: f32, font: FontId, col: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font, col);
        job.wrap = egui::text::TextWrapping::truncate_at_width(w);
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let g = clipped(label, LABEL - 6.0, FontId::proportional(13.0), c.muted);
    let elided = g.elided;
    ui.painter().galley(Pos2::new(row.left(), row.center().y - g.size().y / 2.0), g, c.muted);
    let g = clipped(value, VALUE - 4.0, FontId::proportional(13.0), c.text);
    ui.painter().galley(Pos2::new(row.right() - g.size().x, row.center().y - g.size().y / 2.0), g, c.text);
    if elided { ui.interact(Rect::from_min_size(row.min, Vec2::new(LABEL, row.height())), ui.next_auto_id().with("name"), Sense::hover()).on_hover_text(label); }

    let rect = Rect::from_min_max(Pos2::new(row.left() + LABEL, row.top()), Pos2::new(row.right() - VALUE - 8.0, row.bottom()));
    let id = ui.next_auto_id().with(label);
    ui.skip_ahead_auto_ids(1);
    slide_bar(ui, rect, id, t, color, steps)
}

/// A thin slider filling `rect`, `t` from 0 to 1.
fn slide_bar(ui: &mut egui::Ui, rect: Rect, id: egui::Id, t: &mut f32, color: Color32, steps: i32) -> bool {
    let c = p(ui);
    let resp = ui.interact(rect, id, Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let (x0, x1) = (rect.left() + 8.0, rect.right() - 8.0);
    let snap = |x: f32| if steps > 0 { (x * steps as f32).round() / steps as f32 } else { x }.clamp(0.0, 1.0);
    let mut n = *t;
    if resp.dragged() || resp.clicked() { if let Some(pos) = resp.interact_pointer_pos() { n = snap((pos.x - x0) / (x1 - x0)); } }
    if resp.has_focus() {
        let d = ui.input(|i| i.key_pressed(egui::Key::ArrowRight) as i32 - i.key_pressed(egui::Key::ArrowLeft) as i32) as f32;
        if d != 0.0 { n = snap(n + d * if steps > 0 { 1.0 / steps as f32 } else { 0.01 }); }
    }
    let changed = (n - *t).abs() > 1e-6;
    *t = n;
    let hv = ease(ui.ctx(), resp.id.with("h"), resp.hovered() || resp.dragged(), 0.12);
    let (cy, tx) = (rect.center().y, x0 + (x1 - x0) * n.clamp(0.0, 1.0));
    let track = Rect::from_min_max(Pos2::new(rect.left(), cy - 2.5), Pos2::new(rect.right(), cy + 2.5));
    ui.painter().rect_filled(track, 2.5, c.track);
    ui.painter().rect_filled(Rect::from_min_max(track.min, Pos2::new(tx, track.bottom())), 2.5, color);
    ui.painter().circle_filled(Pos2::new(tx, cy), 6.5 + 1.5 * hv, color);
    ui.painter().circle_filled(Pos2::new(tx, cy), 3.0, c.card);
    if resp.has_focus() { ui.painter().rect_stroke(rect, 6.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Outside); }
    changed
}

/// The same slider without name and value.
pub fn slider(ui: &mut egui::Ui, width: f32, t: &mut f32, color: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::hover());
    slide_bar(ui, rect, resp.id.with("bar"), t, color, 0)
}

/// Button with a glyph and a label, at least `width` wide, content centred. `strong` is for the one main action.
pub fn text_button(ui: &mut egui::Ui, g: Option<Glyph>, label: &str, width: f32, strong: bool, ink: Option<Color32>) -> egui::Response {
    let c = p(ui);
    let ink = ink.unwrap_or(if strong { c.bg } else { c.text });
    let text = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(14.0), ink);
    let content = text.size().x + if g.is_some() { 24.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new((content + 28.0).max(width), 34.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered(), 0.12);
    let (rest, over) = if strong { (c.text, lerp_color(c.text, c.muted, 0.35)) } else { (c.raised, lerp_color(c.raised, c.track, 0.7)) };
    ui.painter().rect_filled(rect, 9.0, lerp_color(rest, over, hv));
    if resp.has_focus() { ui.painter().rect_stroke(rect, 9.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Outside); }
    let mut x = rect.center().x - content / 2.0;
    if let Some(g) = g { paint_glyph(ui.painter(), Pos2::new(x + 8.0, rect.center().y), g, ink, 0.85); x += 24.0; }
    ui.painter().galley(Pos2::new(x, rect.center().y - text.size().y / 2.0), text, ink);
    resp
}

/// Draw a texture (app icon) filling `rect`.
pub fn paint_texture(painter: &egui::Painter, tex: egui::TextureId, rect: Rect, opacity: f32) {
    painter.image(tex, rect, Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)), Color32::WHITE.gamma_multiply(opacity));
}

/// One line of text starting at `at` (vertically centred on it), cut with "…" when wider than `w`.
pub fn short_text(ui: &egui::Ui, at: Pos2, text: &str, size: f32, col: Color32, w: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), FontId::proportional(size), col);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w.max(0.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(Pos2::new(at.x, at.y - g.size().y / 2.0), g, col);
}

/// Heading of a page, with an optional line below it.
pub fn page_title(ui: &mut egui::Ui, title: &str, sub: Option<&str>) {
    ui.label(egui::RichText::new(title).size(28.0).strong());
    if let Some(s) = sub { ui.add_space(-4.0); ui.label(egui::RichText::new(s).size(13.0).color(p(ui).muted)); }
    ui.add_space(14.0);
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
            paint_texture(ui.painter(), t, Rect::from_center_size(rect.center(), Vec2::splat(size * 0.72)), 1.0);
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
