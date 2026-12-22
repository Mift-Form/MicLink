//! The Soundboard page: a grid of sounds by category, the panel to edit one, and the menu to add them.
use crate::keys::{self, Capture};
use crate::pictures::{self, Picture};
use crate::theme::{appear, caption, ease, glide, glyph_at, glyph_button, glyph_scaled, lerp_color, p, page_title, short_text, slider, text_button, unfold, Glyph, Pal};
use crate::{ensure_matrix, tray, App, JobDone, Pending, Popup};
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use miclink_core::config::ChannelCfg;
use miclink_core::soundboard::{board, Clip, Icon, Keys, Library, Playing, Press, Sound};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::Instant;

const TILE: f32 = 132.0;
const CELL: Vec2 = Vec2::new(TILE + 14.0, TILE + 40.0);
const HEAD: f32 = 34.0;
const PANEL_W: f32 = 340.0;
const IMAGES: [&str; 7] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"];
const AUDIO: [&str; 11] = ["mp3", "wav", "ogg", "oga", "flac", "m4a", "aac", "aif", "aiff", "mp4", "mp2"];

/// What a file dialog brought back.
pub enum Picked { Sounds(Vec<PathBuf>), Image(String, PathBuf), Replace(String, PathBuf) }

struct Deleted { sound: Sound, at: usize, clip: Option<Arc<Clip>>, when: Instant }

#[derive(Default)]
pub struct Sounds {
    pub lib: Library,
    dir: PathBuf,
    /// The sound shown in the panel.
    pub edit: Option<String>,
    pub adding: bool,
    capture: Option<Capture>,
    /// A tile on the move, and where the pointer holds it.
    drag: Option<(String, Vec2)>,
    /// A category being renamed: its name, and what is typed.
    renaming: Option<(String, String)>,
    picked: Option<mpsc::Receiver<Picked>>,
    save: bool,
    shortcuts: Vec<(Keys, String)>,
    /// Can still be brought back; its files go when that is over.
    deleted: Option<Deleted>,
}

fn stamp() -> u128 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) }
fn seconds(s: f32) -> String { if s >= 60.0 { format!("{}:{:02}", s as u32 / 60, s as u32 % 60) } else { format!("{s:.0} s") } }

impl Sounds {
    /// Reads the library and starts decoding it. Also says what went wrong.
    pub fn open(config: &Path) -> (Self, Option<String>) {
        let dir = Library::folder(config);
        let (lib, err) = match Library::load(&dir) {
            Ok(l) => (l, None),
            Err(e) => { let bak = dir.join("sounds.json.bak"); let _ = std::fs::copy(dir.join("sounds.json"), &bak); (Library::default(), Some(format!("Could not read your sounds ({e}). A copy of the list was kept as {}.", bak.display()))) }
        };
        board().set(&lib.sounds);
        let files: Vec<(String, PathBuf)> = lib.sounds.iter().map(|s| (s.id.clone(), dir.join(&s.file))).collect();
        std::thread::spawn(move || for (id, file) in files {
            let clip = Clip::decode(&file).inspect_err(|e| miclink_core::logfile::line(format!("soundboard: {e:#}"))).ok();
            board().loaded(&id, clip.map(Arc::new));
        });
        (Sounds { lib, dir, ..Default::default() }, err)
    }

    pub fn is_capturing(&self) -> bool { self.capture.is_some() }

    fn find(&mut self, id: &str) -> Option<&mut Sound> { self.lib.sounds.iter_mut().find(|s| s.id == id) }

    fn changed(&mut self) { board().set(&self.lib.sounds); self.save = true; }

    pub fn save_now(&mut self) {
        self.save = false;
        let mut l = self.lib.clone();
        l.sounds.retain(|s| !s.file.is_empty()); // still being read
        if let Err(e) = l.save(&self.dir) { miclink_core::logfile::line(format!("cannot save the sounds: {e:#}")); }
    }

    /// Our own copy of a file: never anything outside the sounds folder.
    fn remove_file(&self, name: &str) { if let Some(n) = Path::new(name).file_name() { let _ = std::fs::remove_file(self.dir.join(n)); } }

    fn forget_deleted(&mut self) {
        let Some(d) = self.deleted.take() else { return };
        self.remove_file(&d.sound.file);
        if let Icon::Image(f) = &d.sound.icon { self.remove_file(f); }
    }

    fn delete(&mut self, id: &str) {
        let Some(at) = self.lib.sounds.iter().position(|s| s.id == id) else { return };
        self.forget_deleted();
        let clip = board().clip(id);
        let sound = self.lib.sounds.remove(at);
        if self.edit.as_deref() == Some(id) { self.edit = None; }
        self.deleted = Some(Deleted { sound, at, clip, when: Instant::now() });
        self.changed();
    }

    fn undo(&mut self) {
        let Some(d) = self.deleted.take() else { return };
        let id = d.sound.id.clone();
        self.lib.sounds.insert(d.at.min(self.lib.sounds.len()), d.sound);
        self.changed();
        board().loaded(&id, d.clip);
    }

    fn pick(&mut self, ctx: &egui::Context, choose: impl FnOnce() -> Option<Picked> + Send + 'static) {
        if self.picked.is_some() { return; } // one is open already
        let (tx, rx) = mpsc::channel();
        self.picked = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || { if let Some(p) = choose() { let _ = tx.send(p); } drop(tx); ctx.request_repaint(); });
    }

    fn sections(&self) -> Vec<(Option<String>, Vec<String>)> {
        let known = |c: &Option<String>| c.clone().filter(|c| self.lib.categories.contains(c));
        let of = |cat: Option<String>| (cat.clone(), self.lib.sounds.iter().filter(|s| known(&s.category) == cat).map(|s| s.id.clone()).collect::<Vec<_>>());
        let mut v: Vec<_> = self.lib.categories.iter().map(|c| of(Some(c.clone()))).collect();
        let rest = of(None);
        if v.is_empty() || !rest.1.is_empty() { v.push(rest); }
        v
    }

    /// Puts a sound at place `to` of a category.
    fn move_to(&mut self, id: &str, cat: &Option<String>, to: usize) {
        let Some(from) = self.lib.sounds.iter().position(|s| s.id == id) else { return };
        let mut s = self.lib.sounds.remove(from);
        s.category = cat.clone();
        let peers: Vec<usize> = self.lib.sounds.iter().enumerate().filter(|(_, x)| x.category == *cat).map(|(i, _)| i).collect();
        let at = peers.get(to).copied().unwrap_or_else(|| peers.last().map_or(self.lib.sounds.len(), |i| i + 1));
        self.lib.sounds.insert(at, s);
        self.save = true;
    }

    fn free_name(&self, base: &str) -> String { (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base} {n}") }).find(|n| !self.lib.categories.contains(n)).unwrap() }

    fn finish_rename(&mut self) {
        let Some((old, new)) = self.renaming.take() else { return };
        let new = new.trim().to_string();
        if new.is_empty() || new == old || self.lib.categories.contains(&new) { return; }
        for c in self.lib.categories.iter_mut().filter(|c| **c == old) { *c = new.clone(); }
        for s in self.lib.sounds.iter_mut().filter(|s| s.category.as_ref() == Some(&old)) { s.category = Some(new.clone()); }
        self.save = true;
    }
}

