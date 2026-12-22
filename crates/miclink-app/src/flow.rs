//! Audio Flow: the whole setup drawn as a map, from what makes sound to where it is heard. Read-only; clicking a node
//! shows only the paths its audio takes.
use crate::theme::{appear, ease, glyph_at, lerp_color, p, page_title, paint_texture, short_text, tile_hue, Glyph, Pal};
use crate::App;
use eframe::egui::{self, Align2, Color32, Pos2, Rect, Sense, Stroke, TextureId, Vec2};
use miclink_core::config::SourceKind;
use std::collections::HashSet;

const NODE_H: f32 = 58.0;
const GAP: f32 = 12.0;
const LEGEND_H: f32 = 34.0;

struct Node { col: usize, key: String, name: String, sub: String, icon: Option<TextureId>, glyph: Glyph, fill: Option<Color32>, off: bool }
struct Edge { from: usize, to: usize, muted: bool }

fn percent(v: f32) -> String { format!("{:.0}%", v * 100.0) }

fn colors(dark: bool) -> [Color32; 3] {
    let rgb = |v: (u8, u8, u8)| Color32::from_rgb(v.0, v.1, v.2);
    if dark { [rgb((0x12, 0xBC, 0xD6)), rgb((0xDE, 0x4F, 0xF2)), rgb((0x1D, 0xC0, 0x86))] } else { [rgb((0x00, 0x86, 0xA3)), rgb((0xA8, 0x23, 0xC4)), rgb((0x0E, 0x8A, 0x5F))] }
}

fn graph(app: &mut App, ctx: &egui::Context, dark: bool) -> (Vec<Node>, Vec<Edge>) {
    let (mut nodes, mut edges): (Vec<Node>, Vec<Edge>) = (vec![], vec![]);
    let icons: Vec<Vec<Option<TextureId>>> = (0..app.cfg.channels.len()).map(|i| {
        let paths: Vec<Option<String>> = app.cfg.channels[i].apps.iter().map(|a| a.path.clone()).collect();
        paths.into_iter().map(|p| app.icon(ctx, &p?)).collect()
    }).collect();
    let cfg = &app.cfg;
    let hues = cfg.channel_hues();
    let (mut chans, mut mixes) = (vec![], vec![]);
    for (i, c) in cfg.channels.iter().enumerate() {
        let category = c.cable.is_some() || c.pending;
        let glyph = if c.soundboard { Glyph::Wave } else if category { Glyph::Apps } else if c.kind == SourceKind::Loopback { Glyph::Monitor } else { Glyph::Mic };
        let first = nodes.len();
        let input = |key: String, name: String, sub: &str, icon, glyph| Node { col: 0, key: format!("in:{key}"), name, sub: sub.into(), icon, glyph, fill: None, off: false };
        if category {
            for (a, icon) in c.apps.iter().zip(&icons[i]) { nodes.push(input(format!("{}:{}", c.id, a.exe), a.name.clone(), "App", *icon, Glyph::Apps)); }
            if c.apps.is_empty() { nodes.push(input(c.id.clone(), "Empty".into(), "No apps", None, Glyph::Speaker)); }
        } else if c.soundboard {
            nodes.push(input(c.id.clone(), "Sounds".into(), &crate::sounds::count_text(app.sounds.lib.sounds.len()), None, Glyph::Wave));
        } else {
            let name = c.device.clone().map(|d| app.device_name(&d)).unwrap_or_else(|| "Default microphone".into());
            nodes.push(input(c.id.clone(), name, "Device", None, glyph));
        }
        let me = nodes.len();
        nodes.push(Node { col: 1, key: format!("ch:{}", c.id), name: c.name.clone(), sub: if c.muted { "Muted".into() } else { percent(c.volume) }, icon: icons[i].first().copied().flatten(), glyph, fill: Some(tile_hue(hues[i] as usize, dark)), off: c.muted });
        for from in first..me { edges.push(Edge { from, to: me, muted: c.muted }); }
        chans.push(me);
    }
    for m in &cfg.mixes {
        mixes.push(nodes.len());
        nodes.push(Node { col: 2, key: format!("mx:{}", m.id), name: m.name.clone(), sub: if m.muted { "Muted".into() } else { percent(m.volume) }, icon: None, glyph: if m.cable.is_some() || m.pending { Glyph::Apps } else { Glyph::Headphones }, fill: None, off: m.muted });
    }
    for r in cfg.routes.iter().filter(|r| r.enabled.unwrap_or(r.gain > 0.0)) {
        let (Some(c), Some(m)) = (cfg.channels.iter().position(|c| c.id == r.channel), cfg.mixes.iter().position(|m| m.id == r.mix)) else { continue };
        edges.push(Edge { from: chans[c], to: mixes[m], muted: r.muted || cfg.channels[c].muted });
    }
    // two outputs can play on the same device
    for (i, m) in cfg.mixes.iter().enumerate() {
        let (name, sub, glyph) = if m.cable.is_some() || m.pending { (format!("{} (MicLink)", m.name.trim()), "Virtual microphone", Glyph::Mic) }
            else { (m.device.clone().map(|d| app.device_name(&d)).unwrap_or_else(|| "Default output".into()), "Device", Glyph::Speaker) };
        let key = format!("out:{}", if m.cable.is_some() || m.pending { m.id.clone() } else { name.clone() });
        let to = nodes.iter().position(|n| n.key == key).unwrap_or_else(|| { nodes.push(Node { col: 3, key, name, sub: sub.into(), icon: None, glyph, fill: None, off: false }); nodes.len() - 1 });
        edges.push(Edge { from: mixes[i], to, muted: m.muted });
    }
    (nodes, edges)
}

