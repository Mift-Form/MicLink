//! Minimal flat theme: neutral greys, one accent, no gradients or shadows. Light/dark follow the system.
//! Spacing is on an 8px grid; every text/background pair is >= 4.5:1, controls/icons >= 3:1.
use eframe::egui::{self, epaint::Shadow, Color32, CornerRadius, Pos2, Stroke, Theme, Vec2};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub track: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 { Color32::from_rgb(r, g, b) }

pub fn pal(dark: bool) -> Pal {
    if dark {
        Pal { bg: rgb(0x12, 0x12, 0x12), surface: rgb(0x1A, 0x1A, 0x1A), raised: rgb(0x24, 0x24, 0x24), border: rgb(0x2E, 0x2E, 0x2E),
              text: rgb(0xEC, 0xEC, 0xEC), muted: rgb(0x9A, 0x9A, 0x9A), accent: rgb(0x7B, 0xA6, 0xFF), on_accent: rgb(0x0B, 0x12, 0x20),
              danger: rgb(0xF2, 0x76, 0x6E), ok: rgb(0x4C, 0xB7, 0x82), warn: rgb(0xE3, 0xB3, 0x41), track: rgb(0x38, 0x38, 0x38) }
    } else {
        Pal { bg: rgb(0xF5, 0xF5, 0xF4), surface: rgb(0xFF, 0xFF, 0xFF), raised: rgb(0xEE, 0xEE, 0xEB), border: rgb(0xDC, 0xDC, 0xD8),
              text: rgb(0x17, 0x17, 0x17), muted: rgb(0x5F, 0x5F, 0x5B), accent: rgb(0x2B, 0x5B, 0xD7), on_accent: rgb(0xFF, 0xFF, 0xFF),
              danger: rgb(0xC2, 0x36, 0x2B), ok: rgb(0x1E, 0x8E, 0x55), warn: rgb(0xA8, 0x74, 0x0B), track: rgb(0xCF, 0xCF, 0xCA) }
    }
}

pub fn dark(ui: &egui::Ui) -> bool { ui.visuals().dark_mode }
pub fn p(ui: &egui::Ui) -> Pal { pal(dark(ui)) }

fn style_for(theme: Theme) -> impl FnOnce(&mut egui::Style) {
    move |s: &mut egui::Style| {
        let d = theme == Theme::Dark;
        let c = pal(d);
        let r = CornerRadius::same(6);
        let v = &mut s.visuals;
        v.panel_fill = c.bg;
        v.window_fill = c.surface;
        v.extreme_bg_color = c.raised; // text fields
        v.faint_bg_color = c.surface;
        v.window_stroke = Stroke::new(1.0, c.border);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_shadow = Shadow::NONE;
        v.popup_shadow = Shadow::NONE;
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        v.selection.bg_fill = c.accent;
        v.selection.stroke = Stroke::new(1.5, c.accent);
        v.hyperlink_color = c.accent;
        v.widgets.noninteractive.bg_fill = c.surface;
        v.widgets.noninteractive.weak_bg_fill = c.surface;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c.border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.inactive.bg_fill = c.track; // slider rail, checkbox box
        v.widgets.inactive.weak_bg_fill = c.raised; // buttons
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, c.border);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.hovered.bg_fill = c.track;
        v.widgets.hovered.weak_bg_fill = c.border;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, c.muted);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.active.bg_fill = c.accent;
        v.widgets.active.weak_bg_fill = c.border;
        v.widgets.active.bg_stroke = Stroke::new(1.0, c.accent);
        v.widgets.active.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.open.weak_bg_fill = c.raised;
        v.widgets.open.bg_stroke = Stroke::new(1.0, c.muted);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.interact_size = Vec2::new(32.0, 28.0);
        s.spacing.slider_rail_height = 4.0;
        s.spacing.slider_width = 120.0;
        s.spacing.combo_width = 120.0;
        s.spacing.window_margin = egui::Margin::same(16);
        s.spacing.menu_margin = egui::Margin::same(8);
        use egui::{FontFamily::Proportional, FontId, TextStyle::*};
        s.text_styles.insert(Heading, FontId::new(18.0, Proportional));
        s.text_styles.insert(Body, FontId::new(14.0, Proportional));
        s.text_styles.insert(Button, FontId::new(14.0, Proportional));
        s.text_styles.insert(Small, FontId::new(12.0, Proportional));
    }
}