/// "16 s" of a sound that was read.
fn length(id: &str) -> Option<f32> { board().clip(id).map(|c| c.seconds()) }

impl App {
    /// New sounds appear at once; they are read and copied in the background.
    fn add_sounds(&mut self, files: Vec<PathBuf>) {
        self.sounds.adding = false;
        for file in files {
            let id = format!("s{}-{}", stamp(), self.sounds.lib.sounds.len());
            let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let original = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let icon = Icon::Emoji(crate::emoji::for_name(&name).into());
            self.sounds.lib.sounds.push(Sound::new(id.clone(), name, String::new(), original, icon));
            self.sounds.changed();
            self.sounds.edit = Some(id.clone());
            self.read_sound(id, file, true);
        }
        self.ensure_sound_channel();
    }

    fn read_sound(&self, id: String, from: PathBuf, new: bool) {
        let (dir, tx, ctx) = (self.sounds.dir.clone(), self.jobs_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let run = || -> anyhow::Result<(String, String)> {
                let clip = Clip::decode(&from)?;
                let ext = from.extension().unwrap_or_default().to_string_lossy().to_lowercase();
                let file = format!("{id}-{}.{ext}", stamp());
                std::fs::create_dir_all(&dir)?;
                std::fs::copy(&from, dir.join(&file))?;
                board().loaded(&id, Some(Arc::new(clip)));
                Ok((file, from.file_name().unwrap_or_default().to_string_lossy().into_owned()))
            };
            let file = run().map_err(|e| format!("{e:#}"));
            let _ = tx.send(JobDone::Sound { id, new, file });
            ctx.request_repaint();
        });
    }

    fn set_image(&self, id: String, from: PathBuf) {
        let (dir, tx, ctx) = (self.sounds.dir.clone(), self.jobs_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let file = format!("{id}-{}.png", stamp());
            let done = std::fs::create_dir_all(&dir).map_err(Into::into).and_then(|_| pictures::import(&from, &dir.join(&file))).map(|_| file).map_err(|e| format!("{e:#}"));
            let _ = tx.send(JobDone::SoundImage { id, file: done });
            ctx.request_repaint();
        });
    }

    pub fn sound_ready(&mut self, id: String, new: bool, file: Result<(String, String), String>) {
        match file {
            Ok((file, original)) => {
                let Some(s) = self.sounds.find(&id) else { return self.sounds.remove_file(&file) }; // deleted meanwhile
                let old = std::mem::replace(&mut s.file, file);
                if !new { s.original = original; s.start = 0.0; s.end = None; }
                if !old.is_empty() { self.sounds.remove_file(&old); }
                self.sounds.changed();
            }
            Err(e) => {
                if new { self.sounds.lib.sounds.retain(|s| s.id != id); if self.sounds.edit.as_ref() == Some(&id) { self.sounds.edit = None; } self.sounds.changed(); }
                self.error = Some(e);
            }
        }
    }

    pub fn sound_image_ready(&mut self, id: String, file: Result<String, String>) {
        match file { Ok(f) => self.set_icon(&id, Icon::Image(f)), Err(e) => self.error = Some(e) }
    }

    fn set_icon(&mut self, id: &str, icon: Icon) {
        let Some(s) = self.sounds.find(id) else { return };
        let old = std::mem::replace(&mut s.icon, icon);
        if let Icon::Image(f) = old { self.sounds.remove_file(&f); }
        self.sounds.changed();
    }

    /// The soundboard has a channel of its own, on in every output from the start.
    fn ensure_sound_channel(&mut self) {
        if self.cfg.channels.iter().any(|c| c.soundboard) { return; }
        let ch = ChannelCfg::soundboard();
        let id = ch.id.clone();
        self.cfg.channels.push(ch);
        ensure_matrix(&mut self.cfg);
        for r in self.cfg.routes.iter_mut().filter(|r| r.channel == id) { r.enabled = Some(true); }
        self.restart = true; self.save = true;
    }

    /// Part of `logic`: runs also while the window is closed.
    pub fn poll_sounds(&mut self, ctx: &egui::Context, hidden: bool) {
        if self.sounds.capture.is_some() && (hidden || self.page != crate::Page::Soundboard || self.sounds.edit.is_none() || !ctx.input(|i| i.focused)) { self.sounds.capture = None; }
        tray::pause_shortcuts(self.sounds.capture.is_some());
        if let Some(rx) = &self.sounds.picked {
            match rx.try_recv() {
                Ok(p) => {
                    self.sounds.picked = None;
                    match p { Picked::Sounds(f) => self.add_sounds(f), Picked::Image(id, f) => self.set_image(id, f), Picked::Replace(id, f) => self.read_sound(id, f, false) }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.sounds.picked = None, // cancelled
                Err(_) => {}
            }
        }
        // its channel was removed, and now a sound is played again
        if !self.cfg.channels.iter().any(|c| c.soundboard) && !board().playing().is_empty() { self.ensure_sound_channel(); }
        let want: Vec<(Keys, String)> = self.sounds.lib.sounds.iter().filter_map(|s| Some((s.keys?, s.id.clone()))).collect();
        if want != self.sounds.shortcuts { self.sounds.shortcuts = want.clone(); tray::set_shortcuts(want); }
        if self.sounds.deleted.as_ref().is_some_and(|d| d.when.elapsed().as_secs() >= 8) { self.sounds.forget_deleted(); }
        if self.sounds.save && (hidden || !ctx.input(|i| i.pointer.any_down())) { self.sounds.save_now(); }
    }

    pub fn close_sounds(&mut self) { self.sounds.finish_rename(); self.sounds.forget_deleted(); self.sounds.save_now(); }
}