/// Everything the sound of `start` comes from and goes to. Muted connections carry nothing.
fn path(edges: &[Edge], start: usize) -> HashSet<usize> {
    let mut seen = HashSet::from([start]);
    for back in [false, true] {
        let mut todo = vec![start];
        while let Some(n) = todo.pop() {
            for e in edges.iter().filter(|e| !e.muted) {
                let (a, b) = if back { (e.to, e.from) } else { (e.from, e.to) };
                if a == n && seen.insert(b) { todo.push(b); }
            }
        }
    }
    seen
}

fn draw_edge(ui: &egui::Ui, a: Pos2, b: Pos2, stroke: Stroke, dashed: bool) {
    let bend = Vec2::new((b.x - a.x) * 0.5, 0.0);
    let curve = egui::epaint::CubicBezierShape::from_points_stroke([a, a + bend, b - bend, b], false, Color32::TRANSPARENT, stroke);
    if dashed { for s in egui::Shape::dashed_line(&curve.flatten(Some(0.3)), stroke, 7.0, 5.0) { ui.painter().add(s); } } else { ui.painter().add(curve); }
}

fn draw_node(ui: &mut egui::Ui, c: &Pal, r: Rect, n: &Node, lit: f32, selected: f32) -> egui::Response {
    let id = egui::Id::unique(("flow", &n.key));
    let resp = ui.interact(r, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = ease(ui.ctx(), id.with("hov"), resp.hovered(), 0.12);
    let painter = ui.painter().clone();
    painter.rect_filled(r, 12.0, lerp_color(c.tile, c.tile_hover, hv));
    painter.rect_stroke(r, 12.0, Stroke::new(1.0 + 0.5 * selected, lerp_color(c.tile_border, c.accent, selected)), egui::StrokeKind::Inside);
    let k = 0.4 + 0.6 * lit;
    let ir = Rect::from_center_size(r.left_center() + Vec2::new(28.0, 0.0), Vec2::splat(36.0));
    match (n.icon, n.fill) {
        (Some(t), _) => paint_texture(&painter, t, Rect::from_center_size(ir.center(), Vec2::splat(28.0)), k),
        (None, Some(f)) => { painter.rect_filled(ir, 10.0, (if n.off { c.track } else { f }).gamma_multiply(k)); glyph_at(ui, ir.center(), n.glyph, (if n.off { c.muted } else { Color32::from_rgb(0x1B, 0x1B, 0x1B) }).gamma_multiply(k)); }
        (None, None) => { painter.rect_filled(ir, 10.0, c.tile_hover.gamma_multiply(k)); glyph_at(ui, ir.center(), n.glyph, c.text.gamma_multiply(k)); }
    }
    let (x, w) = (ir.right() + 10.0, r.right() - ir.right() - 20.0);
    short_text(ui, Pos2::new(x, r.center().y - 9.0), &n.name, 14.0, c.text.gamma_multiply(k), w);
    short_text(ui, Pos2::new(x, r.center().y + 10.0), &n.sub, 12.0, (if n.off { c.danger } else { c.muted }).gamma_multiply(k), w);
    resp.on_hover_text(&n.name)
}

pub fn draw(app: &mut App, ui: &mut egui::Ui) {
    let c = p(ui);
    let dark = ui.visuals().dark_mode;
    let ctx = ui.ctx().clone();
    ui.set_opacity(appear(&ctx, egui::Id::unique("flow_in"), 0.18));
    page_title(ui, "Audio Flow", Some("Click anything to see where its audio comes from and goes."));
    let (nodes, edges) = graph(app, &ctx, dark);
    let picked = app.flow_pick.as_ref().and_then(|k| nodes.iter().position(|n| n.key == *k));
    let lit: Option<HashSet<usize>> = picked.map(|i| path(&edges, i));
    let kinds = colors(dark);

    let full = ui.available_rect_before_wrap();
    let gap = (full.width() * 0.1).max(56.0);
    let w = (full.width() - 3.0 * gap - 12.0) / 4.0; // 12: the scroll bar
    let left = |col: usize| full.left() + col as f32 * (w + gap);
    for (col, (g, label)) in [(Glyph::Mic, "INPUTS"), (Glyph::Speaker, "CHANNELS"), (Glyph::Mixer, "MIXES"), (Glyph::Monitor, "OUTPUTS")].into_iter().enumerate() {
        let r = Rect::from_center_size(Pos2::new(left(col) + w / 2.0, full.top() + 14.0), Vec2::new(112.0, 28.0));
        ui.painter().rect_filled(r, 8.0, c.tile);
        let t = ui.painter().text(r.center() + Vec2::new(13.0, 0.0), Align2::CENTER_CENTER, label, egui::FontId::proportional(11.5), c.text);
        glyph_at(ui, Pos2::new(t.left() - 17.0, r.center().y), g, c.muted);
    }

    let area = Rect::from_min_max(Pos2::new(full.left(), full.top() + 40.0), Pos2::new(full.right(), full.bottom() - LEGEND_H));
    let mut clicked: Option<Option<String>> = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        egui::ScrollArea::vertical().id_salt("flow").auto_shrink([false, false]).show(ui, |ui| {
            let rows = (0..4).map(|col| nodes.iter().filter(|n| n.col == col).count()).max().unwrap_or(0);
            let (space, back) = ui.allocate_exact_size(Vec2::new(full.width(), (rows as f32 * (NODE_H + GAP)).max(area.height() - 2.0)), Sense::click());
            if back.clicked() { clicked = Some(None); }
            let mut next = [0usize; 4];
            let rects: Vec<Rect> = nodes.iter().map(|n| { let row = next[n.col]; next[n.col] += 1; Rect::from_min_size(Pos2::new(left(n.col), space.top() + row as f32 * (NODE_H + GAP)), Vec2::new(w, NODE_H)) }).collect();
            // the connections in the chosen path are drawn last, over the grey ones
            let on = |e: &Edge| lit.as_ref().is_none_or(|l| l.contains(&e.from) && l.contains(&e.to));
            for top in [false, true] {
                for e in edges.iter().filter(|e| (on(e) && !e.muted) == top) {
                    let (from, to) = (&nodes[e.from], &nodes[e.to]);
                    let t = ease(&ctx, egui::Id::unique(("flowedge", &from.key, &to.key)), top, 0.18);
                    let grey = c.muted.gamma_multiply(if e.muted { 0.7 } else { 0.35 });
                    draw_edge(ui, rects[e.from].right_center(), rects[e.to].left_center(), Stroke::new(1.5 + 0.5 * t, lerp_color(grey, kinds[from.col], t)), e.muted);
                }
            }
            for (i, n) in nodes.iter().enumerate() {
                let id = egui::Id::unique(("flownode", &n.key));
                let l = ease(&ctx, id.with("lit"), lit.as_ref().is_none_or(|l| l.contains(&i)), 0.18);
                let s = ease(&ctx, id.with("sel"), picked == Some(i), 0.18);
                if draw_node(ui, &c, rects[i], n, l, s).clicked() { clicked = Some((picked != Some(i)).then(|| n.key.clone())); }
            }
            if nodes.is_empty() { ui.painter().text(area.center(), Align2::CENTER_CENTER, "Nothing here yet. Add an input in the Mixer.", egui::FontId::proportional(14.0), c.muted); }
        });
    });
    if let Some(k) = clicked { app.flow_pick = k; }

    let y = full.bottom() - LEGEND_H / 2.0 + 4.0;
    let mut x = full.left();
    for (label, col, dashed) in [("Input to channel", kinds[0], false), ("Channel to mix", kinds[1], false), ("Mix to output", kinds[2], false), ("Muted", c.muted, true), ("Not in path", c.muted.gamma_multiply(0.5), false)] {
        draw_edge(ui, Pos2::new(x, y), Pos2::new(x + 24.0, y), Stroke::new(2.0, col), dashed);
        let r = ui.painter().text(Pos2::new(x + 32.0, y), Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), c.muted);
        x = r.right() + 24.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_path_follows_the_sound_both_ways_and_stops_at_mutes() {
        let e = |from, to, muted| Edge { from, to, muted };
        // app 0 and mic 1 -> channels 2 and 3 -> mix 4 -> output 5; channel 3 also to mix 6, muted
        let edges = [e(0, 2, false), e(1, 3, false), e(2, 4, false), e(3, 4, false), e(4, 5, false), e(3, 6, true)];
        assert_eq!(path(&edges, 2), HashSet::from([0, 2, 4, 5]), "not the other channel of the same mix");
        assert_eq!(path(&edges, 5), HashSet::from([0, 1, 2, 3, 4, 5]));
        assert_eq!(path(&edges, 6), HashSet::from([6]));
    }
}
