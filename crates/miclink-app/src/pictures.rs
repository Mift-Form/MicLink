//! Colour emoji and the user's own images as textures. Drawn by Windows (Direct2D, WIC) on a thread of their own, so
//! the window never waits for them.
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use windows::core::{w, Interface, HSTRING};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Picture { /// an emoji, and its size in pixels
    Emoji(String, u32), File(PathBuf) }

type Done = Arc<Mutex<HashMap<Picture, Option<egui::TextureHandle>>>>;
pub struct Pictures { tx: mpsc::Sender<Picture>, asked: HashSet<Picture>, done: Done }

impl Pictures {
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel::<Picture>();
        let done: Done = Default::default();
        let out = done.clone();
        std::thread::spawn(move || {
            let Ok(tools) = Tools::new().inspect_err(|e| miclink_core::logfile::line(format!("cannot draw pictures: {e}"))) else { return };
            for p in rx {
                let drawn = match &p { Picture::Emoji(t, px) => tools.emoji(t, *px), Picture::File(f) => tools.open(f, SIDE).and_then(|b| tools.pixels(&b, SIDE)) };
                let tex = drawn.map_err(|e| miclink_core::logfile::line(format!("cannot draw a picture: {e}"))).ok()
                    .map(|(px, bgra)| ctx.load_texture("picture", to_image(px, bgra), egui::TextureOptions::LINEAR));
                out.lock().unwrap().insert(p, tex);
                ctx.request_repaint();
            }
        });
        Pictures { tx, asked: HashSet::new(), done }
    }

    /// The texture, or `None` for the few milliseconds it takes to draw it.
    pub fn get(&mut self, p: Picture) -> Option<egui::TextureId> {
        if !self.asked.contains(&p) { let _ = self.tx.send(p.clone()); self.asked.insert(p); return None; }
        self.done.lock().unwrap().get(&p)?.as_ref().map(|t| t.id())
    }
}

/// Our copies of images are this big: a tile of the soundboard on a 200% screen.
const SIDE: u32 = 264;

fn to_image(px: u32, mut bgra: Vec<u8>) -> egui::ColorImage {
    for p in bgra.chunks_exact_mut(4) { p.swap(0, 2); }
    egui::ColorImage::from_rgba_premultiplied([px as usize; 2], &bgra)
}

/// Makes a small square copy of an image at `to` (a png).
pub fn import(from: &Path, to: &Path) -> anyhow::Result<()> {
    let bad = |e: windows::core::Error| anyhow::anyhow!("\"{}\" is not an image MicLink can read ({})", from.file_name().unwrap_or_default().to_string_lossy(), e.message());
    let t = Tools::new()?;
    let source = t.open(from, SIDE).map_err(bad)?;
    t.save(&source, to)?;
    Ok(())
}

struct Tools { wic: IWICImagingFactory, d2d: ID2D1Factory, dwrite: IDWriteFactory }

impl Tools {
    fn new() -> windows::core::Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            Ok(Tools { wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?, d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?, dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? })
        }
    }

    fn pixels(&self, b: &IWICBitmapSource, side: u32) -> windows::core::Result<(u32, Vec<u8>)> {
        let mut px = vec![0u8; (side * side * 4) as usize];
        unsafe { b.CopyPixels(std::ptr::null(), side * 4, &mut px)?; }
        Ok((side, px))
    }

    fn emoji(&self, text: &str, px: u32) -> windows::core::Result<(u32, Vec<u8>)> {
        unsafe {
            let bmp = self.wic.CreateBitmap(px, px, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let target = self.d2d.CreateWicBitmapRenderTarget(&bmp, &props)?;
            let size = px as f32;
            let font = self.dwrite.CreateTextFormat(w!("Segoe UI Emoji"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size * 0.74, w!(""))?;
            font.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let ink = target.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.6, g: 0.6, b: 0.6, a: 1.0 }, None)?;
            let text: Vec<u16> = text.encode_utf16().collect();
            target.BeginDraw();
            target.Clear(None);
            target.DrawText(&text, &font, &D2D_RECT_F { left: -size, top: 0.0, right: size * 2.0, bottom: size }, &ink, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
            target.EndDraw(None, None)?;
            self.pixels(&bmp.cast()?, px)
        }
    }

    /// The middle square of an image file, `side` pixels wide.
    fn open(&self, path: &Path, side: u32) -> windows::core::Result<IWICBitmapSource> {
        unsafe {
            let file = self.wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame = file.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            let k = side as f64 / w.min(h).max(1) as f64;
            let (w, h) = (((w as f64 * k).round() as u32).max(side), ((h as f64 * k).round() as u32).max(side));
            let rgba = self.wic.CreateFormatConverter()?;
            rgba.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let small = self.wic.CreateBitmapScaler()?;
            small.Initialize(&rgba, w, h, WICBitmapInterpolationModeFant)?;
            let square = self.wic.CreateBitmapClipper()?;
            square.Initialize(&small, &WICRect { X: ((w - side) / 2) as i32, Y: ((h - side) / 2) as i32, Width: side as i32, Height: side as i32 })?;
            square.cast()
        }
    }

    fn save(&self, image: &IWICBitmapSource, to: &Path) -> windows::core::Result<()> {
        unsafe {
            let file = self.wic.CreateStream()?;
            file.InitializeFromFilename(&HSTRING::from(to), GENERIC_WRITE.0)?;
            let png = self.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            png.Initialize(&file, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            png.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame: IWICBitmapFrameEncode = frame.ok_or_else(windows::core::Error::empty)?;
            frame.Initialize(None)?;
            frame.WriteSource(image, std::ptr::null())?;
            frame.Commit()?;
            png.Commit()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn emoji_come_out_in_colour_and_centred() {
        let (px, img) = Tools::new().unwrap().emoji("📣", 96).unwrap();
        let ink: Vec<(usize, usize)> = (0..px as usize * px as usize).filter(|i| img[i * 4 + 3] > 40).map(|i| (i % px as usize, i / px as usize)).collect();
        assert!(ink.len() > 1500 && img.chunks(4).any(|p| p[3] > 200 && p[2].abs_diff(p[0]) > 60), "{} pixels", ink.len());
        let mid = |v: Vec<usize>| (v.iter().min().unwrap() + v.iter().max().unwrap()) as f32 / 2.0;
        let (x, y) = (mid(ink.iter().map(|p| p.0).collect()), mid(ink.iter().map(|p| p.1).collect()));
        assert!((x - 48.0).abs() < 5.0 && (y - 48.0).abs() < 7.0, "centre {x},{y}");
    }
    #[test]
    fn images_become_small_squares() {
        let dir = std::env::temp_dir().join(format!("miclink-pic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon.ico");
        let to = dir.join("a.png");
        import(&icon, &to).unwrap();
        let t = Tools::new().unwrap();
        let (_, px) = t.pixels(&t.open(&to, SIDE).unwrap(), SIDE).unwrap();
        assert!(px.chunks(4).filter(|p| p[3] > 200).count() > (SIDE * SIDE / 2) as usize);
        assert!(import(Path::new("C:/Windows/win.ini"), &dir.join("b.png")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