/// The picture of a sound: an emoji in the middle, or an image over all of `r`.
fn paint_icon(ui: &egui::Ui, pics: &mut pictures::Pictures, dir: &Path, icon: &Icon, r: Rect, round: f32, emoji: f32, opacity: f32) {
    let (tex, at, round) = match icon {
        Icon::Emoji(e) => (pics.get(Picture::Emoji(e.clone(), (emoji * ui.ctx().pixels_per_point()).ceil() as u32)), Rect::from_center_size(r.center(), Vec2::splat(emoji)), 0.0),
        Icon::Image(f) => (pics.get(Picture::File(dir.join(f))), r, round),
    };
    let Some(tex) = tex else { return };
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    ui.painter().add(egui::epaint::RectShape::filled(at, round, Color32::WHITE.gamma_multiply(opacity)).with_texture(tex, uv));
}

/// Part of a circle, clockwise from the top.
fn ring(ui: &egui::Ui, center: Pos2, r: f32, done: f32, stroke: Stroke) {
    let n = (48.0 * done).ceil().max(1.0) as usize;
    let pts = (0..=n).map(|i| { let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * done * i as f32 / n as f32; center + r * Vec2::angled(a) }).collect();
    ui.painter().add(egui::Shape::line(pts, stroke));
}

enum Act { None, Play, Edit, Delete }