/// Install fonts + both themes. The active one follows the system (override for testing: MICLINK_THEME=light|dark).
pub fn setup(ctx: &egui::Context) {
    // Windows' own UI font for a native feel; egui's bundled font is the fallback.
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

// ---------------------------------------------------------------- icons (drawn, no emoji)

#[derive(Clone, Copy, PartialEq)]
pub enum Icon { Speaker, SpeakerOff, Plus, Close }

fn paint_icon(painter: &egui::Painter, c: Pos2, icon: Icon, col: Color32, slash: Color32) {
    let at = |x: f32, y: f32| Pos2::new(c.x + x, c.y + y);
    let st = Stroke::new(1.6, col);
    match icon {
        Icon::Speaker | Icon::SpeakerOff => {
            painter.rect_filled(egui::Rect::from_min_max(at(-7.0, -2.5), at(-3.5, 2.5)), 1.0, col);
            painter.add(egui::Shape::convex_polygon(vec![at(-3.5, -2.5), at(0.5, -6.0), at(0.5, 6.0), at(-3.5, 2.5)], col, Stroke::NONE));
            if icon == Icon::Speaker {
                for rad in [3.5f32, 6.5] {
                    let pts: Vec<Pos2> = (-4..=4).map(|i| { let a = i as f32 * 0.2; at(1.5 + rad * a.cos(), rad * a.sin()) }).collect();
                    painter.add(egui::Shape::line(pts, st));
                }
            } else {
                painter.line_segment([at(-8.0, -8.0), at(8.0, 8.0)], Stroke::new(2.0, slash));
            }
        }
        Icon::Plus => { painter.line_segment([at(-6.0, 0.0), at(6.0, 0.0)], st); painter.line_segment([at(0.0, -6.0), at(0.0, 6.0)], st); }
        Icon::Close => { painter.line_segment([at(-5.0, -5.0), at(5.0, 5.0)], st); painter.line_segment([at(5.0, -5.0), at(-5.0, 5.0)], st); }
    }
}

/// Flat 28px icon button with hover background and a visible keyboard focus ring.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tint: Option<Color32>, tip: &str) -> egui::Response {
    let c = p(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
    if resp.hovered() { ui.painter().rect_filled(rect, 6.0, c.raised); }
    if resp.has_focus() { ui.painter().rect_stroke(rect, 6.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Inside); }
    let col = tint.unwrap_or(if resp.hovered() { c.text } else { c.muted });
    paint_icon(ui.painter(), rect.center(), icon, col, c.danger);
    resp
}

/// Flat bordered surface used for every strip and crosspoint.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let c = p(ui);
    egui::Frame::new().fill(c.surface).stroke(Stroke::new(1.0, c.border)).corner_radius(8.0).inner_margin(12.0).show(ui, add).inner
}

pub fn db_text(v: f32) -> String {
    if v < 0.001 { "-inf dB".into() } else { format!("{:+.1} dB", 20.0 * v.log10()) }
}

/// Slim level meter: flat track, one flat colour (no gradient).
pub fn meter(ui: &mut egui::Ui, db: f32, width: f32) {
    let c = p(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 4.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, c.track);
    let f = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let col = if db > -3.0 { c.danger } else if db > -12.0 { c.warn } else { c.ok };
    let mut r = rect;
    r.set_width(rect.width() * f);
    ui.painter().rect_filled(r, 2.0, col);
}

/// Muted caption text (12px, >= 4.5:1).
pub fn caption(ui: &mut egui::Ui, text: impl Into<String>) {
    let c = p(ui);
    ui.label(egui::RichText::new(text.into()).size(12.0).color(c.muted));
}
