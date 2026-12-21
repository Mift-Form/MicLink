//! Renders the MicLink logo (a microphone whose stand forks into two linked outputs) to the files the app,
//! the .exe resource and the installer use. Run: `cargo run -p miclink-app --example make_icon`
//!
//! Geometry is defined on a 256 x 256 grid and scaled for every size; keep it in sync with `assets/logo.svg`
//! and with `theme::paint_logo` (the in-app vector version).
use tiny_skia::*;

const BRAND: (u8, u8, u8) = (0x3B, 0x6E, 0xF5);

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish().unwrap()
}

fn render(size: u32) -> Pixmap {
    let mut pm = Pixmap::new(size, size).unwrap();
    let s = size as f32 / 256.0;
    let tf = Transform::from_scale(s, s);
    let mut bg = Paint::default();
    bg.set_color_rgba8(BRAND.0, BRAND.1, BRAND.2, 255);
    bg.anti_alias = true;
    let mut fg = Paint::default();
    fg.set_color_rgba8(255, 255, 255, 255);
    fg.anti_alias = true;

    // tile
    pm.fill_path(&rrect(0.0, 0.0, 256.0, 256.0, 58.0), &bg, FillRule::Winding, tf, None);
    // capsule
    pm.fill_path(&rrect(100.0, 38.0, 56.0, 98.0, 28.0), &fg, FillRule::Winding, tf, None);
    // stand: U around the capsule, stem, then a fork to two outputs (the "link")
    let mut pb = PathBuilder::new();
    let (cx, cy, r) = (128.0f32, 104.0f32, 52.0f32);
    for i in 0..=24 {
        let a = std::f32::consts::PI * (0.10 + 0.80 * i as f32 / 24.0);
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
    }
    pb.move_to(128.0, 156.0);
    pb.line_to(128.0, 178.0);
    pb.line_to(88.0, 206.0);
    pb.move_to(128.0, 178.0);
    pb.line_to(168.0, 206.0);
    let stroke = Stroke { width: 16.0, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    pm.stroke_path(&pb.finish().unwrap(), &fg, &stroke, tf, None);
    // output nodes
    for x in [84.0f32, 172.0] {
        let dot = PathBuilder::from_circle(x, 210.0, 15.0).unwrap();
        pm.fill_path(&dot, &fg, FillRule::Winding, tf, None);
    }
    pm
}

fn straight_rgba(pm: &Pixmap) -> Vec<u8> {
    pm.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect()
}

fn main() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    std::fs::create_dir_all(&out).unwrap();
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16u32, 20, 24, 32, 40, 48, 64, 128, 256] {
        let pm = render(size);
        let img = ico::IconImage::from_rgba_data(size, size, straight_rgba(&pm));
        dir.add_entry(ico::IconDirEntry::encode(&img).unwrap());
        if [64, 256].contains(&size) { pm.save_png(out.join(format!("icon_{size}.png"))).unwrap(); }
        if size == 64 || size == 256 { std::fs::write(out.join(format!("icon_{size}.rgba")), straight_rgba(&pm)).unwrap(); }
    }
    dir.write(std::fs::File::create(out.join("icon.ico")).unwrap()).unwrap();
    // a big preview sheet (one row of sizes on light and dark) to check legibility
    let sizes = [16u32, 24, 32, 48, 64, 128];
    let mut sheet = Pixmap::new(420, 200).unwrap();
    sheet.fill(Color::from_rgba8(243, 243, 243, 255));
    let mut dark = Paint::default();
    dark.set_color_rgba8(0x23, 0x23, 0x23, 255);
    sheet.fill_rect(Rect::from_xywh(0.0, 100.0, 420.0, 100.0).unwrap(), &dark, Transform::identity(), None);
    let mut x = 10i32;
    for s in sizes {
        let pm = render(s);
        for y in [50 - s as i32 / 2, 150 - s as i32 / 2] { sheet.draw_pixmap(x, y, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None); }
        x += s as i32 + 12;
    }
    sheet.save_png(out.join("icon_sheet.png")).unwrap();
    println!("wrote icon.ico, icon_64.png, icon_256.png, icon_64.rgba, icon_sheet.png to {}", out.display());
}