/// One sound, drawn at `r`: click to play, drag to move, edit and delete at the corner while the pointer is over it.
fn sound_tile(ui: &mut egui::Ui, c: &Pal, r: Rect, s: &Sound, selected: bool, playing: Option<f32>, lifted: bool, pics: &mut pictures::Pictures, dir: &Path) -> (egui::Response, Act) {
    let id = egui::Id::unique(("sound", &s.id));
    let resp = ui.interact(r, id, Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let over = ui.rect_contains_pointer(r) && !lifted;
    let hv = ease(ui.ctx(), id.with("hov"), over, 0.12);
    let on = ease(ui.ctx(), id.with("on"), playing.is_some(), 0.14);
    let mut act = if resp.clicked() { Act::Play } else { Act::None };
    let image = matches!(s.icon, Icon::Image(_));
    ui.painter().rect_filled(r, 14.0, lerp_color(c.tile, c.tile_hover, hv));
    paint_icon(ui, pics, dir, &s.icon, r, 14.0, 58.0, if image { 1.0 } else { 1.0 - 0.6 * on });
    if image && on > 0.0 { ui.painter().rect_filled(r, 14.0, Color32::from_black_alpha((150.0 * on) as u8)); }
    let border = if playing.is_some() || selected { c.text } else { c.tile_border };
    ui.painter().rect_stroke(r, 14.0, Stroke::new(if playing.is_some() || selected { 2.0 } else { 1.0 }, border), egui::StrokeKind::Inside);
    if resp.has_focus() { ui.painter().rect_stroke(r.expand(2.0), 16.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Outside); }
    let ink = if image { Color32::WHITE } else { c.text };
    if let Some(done) = playing {
        ui.painter().circle_stroke(r.center(), 24.0, Stroke::new(4.0, ink.gamma_multiply(0.22)));
        ring(ui, r.center(), 24.0, done.clamp(0.0, 1.0), Stroke::new(4.0, ink));
        ui.painter().rect_filled(Rect::from_center_size(r.center(), Vec2::splat(13.0)), 2.0, ink);
    }
    if board().failed(&s.id) { ui.painter().text(r.center_top() + Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, "File missing", FontId::proportional(11.5), c.danger); }
    // the shortcut, on a chip of its own so that it reads on images too
    if let Some(k) = s.keys {
        let refused = tray::is_refused(&s.id);
        let g = ui.painter().layout_no_wrap(keys::name(k), FontId::proportional(11.0), if refused { c.danger } else { c.text });
        let chip = Rect::from_center_size(r.center_bottom() - Vec2::new(0.0, 15.0), g.size() + Vec2::new(12.0, 4.0));
        ui.painter().rect_filled(chip, 6.0, c.bg.gamma_multiply(0.9));
        ui.painter().galley(chip.center() - g.size() / 2.0, g, c.text);
    }
    if hv > 0.02 {
        ui.painter().with_clip_rect(r).rect_filled(Rect::from_center_size(r.left_top() + Vec2::new(18.0, 18.0), Vec2::new(18.0, 24.0)), 7.0, c.bg.gamma_multiply(0.75 * hv));
        glyph_scaled(ui, r.left_top() + Vec2::new(18.0, 18.0), Glyph::Grip, c.text.gamma_multiply(hv), 1.0);
        for (k, (g, tip)) in [(Glyph::Trash, "Delete"), (Glyph::Pencil, "Edit")].into_iter().enumerate() {
            let b = Rect::from_center_size(r.right_top() + Vec2::new(-18.0 - 30.0 * k as f32, 18.0), Vec2::splat(26.0));
            let br = ui.interact(b, id.with(tip), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
            let bh = ease(ui.ctx(), br.id.with("hov"), br.hovered(), 0.12);
            ui.painter().circle_filled(b.center(), 13.0, lerp_color(c.bg, c.track, bh).gamma_multiply(hv));
            glyph_scaled(ui, b.center(), g, (if k == 0 { c.danger } else { c.text }).gamma_multiply(hv), 0.8);
            if br.clicked() { act = if k == 0 { Act::Delete } else { Act::Edit }; }
        }
    }
    let mut job = egui::text::LayoutJob::simple_singleline(s.name.clone(), FontId::proportional(13.0), c.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width(TILE - 8.0);
    let g = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(Pos2::new(r.center().x - g.size().x / 2.0, r.bottom() + 8.0), g, c.text);
    (resp.on_hover_text(&s.name), act)
}

fn grid(app: &mut App, ui: &mut egui::Ui, playing: &[Playing]) {
    let c = p(ui);
    let ctx = ui.ctx().clone();
    if app.sounds.drag.is_some() && !ctx.input(|i| i.pointer.primary_down()) { app.sounds.drag = None; }
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let sections = app.sounds.sections();
    let cols = (((ui.available_width() + 14.0) / CELL.x) as usize).max(1);
    let rows = |n: usize| n.div_ceil(cols).max(1) as f32;
    let height: f32 = sections.iter().map(|(_, ids)| HEAD + rows(ids.len()) * CELL.y + 10.0).sum();
    let (space, back) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height.max(ui.available_height() - 2.0)), Sense::click());
    if back.clicked() { app.sounds.edit = None; }
    let mut y = space.top();
    let (mut act, mut moved) = ((String::new(), Act::None), None);
    let (mut remove_category, mut shuffle) = (None, None);
    let names = !app.sounds.lib.categories.is_empty();
    for (cat, ids) in &sections {
        let head = Rect::from_min_size(Pos2::new(space.left(), y), Vec2::new(space.width(), HEAD));
        // ---- its name, how many, play one at random; a category of the user can be renamed and removed
        let mut h = ui.new_child(egui::UiBuilder::new().max_rect(head).layout(Layout::left_to_right(Align::Center)));
        h.spacing_mut().item_spacing.x = 6.0;
        let editing = matches!((&app.sounds.renaming, cat), (Some((old, _)), Some(c)) if old == c);
        if let (true, Some((_, text))) = (editing, app.sounds.renaming.as_mut()) {
            let id = egui::Id::unique("rename_category");
            let e = h.add(egui::TextEdit::singleline(text).desired_width(180.0).id(id));
            if ctx.memory(|m| m.focused().is_none()) && !e.lost_focus() {
                e.request_focus();
                // all of it selected: typing replaces it
                let mut st = egui::text_edit::TextEditState::load(&ctx, id).unwrap_or_default();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()))));
                st.store(&ctx, id);
            }
            if e.lost_focus() { app.sounds.finish_rename(); }
        } else {
            h.label(RichText::new(match cat { Some(c) => c.as_str(), None if names => "No category", None => "All sounds" }).size(14.0));
            h.label(RichText::new(ids.len().to_string()).size(12.0).color(c.muted));
            if ids.len() > 1 && glyph_button(&mut h, Glyph::Shuffle, Some(c.muted), "Play one at random").clicked() { shuffle = Some(ids.clone()); }
            if let (Some(cat), true) = (cat, h.rect_contains_pointer(head)) {
                if glyph_button(&mut h, Glyph::Pencil, Some(c.muted), "Rename").clicked() { app.sounds.renaming = Some((cat.clone(), cat.clone())); }
                if glyph_button(&mut h, Glyph::Trash, Some(c.muted), "Remove this category (its sounds stay)").clicked() { remove_category = Some(cat.clone()); }
            }
        }
        let top = y + HEAD;
        let end = top + rows(ids.len()) * CELL.y + 10.0;
        if ids.is_empty() {
            let r = Rect::from_min_size(Pos2::new(space.left(), top), Vec2::splat(TILE));
            dashed(ui, r, 14.0, c.track);
            if names { for (dy, t) in [(-8.0, "Drag"), (8.0, "sounds here")] { ui.painter().text(r.center() + Vec2::new(0.0, dy), Align2::CENTER_CENTER, t, FontId::proportional(12.5), c.muted); } }
        }
        // ---- where the tile on the move would land
        if let (Some((id, grab)), Some(at)) = (&app.sounds.drag, pointer) {
            let mid = at - *grab + Vec2::splat(TILE / 2.0);
            let y0 = if *cat == sections[0].0 { f32::MIN } else { y };
            let y1 = if *cat == sections[sections.len() - 1].0 { f32::MAX } else { end };
            if mid.y >= y0 && mid.y < y1 {
                let col = (((mid.x - space.left()) / CELL.x).max(0.0) as usize).min(cols - 1);
                let row = ((mid.y - top) / CELL.y).max(0.0) as usize;
                let here = ids.iter().position(|x| x == id);
                let to = (row * cols + col).min(if here.is_some() { ids.len() - 1 } else { ids.len() });
                if here != Some(to) { moved = Some((id.clone(), cat.clone(), to)); }
            }
        }
        for (i, id) in ids.iter().enumerate() {
            let slot = Pos2::new((i % cols) as f32 * CELL.x, top - space.top() + (i / cols) as f32 * CELL.y);
            let held = app.sounds.drag.as_ref().filter(|d| d.0 == *id).and_then(|d| Some(pointer? - d.1 - space.min.to_vec2()));
            let gid = egui::Id::unique(("soundat", id));
            let want = held.unwrap_or(slot);
            let at = Pos2::new(glide(&ctx, gid.with("x"), want.x, held.is_some()), glide(&ctx, gid.with("y"), want.y, held.is_some()));
            let t = appear(&ctx, gid.with("in"), 0.25);
            let r = Rect::from_min_size(space.min + at.to_vec2(), Vec2::splat(TILE)).scale_from_center(0.85 + 0.15 * t);
            let App { sounds, pictures, .. } = &mut *app;
            let Some(s) = sounds.lib.sounds.iter().find(|s| s.id == *id) else { continue };
            let now = playing.iter().rev().find(|p| p.sound == *id).map(|p| p.done);
            let mut b = egui::UiBuilder::new().max_rect(r);
            if held.is_some() { b = b.layer_id(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("lifted_sound"))); }
            let mut child = ui.new_child(b);
            child.multiply_opacity(t);
            let (resp, a) = sound_tile(&mut child, &c, r, s, sounds.edit.as_ref() == Some(id), now, held.is_some(), pictures, &sounds.dir);
            if resp.drag_started_by(egui::PointerButton::Primary) { if let Some(o) = ctx.input(|i| i.pointer.press_origin()) { sounds.drag = Some((id.clone(), o - r.min)); } }
            if !matches!(a, Act::None) { act = (id.clone(), a); }
        }
        y = end;
    }
    if app.sounds.drag.is_some() { ctx.set_cursor_icon(egui::CursorIcon::Grabbing); }
    if let Some((id, cat, to)) = moved { app.sounds.move_to(&id, &cat, to); }
    if let Some(c) = remove_category {
        app.sounds.lib.categories.retain(|x| *x != c);
        for s in app.sounds.lib.sounds.iter_mut().filter(|s| s.category.as_ref() == Some(&c)) { s.category = None; }
        app.sounds.save = true;
    }
    if let Some(ids) = shuffle { let n = stamp() as usize; board().trigger(&ids[(n / 7) % ids.len()]); }
    match act.1 {
        Act::Play => board().trigger(&act.0),
        Act::Edit => { app.sounds.capture = None; app.sounds.edit = Some(act.0); }
        Act::Delete => app.sounds.delete(&act.0),
        Act::None => {}
    }
}

fn dashed(ui: &egui::Ui, r: Rect, round: f32, col: Color32) {
    let mut pts = vec![];
    for (k, corner) in [r.right_top() + Vec2::new(-round, round), r.right_bottom() - Vec2::splat(round), r.left_bottom() + Vec2::new(round, -round), r.left_top() + Vec2::splat(round)].into_iter().enumerate() {
        for i in 0..=6 { pts.push(corner + round * Vec2::angled(std::f32::consts::FRAC_PI_2 * (k as f32 - 1.0 + i as f32 / 6.0))); }
    }
    pts.push(pts[0]);
    ui.painter().extend(egui::Shape::dashed_line(&pts, Stroke::new(1.5, col), 6.0, 5.0));
}

fn heading(ui: &mut egui::Ui, text: &str) { ui.add_space(8.0); ui.label(RichText::new(text).size(13.5).strong()); }

/// The outline of the sound with the part that is played; its two ends can be dragged. True when one moved.
fn waveform(ui: &mut egui::Ui, s: &mut Sound, clip: Option<&Clip>, at: Option<f32>) -> bool {
    let c = p(ui);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 84.0), Sense::hover());
    ui.painter().rect_filled(r, 8.0, c.raised);
    let Some(clip) = clip else { return false };
    let len = clip.seconds().max(0.01);
    let inner = r.shrink2(Vec2::new(6.0, 6.0));
    let x = |t: f32| inner.left() + inner.width() * (t / len).clamp(0.0, 1.0);
    let (mut start, mut end) = (s.start.min(len), s.end.unwrap_or(len).min(len));
    let mut changed = false;
    let least = (0.05f32).min(len);
    for (k, t) in [start, end].into_iter().enumerate() {
        let hit = Rect::from_center_size(Pos2::new(x(t), r.center().y), Vec2::new(16.0, r.height()));
        let h = ui.interact(hit, egui::Id::unique(("trim", &s.id, k)), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if let (true, Some(at)) = (h.dragged(), h.interact_pointer_pos()) {
            let t = ((at.x - inner.left()) / inner.width() * len).clamp(0.0, len);
            if k == 0 { start = t.min(end - least).max(0.0); } else { end = t.max(start + least).min(len); }
            changed = true;
        }
    }
    let bars = (inner.width() / 3.0) as usize;
    for i in 0..bars {
        let (a, b) = (i * clip.peaks.len() / bars, ((i + 1) * clip.peaks.len() / bars).max(i * clip.peaks.len() / bars + 1));
        let v = clip.peaks[a..b.min(clip.peaks.len())].iter().fold(0.0f32, |m, p| m.max(*p));
        let bx = inner.left() + (i as f32 + 0.5) * inner.width() / bars as f32;
        let t = (i as f32 + 0.5) / bars as f32 * len;
        let h = (v * inner.height() / 2.0).max(0.7);
        ui.painter().vline(bx, (r.center().y - h)..=(r.center().y + h), Stroke::new(1.5, if t >= start && t <= end { c.thumb } else { c.track }));
    }
    for t in [start, end] {
        ui.painter().vline(x(t), r.y_range(), Stroke::new(1.5, c.text));
        ui.painter().rect_filled(Rect::from_center_size(Pos2::new(x(t), r.center().y), Vec2::new(6.0, 24.0)), 3.0, c.text);
    }
    if let Some(at) = at { ui.painter().vline(x(at), r.y_range(), Stroke::new(1.5, c.accent)); }
    if changed { s.start = start; s.end = (end < len - 0.001).then_some(end); }
    changed
}

fn radio(ui: &mut egui::Ui, r: Rect, on: bool, title: &str, hint: &str) -> bool {
    let c = p(ui);
    let resp = ui.interact(r, egui::Id::unique(("press", title)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = ease(ui.ctx(), resp.id.with("on"), on, 0.14);
    let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered(), 0.12);
    let dot = r.left_top() + Vec2::new(9.0, 11.0);
    ui.painter().circle_stroke(dot, 8.0, Stroke::new(1.5, lerp_color(lerp_color(c.muted, c.text, hv), c.accent, t)));
    ui.painter().circle_filled(dot, 4.5 * t, c.accent);
    if resp.has_focus() { ui.painter().rect_stroke(r, 6.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Outside); }
    ui.painter().text(dot + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, title, FontId::proportional(13.5), c.text);
    let g = ui.painter().layout(hint.to_string(), FontId::proportional(11.5), c.muted, r.width() - 26.0);
    ui.painter().galley(Pos2::new(dot.x + 16.0, r.top() + 21.0), g, c.muted);
    resp.clicked()
}

/// Everything about one sound.
fn panel(app: &mut App, ui: &mut egui::Ui, id: &str, playing: &[Playing], pend: &mut Pending) {
    let c = p(ui);
    let ctx = ui.ctx().clone();
    let clip = board().clip(id);
    let now = playing.iter().rev().find(|p| p.sound == id).map(|p| p.at);
    let App { sounds, pictures, .. } = &mut *app;
    let dir = sounds.dir.clone();
    let categories = sounds.lib.categories.clone();
    let Some(i) = sounds.lib.sounds.iter().position(|s| s.id == id) else { sounds.edit = None; return };
    let mut s = sounds.lib.sounds[i].clone();
    let (mut new_category, mut taken_from, mut close, mut delete) = (false, None, false, false);

    let full = ui.max_rect();
    ui.painter().rect_filled(full, 14.0, c.tile);
    ui.painter().rect_stroke(full, 14.0, Stroke::new(1.0, c.tile_border), egui::StrokeKind::Inside);
    let foot = Rect::from_min_max(Pos2::new(full.left() + 16.0, full.bottom() - 50.0), full.max - Vec2::new(16.0, 8.0));
    let body = Rect::from_min_max(full.min + Vec2::new(16.0, 12.0), Pos2::new(full.right() - 6.0, foot.top() - 8.0));
    ui.painter().hline(foot.x_range(), foot.top() - 4.0, Stroke::new(1.0, c.track.gamma_multiply(0.6)));
    ui.scope_builder(egui::UiBuilder::new().max_rect(foot), |ui| { if text_button(ui, Some(Glyph::Trash), "Delete sound", foot.width(), false, Some(c.danger)).clicked() { delete = true; } });
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| egui::ScrollArea::vertical().id_salt(("panel", id)).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(foot.width());
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
        let w = ui.available_width();
        for (k, f) in [(0, c.raised), (1, lerp_color(c.raised, c.track, 0.7)), (2, c.raised)] { let v = &mut ui.visuals_mut().widgets; [&mut v.inactive, &mut v.hovered, &mut v.open][k].weak_bg_fill = f; }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").size(13.5).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if glyph_button(ui, Glyph::Close, None, "Close").clicked() { close = true; } });
        });
        ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(w).margin(egui::Margin::symmetric(10, 7)));

        heading(ui, "Category");
        egui::ComboBox::from_id_salt("sound_category").width(w).selected_text(s.category.clone().unwrap_or_else(|| "No category".into())).show_ui(ui, |ui| { unfold(ui);
            ui.selectable_value(&mut s.category, None, "No category");
            for k in &categories { ui.selectable_value(&mut s.category, Some(k.clone()), k); }
            if ui.selectable_label(false, "New category").clicked() { new_category = true; }
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Trim").size(13.5).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if glyph_button(ui, if now.is_some() { Glyph::Stop } else { Glyph::Play }, None, if now.is_some() { "Stop" } else { "Play" }).clicked() { board().trigger(id); } });
        });
        waveform(ui, &mut s, clip.as_deref(), now);
        let len = clip.as_ref().map_or(0.0, |k| k.seconds());
        let (start, end) = (s.start.min(len), s.end.unwrap_or(len).min(len));
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 16.0), Sense::hover());
        for (at, align, text) in [(r.left_center(), Align2::LEFT_CENTER, format!("Start {start:.2} s")), (r.center(), Align2::CENTER_CENTER, format!("Length {:.2} s", end - start)), (r.right_center(), Align2::RIGHT_CENTER, format!("End {end:.2} s"))] {
            ui.painter().text(at, align, text, FontId::proportional(12.0), c.muted);
        }
        // up to five seconds, or half of a short sound
        let most = ((end - start) / 2.0).clamp(0.05, 5.0);
        ui.horizontal(|ui| for (label, v) in [("Fade in", &mut s.fade_in), ("Fade out", &mut s.fade_out)] {
            ui.allocate_ui_with_layout(Vec2::new((w - 14.0) / 2.0, 44.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                caption(ui, if *v > 0.005 { format!("{label} {v:.1} s") } else { label.to_string() });
                let mut t = (*v / most).min(1.0);
                if slider(ui, (w - 14.0) / 2.0, &mut t, c.thumb) { *v = t * most; }
            });
            ui.add_space(6.0);
        });

        heading(ui, "Volume");
        ui.horizontal(|ui| {
            slider(ui, w - 58.0, &mut s.volume, c.thumb);
            let (r, _) = ui.allocate_exact_size(Vec2::new(50.0, 26.0), Sense::hover());
            ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, format!("{:.0}%", s.volume * 100.0), FontId::proportional(13.0), c.text);
        });

        heading(ui, "Playback");
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 106.0), Sense::hover());
        for (k, (press, title, hint)) in [(Press::Stop, "Stop", "Press again to stop early"), (Press::Restart, "Restart", "Press again to start over"), (Press::Overlap, "Overlap", "Each press plays over the last one"), (Press::Loop, "Loop", "Repeats until you press again")].into_iter().enumerate() {
            let cell = Vec2::new(w / 2.0, 53.0);
            if radio(ui, Rect::from_min_size(r.min + Vec2::new((k % 2) as f32 * cell.x, (k / 2) as f32 * cell.y), cell - Vec2::new(6.0, 5.0)), s.press == press, title, hint) { s.press = press; }
        }

        heading(ui, "Keyboard shortcut");
        ui.horizontal(|ui| {
            let label = match (&sounds.capture, s.keys) { (Some(k), _) => k.text(), (None, Some(k)) => keys::name(k), (None, None) => "Set shortcut".into() };
            let clear = s.keys.is_some() || sounds.capture.is_some();
            let b = text_button(ui, None, &label, w - if clear { 36.0 } else { 0.0 }, false, sounds.capture.is_some().then_some(c.accent));
            if b.clicked() { sounds.capture = if sounds.capture.is_some() { None } else { Some(Capture::default()) }; }
            if clear && glyph_button(ui, Glyph::Close, Some(c.muted), "Remove the shortcut").clicked() { if sounds.capture.take().is_none() { s.keys = None; } }
        });
        let mut hint = None;
        if let Some(cap) = &mut sounds.capture {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
            match cap.read() {
                keys::Read::Combo(k) => { s.keys = Some(k); taken_from = Some(k); sounds.capture = None; }
                keys::Read::Cancel => sounds.capture = None,
                keys::Read::TooCommon => cap.hint = Some("That key is needed for typing: add Ctrl or Alt."),
                keys::Read::Nothing => {}
            }
            hint = sounds.capture.as_ref().and_then(|k| k.hint);
        }
        let refused = s.keys.is_some() && sounds.capture.is_none() && tray::is_refused(id);
        let (text, col) = if refused { ("Another program already uses these keys.", c.danger) } else if let Some(h) = hint { (h, c.danger) } else if sounds.capture.is_some() { ("Esc to cancel.", c.muted) } else { ("Also works in other apps.", c.muted) };
        ui.label(RichText::new(text).size(12.0).color(col));

        heading(ui, "Image");
        ui.horizontal(|ui| {
            let upload = 126.0;
            let b = text_button(ui, None, "", w - upload - 8.0, false, None);
            let pic = Rect::from_center_size(b.rect.left_center() + Vec2::new(20.0, 0.0), Vec2::splat(24.0));
            paint_icon(ui, pictures, &dir, &s.icon, pic, 5.0, 22.0, 1.0);
            short_text(ui, b.rect.left_center() + Vec2::new(42.0, 0.0), "Choose an emoji", 13.5, c.text, b.rect.width() - 66.0);
            glyph_at(ui, b.rect.right_center() - Vec2::new(16.0, 0.0), Glyph::Chevron, c.muted);
            if b.clicked() { pend.popup = Some(Popup::Emoji(b.rect.left_top())); }
            if text_button(ui, None, "Upload image", upload, false, None).clicked() {
                let id = id.to_string();
                sounds.pick(&ctx, move || rfd::FileDialog::new().set_title("Image for this sound").add_filter("Images", &IMAGES).pick_file().map(|f| Picked::Image(id, f)));
            }
        });

        heading(ui, "File");
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w - 36.0, 32.0), Sense::hover());
            glyph_at(ui, r.left_center() + Vec2::new(10.0, 0.0), Glyph::Note, c.muted);
            short_text(ui, r.left_center() + Vec2::new(28.0, 0.0), &s.original, 13.0, if board().failed(id) { c.danger } else { c.text }, r.width() - 78.0);
            if len > 0.0 { ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, seconds(len), FontId::proportional(12.0), c.muted); }
            if glyph_button(ui, Glyph::Folder, None, "Use another file").clicked() {
                let id = id.to_string();
                sounds.pick(&ctx, move || rfd::FileDialog::new().set_title("Sound").add_filter("Audio", &AUDIO).pick_file().map(|f| Picked::Replace(id, f)));
            }
        });
        ui.add_space(8.0);
    }));

    if new_category { let n = sounds.free_name("New category"); sounds.lib.categories.push(n.clone()); s.category = Some(n.clone()); sounds.renaming = Some((n.clone(), n)); }
    if let Some(k) = taken_from { for o in sounds.lib.sounds.iter_mut().filter(|o| o.id != id && o.keys == Some(k)) { o.keys = None; } }
    if s != sounds.lib.sounds[i] { sounds.lib.sounds[i] = s; sounds.changed(); }
    if delete { sounds.delete(id); }
    if close { sounds.edit = None; }
    if sounds.edit.is_none() { sounds.capture = None; }
}

/// The emoji to choose from; used inside a popup.
pub fn emoji_menu(app: &mut App, ui: &mut egui::Ui) -> bool {
    let c = p(ui);
    let mut chosen = None;
    let list = crate::emoji::search(&app.create_query);
    egui::ScrollArea::vertical().max_height(280.0).min_scrolled_height(280.0).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let side = 38.0;
        let cols = (ui.available_width() / side).floor().max(1.0) as usize;
        if list.is_empty() { caption(ui, "Nothing matches"); }
        for row in list.chunks(cols) {
            ui.horizontal(|ui| for e in row {
                let (r, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                let hv = ease(ui.ctx(), resp.id.with("hov"), resp.hovered(), 0.12);
                ui.painter().rect_filled(r, 9.0, c.track.gamma_multiply(hv));
                if ui.is_rect_visible(r) { paint_icon(ui, &mut app.pictures, Path::new(""), &Icon::Emoji(e.clone()), r, 0.0, 28.0, 1.0); }
                if resp.clicked() { chosen = Some(e.clone()); }
            });
        }
    });
    let (Some(e), Some(id)) = (&chosen, app.sounds.edit.clone()) else { return app.sounds.edit.is_none() };
    app.set_icon(&id, Icon::Emoji(e.clone()));
    true
}

/// "Add sounds": drop files on it, or look for them.
pub fn draw_add(app: &mut App, ctx: &egui::Context) {
    if app.page != crate::Page::Soundboard { app.sounds.adding = false; return; }
    let (hovering, dropped) = ctx.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect::<Vec<_>>()));
    // an image dropped while a sound is open is meant for that sound
    let (images, dropped): (Vec<_>, Vec<_>) = dropped.into_iter().partition(|f| f.extension().is_some_and(|x| IMAGES.contains(&x.to_string_lossy().to_lowercase().as_str())));
    match (images.into_iter().next(), app.sounds.edit.clone()) { (Some(f), Some(id)) => app.set_image(id, f), (Some(_), None) => app.error = Some("Open a sound first, then drop its image.".into()), _ => {} }
    if !dropped.is_empty() { return app.add_sounds(dropped); }
    if !app.sounds.adding && !hovering { return; }
    let c = crate::theme::pal(ctx.theme() == egui::Theme::Dark);
    let t = appear(ctx, egui::Id::unique("add_sounds_in"), 0.2);
    let screen = ctx.content_rect();
    let scrim = egui::Area::new(egui::Id::unique("scrim")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(((if ctx.theme() == egui::Theme::Dark { 150.0 } else { 90.0 }) * t) as u8));
        resp
    }).inner;
    let mut close = scrim.clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let window = egui::Window::new("add_sounds").title_bar(false).resizable(false).collapsible(false).anchor(Align2::CENTER_CENTER, [0.0, (1.0 - t) * 14.0]).fixed_size([520.0, 0.0]).frame(crate::dialogs::dialog_frame(&c, t)).show(ctx, |ui| {
        ui.set_opacity(t);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Add sounds").strong().size(18.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if glyph_button(ui, Glyph::Close, None, "Close").clicked() { close = true; } });
        });
        ui.add_space(8.0);
        let (r, zone) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 230.0), Sense::click());
        let zone = zone.on_hover_cursor(egui::CursorIcon::PointingHand);
        let hv = ease(ctx, egui::Id::unique("drop_zone"), hovering || zone.hovered(), 0.14);
        ui.painter().rect_filled(r, 14.0, lerp_color(c.card, c.tile_hover, hv));
        dashed(ui, r.shrink(1.0), 14.0, lerp_color(c.track_fill, c.accent, hv));
        glyph_scaled(ui, r.center() - Vec2::new(0.0, 62.0), Glyph::Upload, lerp_color(c.muted, c.accent, hv), 2.0);
        ui.painter().text(r.center() - Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, "Drop your audio files here", FontId::proportional(16.0), c.text);
        ui.painter().text(r.center() + Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, "MP3, WAV, OGG, FLAC, M4A or AIFF", FontId::proportional(12.5), c.muted);
        let at = Rect::from_center_size(r.center() + Vec2::new(0.0, 58.0), Vec2::new(150.0, 34.0));
        let b = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(Layout::left_to_right(Align::Center)));
        let browse = { let mut b = b; text_button(&mut b, Some(Glyph::Folder), "Browse files", 150.0, true, None).clicked() };
        if browse || zone.clicked() { app.sounds.pick(ctx, || rfd::FileDialog::new().set_title("Add sounds").add_filter("Audio", &AUDIO).pick_files().map(Picked::Sounds)); }
    });
    if let Some(w) = window { ctx.move_to_top(w.response.layer_id); }
    if close { app.sounds.adding = false; }
}

pub fn draw(app: &mut App, ui: &mut egui::Ui, pend: &mut Pending) {
    let c = p(ui);
    let ctx = ui.ctx().clone();
    ui.set_opacity(appear(&ctx, egui::Id::unique("sounds_in"), 0.18));
    let playing = board().playing();
    let full = ui.available_rect_before_wrap();
    let open = app.sounds.edit.clone();
    // the panel slides in from the right and makes room for itself
    let k = ease(&ctx, egui::Id::unique("sound_panel"), open.is_some(), 0.2);
    let left = full.with_max_x(full.right() - (PANEL_W + 20.0) * k);
    let foot = Rect::from_min_max(Pos2::new(left.left(), left.bottom() - 40.0), left.max);

    ui.scope_builder(egui::UiBuilder::new().max_rect(left.with_max_y(foot.top() - 8.0)), |ui| {
        let row = Rect::from_min_size(left.min, Vec2::new(left.width(), 40.0));
        page_title(ui, "Soundboard", None);
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Center)));
        let wide = left.width() > 600.0;
        if text_button(&mut b, Some(Glyph::Plus), "Add sounds", 0.0, true, None).clicked() { app.sounds.adding = true; }
        let mut small = |g, label: &str| if wide { text_button(&mut b, Some(g), label, 0.0, false, None).clicked() } else { glyph_button(&mut b, g, None, label).clicked() };
        if small(Glyph::Folder, "New category") { let n = app.sounds.free_name("New category"); app.sounds.lib.categories.push(n.clone()); app.sounds.renaming = Some((n.clone(), n)); app.sounds.save = true; }
        if small(Glyph::Stop, "Stop all") { board().stop_all(); }

        if app.sounds.lib.sounds.is_empty() && app.sounds.lib.categories.is_empty() {
            let at = ui.available_rect_before_wrap().center();
            glyph_scaled(ui, at - Vec2::new(0.0, 60.0), Glyph::Wave, c.muted, 2.6);
            ui.painter().text(at - Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, "No sounds yet", FontId::proportional(17.0), c.text);
            ui.painter().text(at + Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, "Add a few, or drop audio files anywhere on this page.", FontId::proportional(13.0), c.muted);
            return;
        }
        egui::ScrollArea::vertical().id_salt("sounds").auto_shrink([false, false]).show(ui, |ui| grid(app, ui, &playing));
    });

    // ---- how many, and the volume of the soundboard's channel
    ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, c.track.gamma_multiply(0.6)));
    ui.scope_builder(egui::UiBuilder::new().max_rect(foot.with_min_y(foot.top() + 6.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
        let n = app.sounds.lib.sounds.len();
        match app.sounds.deleted.as_ref().map(|d| d.sound.name.clone()) {
            Some(name) => { let short: String = if name.chars().count() > 28 { name.chars().take(27).chain(['…']).collect() } else { name }; caption(ui, format!("Deleted \"{short}\"")); if ui.link(RichText::new("Undo").size(13.0)).clicked() { app.sounds.undo(); } }
            None => caption(ui, format!("{n} sound{}", if n == 1 { "" } else { "s" })),
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let App { cfg, engine, levels, .. } = &mut *app;
            let Some(ch) = cfg.channels.iter_mut().find(|c| c.soundboard) else { return };
            let (r, _) = ui.allocate_exact_size(Vec2::new(40.0, 20.0), Sense::hover());
            ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, format!("{:.0}%", ch.volume * 100.0), FontId::proportional(12.5), c.text);
            let level = levels.get(&format!("channel:{}", ch.id)).copied().unwrap_or_default();
            if crate::theme::fader(ui, &mut ch.volume, 130.0, &level) { pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_channel_volume(&ch.id, ch.volume); } }
            let (g, tint) = if ch.muted { (Glyph::SpeakerOff, Some(c.danger)) } else { (Glyph::Speaker, None) };
            if glyph_button(ui, g, tint, if ch.muted { "Unmute" } else { "Mute" }).clicked() { ch.muted = !ch.muted; pend.live = true; if let Some(h) = engine.as_ref() { let _ = h.set_channel_mute(&ch.id, ch.muted); } }
        });
    });

    if let Some(id) = open.filter(|_| k > 0.01) {
        let at = Rect::from_min_size(Pos2::new(left.right() + 20.0, full.top()), Vec2::new(PANEL_W, full.height()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at));
        child.set_clip_rect(at.intersect(ui.clip_rect()));
        child.multiply_opacity(k);
        panel(app, &mut child, &id, &playing, pend);
    }
}

/// Channel editor: what the soundboard's channel shows in place of a device.
pub fn channel_tab(ui: &mut egui::Ui, sounds: &Sounds) -> bool {
    let n = sounds.lib.sounds.len();
    caption(ui, "Everything you play on the Soundboard goes through this channel.");
    ui.add_space(4.0);
    let total: f32 = sounds.lib.sounds.iter().filter_map(|s| length(&s.id)).sum();
    caption(ui, match n { 0 => "No sounds yet".to_string(), 1 => format!("1 sound, {}", seconds(total)), _ => format!("{n} sounds, {}", seconds(total)) });
    ui.add_space(8.0);
    text_button(ui, Some(Glyph::Wave), "Open the Soundboard", ui.available_width(), false, None).clicked()
}

pub fn count_text(n: usize) -> String { match n { 0 => "No sounds".into(), 1 => "1 sound".into(), n => format!("{n} sounds") } }
