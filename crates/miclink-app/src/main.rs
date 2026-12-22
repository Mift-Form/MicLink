#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! MicLink standalone: mixer matrix (inputs as rows x outputs as columns) wired to the real engine.
//! Categories (virtual channels) own a virtual cable that is created when you add them and removed with them.
mod dialogs;
mod emoji;
mod flow;
mod keys;
mod pictures;
mod sounds;
mod system;
mod theme;
mod tray;
mod views;

use base64::Engine as _;
use eframe::egui;
use miclink_core::cables::{self, Cable};
use miclink_core::config::{AppRef, CableRef, ChannelCfg, Config, FxCfg, MixCfg, RouteCfg, SourceKind};
use miclink_core::dsp::{build_effect, Effect};
use miclink_core::engine::StripKind;
use miclink_core::policy::AppInfo;
use miclink_core::router::Router;
use miclink_core::plugin::{self, Format, Scan};
use miclink_core::plugin_window::{self, PluginWindow};
use miclink_core::{autostart, devices, Engine, EngineHandle};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};

/// What a meter shows, in dB: it jumps up with the sound and sinks back; `hold` marks the last loud moment.
#[derive(Clone, Copy)]
pub struct Level { pub sides: [f32; 2], pub hold: f32, held: std::time::Instant }
impl Default for Level { fn default() -> Self { Level { sides: [-90.0; 2], hold: -90.0, held: std::time::Instant::now() } } }
impl Level {
    fn follow(&mut self, now: [f32; 2], fall: f32) {
        for (s, n) in self.sides.iter_mut().zip(now) { *s = n.max(*s - fall).max(-90.0); }
        let top = self.sides[0].max(self.sides[1]);
        if top >= self.hold { self.hold = top; self.held = std::time::Instant::now(); }
        else if self.held.elapsed().as_millis() > 900 { self.hold = (self.hold - fall).max(top); }
    }
    /// How much a tile lights up: nothing at -54 dB and below, all of it at 0 dB.
    pub fn glow(&self) -> f32 { crate::theme::meter_pos(self.sides[0].max(self.sides[1])).powf(1.4) }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Page { Mixer, Flow, Soundboard }

/// A small floating menu anchored at a point (create channel, create output, add app).
#[derive(Clone, Copy, PartialEq)]
pub enum Popup { Channel(egui::Pos2), Output(egui::Pos2), AddApp(egui::Pos2), AddEffect(egui::Pos2), Emoji(egui::Pos2) }

#[derive(Clone, Copy, PartialEq)]
pub enum Target { Channel(usize), Mix(usize), /// One crosspoint of the table: (input row, output column).
    Cell(usize, usize) }

/// What a background rebuild brings back.
struct Rebuilt { engine: Result<EngineHandle, String>, unavailable: HashSet<String>, /// our cables, with the devices found for them
    cables: Vec<CableRef> }
/// One effect slot: strip kind, strip id, position in the chain.
pub type FxKey = (StripKind, String, usize);

/// Work that must not block the UI (creating a cable takes ~3 s).
pub enum Job {
    /// The channel/output with this id is already on screen (pending); create the cable that backs it.
    AddChannelCable { id: String, label: String },
    AddOutputCable { id: String, label: String },
    RemoveCable(String),
}
pub enum JobDone {
    Channel { id: String, cname: String, cable: Result<CableRef, String> },
    Output { id: String, cname: String, cable: Result<CableRef, String> },
    Removed(Result<(), String>),
    /// The cables that existed at start-up.
    Cables(Vec<Cable>),
    /// A plugin finished its safety check and loaded (or not).
    Plugin { token: u64, path: String, fx: Result<Box<dyn Effect>, String> },
    /// The audio of a sound was read and copied: (our file, what it was called).
    Sound { id: String, new: bool, file: Result<(String, String), String> },
    SoundImage { id: String, file: Result<String, String> },
}

/// Things the UI asks for during a frame; applied after drawing.
#[derive(Default)]
pub struct Pending {
    /// a strip dragged to another place: (is an output, from, to)
    pub moved: Option<(bool, usize, usize)>,
    pub structural: bool,
    pub live: bool,
    pub router_dirty: bool,
    pub plugin_window: Option<(Target, usize)>,
    pub plugin_param: Option<(FxKey, u32, f32)>,
    /// an effect was removed from this strip
    pub fx_removed: Option<(StripKind, String)>,
    pub pick_folder: bool,
    /// Set before drawing: plugins may be on their way.
    pub loading_or_rebuilding: bool,
    pub fx: Option<Target>,
    pub edit: Option<Target>,
    pub toggle_settings: bool,
    pub jobs: Vec<Job>,
    /// (label, apps, open the editor) -> appears immediately, cable follows
    pub add_channel: Option<(String, Vec<AppRef>, bool)>,
    pub add_output: Option<String>,
    pub new_device_channel: Option<String>,
    pub new_loopback_channel: Option<String>,
    pub new_output_device: Option<String>,
    pub remove: Option<Target>,
    pub popup: Option<Popup>,
    pub add_effect: Option<FxCfg>,
}

/// A channel (row) or output (column) being dragged to reorder it.
pub struct Drag { pub column: bool, pub id: String, /// pointer position inside its tile, along the axis it moves on
    pub grab: f32 }

pub struct App {
    pub page: Page,
    /// Audio Flow: the node whose paths are shown.
    pub flow_pick: Option<String>,
    pub sounds: sounds::Sounds,
    pub pictures: pictures::Pictures,
    pub drag: Option<Drag>,
    ctx: egui::Context,
    pub cfg: Config,
    pub path: PathBuf,
    /// Stays in place (and playing) while its replacement is being prepared.
    pub engine: Option<Arc<EngineHandle>>,
    pub error: Option<String>,
    /// `error` came from the audio engine, so a later successful start clears it.
    engine_error: bool,
    pub restart: bool,
    pub save: bool,
    pub levels: HashMap<String, Level>,
    pub xruns: u64,
    meters_at: std::time::Instant,
    pub in_names: Vec<String>,
    pub out_names: Vec<String>,
    /// Every connected device: id -> name.
    devs: HashMap<String, String>,
    devs_rx: Option<mpsc::Receiver<Vec<devices::DeviceInfo>>>,
    /// Names to give our cables in Windows: (device id, name), and what was last asked for.
    names_tx: mpsc::Sender<Vec<(String, String)>>,
    named: Vec<(String, String)>,
    devs_at: std::time::Instant,
    pub plugins: Scan,
    scan_rx: Option<mpsc::Receiver<Scan>>,
    pub folder_rx: Option<mpsc::Receiver<PathBuf>>,
    /// Open plugin windows (each lives in its own process).
    pub windows: Vec<(FxKey, PluginWindow)>,
    preview_add: Option<FxCfg>,
    /// "Open window" was clicked before the plugin had finished loading.
    window_when_ready: Option<(Target, usize)>,
    pub autostart: bool,
    pub edit_open: Option<Target>,
    pub settings_open: bool,
    pub upd: Arc<Mutex<(String, Option<String>)>>,
    pub upd_check: mpsc::Sender<()>,
    pub router: Arc<Router>,
    tray_rx: mpsc::Receiver<tray::Event>,
    /// The window is closed; MicLink goes on in the tray.
    hidden: bool,
    quitting: bool,
    pointer_gone: bool,
    pub router_dirty: bool,
    pub jobs_tx: mpsc::Sender<JobDone>,
    pub jobs_rx: mpsc::Receiver<JobDone>,
    rebuild: Option<(mpsc::Receiver<Rebuilt>, String)>,
    /// Cables to delete once the engine no longer uses them.
    dead_cables: Vec<String>,
    pub unavailable: HashSet<String>,
    pub create_query: String,
    pub app_query: String,
    pub apps_active: Vec<AppInfo>,
    pub apps_running: Vec<AppInfo>,
    pub apps_refreshed: Option<std::time::Instant>,
    pub popup: Option<Popup>,
    pub edit_tab: usize,
    pub selftest: Option<std::time::Instant>,
    /// Test hook: input played into the window without touching the real mouse, see `scripted_steps`.
    steps: std::collections::VecDeque<(u128, Step)>,
    born: std::time::Instant,
    /// Test hook, see `run_stress`.
    stress: Option<(std::time::Instant, u32)>,
    pub icons: HashMap<String, Option<egui::TextureHandle>>,
    /// cable names being created right now (so two quick adds never pick the same name)
    pub reserved: HashSet<String>,
    /// effect cards currently expanded: (strip id, index)
    pub fx_expanded: HashSet<(String, usize)>,
    /// The MicLink logo (title bar).
    pub logo: egui::TextureHandle,
    /// When some device failed to open (e.g. a cable re-attaching), try again shortly instead of giving up.
    pub retry_at: Option<std::time::Instant>,
    pub retries: u32,
    next_token: u64,
    /// Plugins being checked and loaded: (token, strip kind, strip id, path).
    loading: Vec<(u64, StripKind, String, String)>,
    pub sys_check: std::time::Instant,
    state_check: std::time::Instant,
    instance: Option<system::Instance>,
    /// The last error written to the log.
    logged_error: Option<String>,
}

pub fn ensure_matrix(cfg: &mut Config) {
    for c in &cfg.channels {
        for m in &cfg.mixes {
            if !cfg.routes.iter().any(|r| r.channel == c.id && r.mix == m.id) {
                cfg.routes.push(RouteCfg { channel: c.id.clone(), mix: m.id.clone(), gain: 1.0, muted: false, enabled: Some(false), fx: vec![], fx_on: vec![] });
            }
        }
    }
    for r in &mut cfg.routes { if r.enabled.is_none() { r.enabled = Some(r.gain > 0.0); } }
    let (cs, ms): (Vec<_>, Vec<_>) = (cfg.channels.iter().map(|c| c.id.clone()).collect(), cfg.mixes.iter().map(|m| m.id.clone()).collect());
    cfg.routes.retain(|r| cs.contains(&r.channel) && ms.contains(&r.mix));
    if let Some(m) = &mut cfg.monitor { if m.mix.as_ref().is_some_and(|id| !ms.contains(id)) { m.mix = None; } }
}

pub fn kind_of(t: Target) -> StripKind { match t { Target::Channel(_) => StripKind::Channel, Target::Mix(_) => StripKind::Mix, Target::Cell(..) => StripKind::Route } }

/// Short friendly name for a device ("Microphone (PRO X 2 LIGHTSPEED)" -> "PRO X 2 LIGHTSPEED").
/// Keep the last 8 distinct copies of the saved setup next to it, so no version change or bug can lose it.
fn backup_config(path: &std::path::Path) {
    let Some(dir) = path.parent() else { return };
    let Ok(cur) = std::fs::read(path) else { return };
    let mut backups: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("config.backup-"))).collect();
    backups.sort();
    if backups.last().is_some_and(|l| std::fs::read(l).ok().as_deref() == Some(cur.as_slice())) { return; }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let _ = std::fs::write(dir.join(format!("config.backup-{secs}.json")), &cur);
    backups.push(dir.join(format!("config.backup-{secs}.json")));
    while backups.len() > 8 { let _ = std::fs::remove_file(backups.remove(0)); }
}

pub fn short_name(dev: &str) -> String {
    match (dev.find('('), dev.rfind(')')) { (Some(a), Some(b)) if b > a + 1 => dev[a + 1..b].to_string(), _ => dev.to_string() }
}

/// Names of the input and output devices.
fn device_names(devs: &[devices::DeviceInfo]) -> (Vec<String>, Vec<String>) {
    (devs.iter().filter(|d| d.input && !d.output).map(|d| d.name.clone()).collect(), devs.iter().filter(|d| d.output).map(|d| d.name.clone()).collect())
}

/// Renames our cables in Windows, off the UI thread. While a name is being typed only the latest one counts.
fn spawn_namer() -> mpsc::Sender<Vec<(String, String)>> {
    let (tx, rx) = mpsc::channel::<Vec<(String, String)>>();
    std::thread::spawn(move || while let Ok(mut want) = rx.recv() {
        while let Ok(newer) = rx.recv_timeout(std::time::Duration::from_millis(200)) { want = newer; }
        for (id, name) in want {
            match cables::set_label(&id, &name) {
                Ok(true) => miclink_core::logfile::line(format!("device named \"{name} (MicLink)\"")),
                Ok(false) => {}
                Err(e) => miclink_core::logfile::line(format!("cannot name a device \"{name} (MicLink)\": {e:#}")),
            }
        }
    });
    tx
}

#[derive(Debug)]
struct DroppedByTest(PathBuf);
impl egui::DroppedFile for DroppedByTest {
    fn path(&self) -> &std::path::Path { &self.0 }
    fn bytes(&self) -> Result<Vec<u8>, String> { std::fs::read(&self.0).map_err(|e| e.to_string()) }
}

/// One step of a scripted test run.
enum Step { Move(egui::Pos2), Button(egui::Pos2, bool), Text(String), Drop(PathBuf) }

/// MICLINK_CLICKS="ms:step;...", where a step is `x,y` (click), `~x,y` (move), `+x,y` (press), `-x,y` (release),
/// `=text` (type) or `@path` (drop a file).
fn scripted_steps() -> std::collections::VecDeque<(u128, Step)> {
    let spec = std::env::var("MICLINK_CLICKS").unwrap_or_default();
    spec.split(';').filter_map(|c| {
        let (at, what) = c.split_once(':')?;
        let at = at.parse::<u128>().ok()?;
        if let Some(t) = what.strip_prefix('=') { return Some(vec![(at, Step::Text(t.into()))]); }
        if let Some(f) = what.strip_prefix('@') { return Some(vec![(at, Step::Drop(f.into()))]); }
        let (x, y) = what.trim_start_matches(['~', '+', '-']).split_once(',')?;
        let p = egui::pos2(x.parse().ok()?, y.parse().ok()?);
        Some(match what.chars().next()? { '~' => vec![(at, Step::Move(p))], '+' => vec![(at, Step::Button(p, true))], '-' => vec![(at, Step::Button(p, false))], _ => vec![(at, Step::Button(p, true)), (at + 80, Step::Button(p, false))] })
    }).flatten().collect()
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::setup(&cc.egui_ctx);
        let path = Config::default_path();
        if std::env::var_os("MICLINK_CONFIG").is_none() { backup_config(&path); }
        // Never silently overwrite a setup we could not read: keep a copy and say so.
        let mut load_err: Option<String> = None;
        let mut cfg = match Config::load(&path) {
            Ok(c) => c,
            Err(e) => {
                if path.exists() {
                    let bak = path.with_extension("json.bak");
                    let _ = std::fs::copy(&path, &bak);
                    load_err = Some(format!("Could not read your saved setup ({e}). A copy was kept as {}.", bak.display()));
                }
                Config::wave3_default()
            }
        };
        cfg.monitor = None; // the "listening to" monitor is no longer part of the UI
        ensure_matrix(&mut cfg);
        let devs = devices::list().unwrap_or_default();
        let (in_names, out_names) = device_names(&devs);
        miclink_core::update::cleanup();
        let upd = Arc::new(Mutex::new((String::new(), None)));
        let (upd_check, rx) = mpsc::channel::<()>();
        spawn_updater(upd.clone(), rx, cfg.auto_update && std::env::var_os("MICLINK_NO_UPDATE").is_none(), cc.egui_ctx.clone());
        let (jobs_tx, jobs_rx) = mpsc::channel();
        let logo = cc.egui_ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([64, 64], include_bytes!("../../../assets/icon_64.rgba")), egui::TextureOptions::LINEAR);
        let router = Arc::new(Router::start());
        let (tray_tx, tray_rx) = mpsc::channel();
        let (ctx, r) = (cc.egui_ctx.clone(), router.clone());
        tray::start(move |e| {
            // the window's thread gets no more turns: do what cannot wait and go
            if matches!(e, tray::Event::EndSession) { r.release_all(); miclink_core::logfile::line("MicLink closed: Windows asked for it"); std::process::exit(0); }
            let _ = tray_tx.send(e);
            ctx.request_repaint();
        });
        let (sounds, sounds_err) = sounds::Sounds::open(&path);
        let mut app = App {
            page: Page::Mixer, flow_pick: None, sounds, pictures: pictures::Pictures::start(cc.egui_ctx.clone()),
            ctx: cc.egui_ctx.clone(), cfg, path, engine: None, error: None, engine_error: false, restart: true, save: false, levels: HashMap::new(), xruns: 0, meters_at: std::time::Instant::now(),
            in_names, out_names, plugins: Scan::default(), scan_rx: None, folder_rx: None, windows: vec![], preview_add: None, window_when_ready: None, devs: devs.into_iter().map(|d| (d.id, d.name)).collect(), devs_rx: None, names_tx: spawn_namer(), named: vec![], devs_at: std::time::Instant::now(), autostart: autostart::is_enabled(), edit_open: None, settings_open: false,
            upd, upd_check, router, tray_rx, hidden: false, quitting: false, pointer_gone: false, router_dirty: true, jobs_tx, jobs_rx, rebuild: None, dead_cables: vec![], unavailable: HashSet::new(),
            create_query: String::new(), app_query: String::new(), apps_active: vec![], apps_running: vec![], apps_refreshed: None, popup: None, edit_tab: 0, selftest: None, stress: None, born: std::time::Instant::now(), steps: scripted_steps(), icons: HashMap::new(), reserved: HashSet::new(), fx_expanded: HashSet::new(), logo, retry_at: None, retries: 0, next_token: 0, loading: vec![],
            sys_check: std::time::Instant::now(), state_check: std::time::Instant::now(), instance: None, logged_error: None, drag: None,
        };
        if std::env::var_os("MICLINK_CONFIG").is_none() { app.reconcile_cables(); }
        app.start_scan();
        app.restart_engine();
        // started into the tray: never drawn, so eframe does not show it either
        if std::env::args().any(|a| a == "--tray") { if let Some(w) = cc.winit_window() { w.set_minimized(true); w.set_visible(false); app.hidden = true; } }
        if let Some(e) = load_err.or(sounds_err) { app.error = Some(e); }
        match std::env::var("MICLINK_PREVIEW").as_deref() {
            Ok("channel") => app.popup = Some(Popup::Channel(egui::pos2(252.0, 330.0))),
            Ok("output") => app.popup = Some(Popup::Output(egui::pos2(800.0, 150.0))),
            Ok("editor") => { app.edit_open = Some(Target::Channel(1)); }
            Ok("effects") => { app.edit_open = Some(Target::Channel(1)); app.edit_tab = 1; app.fx_expanded.insert(("ch1".into(), 0)); }
            Ok("cell") => { app.edit_open = Some(Target::Cell(0, 0)); app.fx_expanded.insert(("mic|monitor".into(), 0)); }
            // plugin test hook: MICLINK_PLUGIN = path of a .vst3 or .dll to put on the first channel; "pluginwin" also opens its window
            Ok(p @ ("plugin" | "pluginwin")) => {
                app.edit_open = Some(Target::Channel(0)); app.edit_tab = 1;
                let path = std::env::var("MICLINK_PLUGIN").unwrap_or_default();
                let f = if path.to_lowercase().ends_with(".dll") { Format::Vst2 } else { Format::Vst3 };
                if p == "pluginwin" { app.window_when_ready = Some((Target::Channel(0), 0)); }
                app.preview_add = Some(FxCfg::plugin(f, path));
            }
            Ok("addfx") => { app.edit_open = Some(Target::Channel(1)); app.edit_tab = 1; app.popup = Some(Popup::AddEffect(egui::pos2(602.0, 215.0))); }
            Ok("settings") => app.settings_open = true,
            Ok("flow") => app.page = Page::Flow,
            Ok("soundboard") => app.page = Page::Soundboard,
            Ok("stress") => app.stress = Some((std::time::Instant::now(), 0)),
            Ok("selftest") => {
                app.selftest = Some(std::time::Instant::now());
                app.add_channel("Selftest", vec![AppRef { exe: "tone.exe".into(), name: "Tone".into(), path: None }], false);
            }
            _ => {}
        }
        app
    }

    /// Test hook (MICLINK_PREVIEW=stress): rebuilds, bypass and removal with the plugins of the first channel running.
    /// Each line on stderr shows whether their settings survived.
    fn run_stress(&mut self) {
        let Some((at, step)) = self.stress else { return };
        if at.elapsed().as_millis() < 1500 || self.rebuild.is_some() || self.engine.is_none() || self.cfg.channels.is_empty() { return; }
        self.stress = Some((std::time::Instant::now(), step + 1));
        let id = self.cfg.channels[0].id.clone();
        let h = self.engine.clone().unwrap();
        let live: Vec<_> = self.cfg.channels[0].fx.iter().enumerate().filter_map(|(i, f)| h.fx_plugin(StripKind::Channel, &id, i, f.as_plugin()?.1)).collect();
        match step {
            0 => for p in &live { if let Some(x) = p.params().iter().find(|x| x.steps == 0) { p.set_param(x.id, 0.3); } },
            2 | 3 | 4 | 5 => self.restart = true,
            6 | 7 => { self.cfg.channels[0].fx_on = vec![step == 7; self.cfg.channels[0].fx.len()]; h.sync_live(&self.cfg); }
            8 | 9 if !self.cfg.channels[0].fx.is_empty() => { self.cfg.channels[0].fx.remove(0); self.cfg.channels[0].fx_on.remove(0); let _ = h.fx_remove(StripKind::Channel, &id, 0); }
            10 => self.quit(),
            _ => {}
        }
        let vals: Vec<_> = live.iter().map(|p| format!("{}={:.2}", p.name, p.params().iter().find(|x| x.steps == 0).map_or(-1.0, |x| x.value))).collect();
        eprintln!("[stress] step {step}: {vals:?}");
    }

    fn quit(&mut self) {
        self.quitting = true;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        self.ctx.request_repaint();
    }

    /// Closing the window only puts it away; the tray icon brings it back.
    fn poll_tray(&mut self, ctx: &egui::Context) {
        while let Ok(e) = self.tray_rx.try_recv() {
            match e {
                tray::Event::Show => {
                    self.pointer_gone = std::mem::take(&mut self.hidden);
                    for c in [egui::ViewportCommand::Visible(true), egui::ViewportCommand::Minimized(false), egui::ViewportCommand::Focus] { ctx.send_viewport_cmd(c); }
                    ctx.request_repaint();
                }
                tray::Event::Played => {} // woken up: `poll_sounds` sees to it
                tray::Event::Quit | tray::Event::EndSession => self.quit(),
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && tray::is_shown() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide(ctx);
        }
    }

    fn hide(&mut self, ctx: &egui::Context) {
        self.hidden = true;
        (self.popup, self.drag) = (None, None);
        // minimised too: nothing is drawn any more, only `logic` goes on
        for c in [egui::ViewportCommand::Minimized(true), egui::ViewportCommand::Visible(false)] { ctx.send_viewport_cmd(c); }
        if self.save { self.save_config(); }
    }

    /// Start-up housekeeping: ask (in the background) which cables exist, see `drop_stale_cables`.
    fn reconcile_cables(&mut self) {
        let (tx, ctx) = (self.jobs_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || { if let Ok(list) = cables::list() { let _ = tx.send(JobDone::Cables(list)); ctx.request_repaint(); } });
    }

    /// Drop "MicLink ..." cables that no channel uses.
    fn drop_stale_cables(&mut self, existing: Vec<Cable>) {
        // a cable being created right now is not in the setup yet
        if self.cfg.channels.iter().any(|c| c.pending) || self.cfg.mixes.iter().any(|m| m.pending) { return; }
        let used: HashSet<String> = self.cfg.channels.iter().filter_map(|c| c.cable.as_ref()).chain(self.cfg.mixes.iter().filter_map(|m| m.cable.as_ref())).map(|c| c.serial.clone()).collect();
        for c in &existing {
            if c.name.starts_with("MicLink ") && !used.contains(&c.serial) { self.spawn_job(Job::RemoveCable(c.serial.clone())); }
        }
    }

    pub fn spawn_job(&mut self, job: Job) {
        let tx = self.jobs_tx.clone();
        // the cable is always "MicLink <label>" (unique), whatever the channel is called
        let cname = match &job { Job::AddChannelCable { label, .. } | Job::AddOutputCable { label, .. } => Some(self.cable_name(label)), _ => None };
        if let Some(n) = &cname { self.reserved.insert(n.clone()); }
        std::thread::spawn(move || {
            let done = match job {
                Job::AddChannelCable { id, .. } => { let cname = cname.unwrap_or_default(); let cable = cables::add(&cname).map_err(|e| format!("{e:#}")); JobDone::Channel { id, cname, cable } }
                Job::AddOutputCable { id, .. } => { let cname = cname.unwrap_or_default(); let cable = cables::add(&cname).map_err(|e| format!("{e:#}")); JobDone::Output { id, cname, cable } }
                Job::RemoveCable(serial) => JobDone::Removed(cables::remove(&serial).map_err(|e| format!("{e:#}"))),
            };
            let _ = tx.send(done);
        });
    }

    /// New category channel: it appears at once (pending) and its cable is created in the background.
    pub fn add_channel(&mut self, label: &str, apps: Vec<AppRef>, edit: bool) {
        let id = self.next_id("ch");
        let mut ch = ChannelCfg::new(id.clone(), label);
        ch.apps = apps;
        ch.pending = true;
        self.cfg.channels.push(ch);
        ensure_matrix(&mut self.cfg);
        if edit { self.edit_open = Some(Target::Channel(self.cfg.channels.len() - 1)); self.edit_tab = 0; }
        self.spawn_job(Job::AddChannelCable { id, label: label.to_string() });
    }

    pub fn add_output(&mut self, label: &str) {
        let id = self.next_id("mix");
        let mut m = MixCfg::new(id.clone(), label);
        m.pending = true;
        self.cfg.mixes.push(m);
        ensure_matrix(&mut self.cfg);
        self.spawn_job(Job::AddOutputCable { id, label: label.to_string() });
    }

    /// The config as it should be saved: pending strips (no cable yet) are not persisted.
    fn persistable(&self) -> Config {
        let mut c = self.cfg.clone();
        c.channels.retain(|x| !x.pending);
        c.mixes.retain(|x| !x.pending);
        let (cs, ms): (Vec<_>, Vec<_>) = (c.channels.iter().map(|x| x.id.clone()).collect(), c.mixes.iter().map(|x| x.id.clone()).collect());
        c.routes.retain(|r| cs.contains(&r.channel) && ms.contains(&r.mix));
        c
    }

    /// Shell icon of an executable as a GPU texture (cached; `None` when it has none).
    pub fn icon(&mut self, ctx: &egui::Context, path: &str) -> Option<egui::TextureId> {
        if path.is_empty() { return None; }
        if !self.icons.contains_key(path) {
            let tex = miclink_core::policy::icon_rgba(path, 64).map(|(w, h, px)| ctx.load_texture(format!("icon:{path}"), egui::ColorImage::from_rgba_premultiplied([w, h], &px), egui::TextureOptions::LINEAR));
            self.icons.insert(path.to_string(), tex);
        }
        self.icons.get(path).and_then(|t| t.as_ref()).map(|t| t.id())
    }

    /// Unique cable name "MicLink <label>".
    pub fn cable_name(&self, label: &str) -> String {
        let base = cables::clean_name(&format!("MicLink {label}"));
        let mut taken: HashSet<String> = self.cfg.channels.iter().filter_map(|c| c.cable.as_ref()).chain(self.cfg.mixes.iter().filter_map(|m| m.cable.as_ref())).map(|c| c.name.clone()).collect();
        taken.extend(self.reserved.iter().cloned());
        let mut n = 1;
        let mut name = base.clone();
        while taken.contains(&name) { n += 1; name = format!("{base} {n}"); }
        name
    }

    pub fn next_id(&self, prefix: &str) -> String {
        let mut n = 1;
        loop { let id = format!("{prefix}{n}"); if !self.cfg.channels.iter().any(|c| c.id == id) && !self.cfg.mixes.iter().any(|m| m.id == id) { return id; } n += 1; }
    }

    fn drain_jobs(&mut self) {
        while let Ok(done) = self.jobs_rx.try_recv() {
            match done {
                JobDone::Channel { id, cname, cable } => {
                    self.reserved.remove(&cname);
                    let idx = self.cfg.channels.iter().position(|c| c.id == id);
                    match (cable, idx) {
                        (Ok(cb), Some(i)) => {
                            let ch = &mut self.cfg.channels[i];
                            ch.device = cb.rec.clone();
                            ch.cable = Some(cb);
                            ch.pending = false;
                            self.restart = true; self.router_dirty = true; self.save = true;
                        }
                        // removed while its cable was being created: the cable is not wanted any more
                        (Ok(cb), None) => self.spawn_job(Job::RemoveCable(cb.serial)),
                        (Err(e), Some(i)) => { self.cfg.channels.remove(i); self.edit_open = None; self.error = Some(e); ensure_matrix(&mut self.cfg); }
                        (Err(e), None) => self.error = Some(e),
                    }
                }
                JobDone::Output { id, cname, cable } => {
                    self.reserved.remove(&cname);
                    let idx = self.cfg.mixes.iter().position(|m| m.id == id);
                    match (cable, idx) {
                        (Ok(cb), Some(i)) => {
                            let m = &mut self.cfg.mixes[i];
                            m.device = cb.play.clone();
                            m.cable = Some(cb);
                            m.pending = false;
                            self.restart = true; self.save = true;
                        }
                        (Ok(cb), None) => self.spawn_job(Job::RemoveCable(cb.serial)),
                        (Err(e), Some(i)) => { self.cfg.mixes.remove(i); self.edit_open = None; self.error = Some(e); ensure_matrix(&mut self.cfg); }
                        (Err(e), None) => self.error = Some(e),
                    }
                }
                JobDone::Plugin { token, path, fx } => self.plugin_loaded(token, path, fx),
                JobDone::Sound { id, new, file } => self.sound_ready(id, new, file),
                JobDone::SoundImage { id, file } => self.sound_image_ready(id, file),
                JobDone::Cables(list) => self.drop_stale_cables(list),
                JobDone::Removed(r) => if let Err(e) = r { self.error = Some(e); },
            }
        }
    }

    /// Copy the state of plugins that changed (base64) into the config. Returns which ones changed.
    pub fn sync_states(&mut self) -> Vec<FxKey> {
        let Some(h) = self.engine.clone() else { return vec![] };
        let mut changed = vec![];
        let mut apply = |kind: StripKind, id: String, fx: &mut Vec<FxCfg>| for (i, f) in fx.iter_mut().enumerate() {
            let Some(path) = f.as_plugin().map(|p| p.1.to_string()) else { continue };
            let Some(state) = f.plugin_state_mut() else { continue };
            let Some(bytes) = h.fx_plugin(kind, &id, i, &path).and_then(|p| p.take_changed_state()) else { continue };
            *state = Some(base64::engine::general_purpose::STANDARD.encode(bytes));
            changed.push((kind, id.clone(), i));
        };
        for c in &mut self.cfg.channels { apply(StripKind::Channel, c.id.clone(), &mut c.fx); }
        for m in &mut self.cfg.mixes { apply(StripKind::Mix, m.id.clone(), &mut m.fx); }
        for r in &mut self.cfg.routes { apply(StripKind::Route, format!("{}|{}", r.channel, r.mix), &mut r.fx); }
        changed
    }

    pub fn save_config(&mut self) {
        self.sync_states();
        let _ = self.persistable().save(&self.path);
        self.save = false;
    }

    /// Everything that needs a new engine when it changes. Faders, mutes, names, app lists and plugin states do not.
    fn structure(&self) -> String {
        let mut c = self.persistable();
        c.vst2_dirs.clear();
        // the order strips are shown in is of no interest to the engine
        c.channels.sort_by(|a, b| a.id.cmp(&b.id));
        c.mixes.sort_by(|a, b| a.id.cmp(&b.id));
        c.routes.sort_by(|a, b| (&a.channel, &a.mix).cmp(&(&b.channel, &b.mix)));
        for x in &mut c.channels { x.hue = None; }
        // a cable is known by its serial number; which devices Windows made for it is looked up at each rebuild
        for (cable, device) in c.channels.iter_mut().map(|x| (&mut x.cable, &mut x.device)).chain(c.mixes.iter_mut().map(|x| (&mut x.cable, &mut x.device))) {
            if let Some(cb) = cable { *device = None; cb.play = None; cb.rec = None; }
        }
        for x in &mut c.channels { x.volume = 0.0; x.muted = false; x.name.clear(); x.apps.clear(); x.fx_on.clear(); }
        for x in &mut c.mixes { x.volume = 0.0; x.muted = false; x.name.clear(); x.fx_on.clear(); }
        for x in &mut c.routes { x.gain = 0.0; x.muted = false; x.enabled = None; x.fx_on.clear(); }
        for f in c.channels.iter_mut().map(|x| &mut x.fx).chain(c.mixes.iter_mut().map(|x| &mut x.fx)).chain(c.routes.iter_mut().map(|x| &mut x.fx)).flatten() {
            if let Some(s) = f.plugin_state_mut() { *s = None; }
        }
        format!("{:?}{:?}{:?}", c.channels, c.mixes, c.routes)
    }

    /// Rebuild the audio engine in the background. The current one keeps playing, and keeps following the controls,
    /// until the new one has everything loaded; only then does it hand over.
    pub fn restart_engine(&mut self) {
        if self.rebuild.is_some() { return; } // `restart` stays set: runs again when this one is done
        self.restart = false;
        self.sync_states();
        ensure_matrix(&mut self.cfg);
        let (cfg, old, structure) = (self.cfg.clone(), self.engine.clone(), self.structure());
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let _ = std::thread::Builder::new().name("engine-rebuild".into()).spawn(move || {
            // A missing device (unplugged mic, cable not yet there) must not stop everything else: leave that strip out.
            let mut ecfg = cfg;
            let mut own: Vec<&mut CableRef> = ecfg.channels.iter_mut().filter_map(|c| c.cable.as_mut()).chain(ecfg.mixes.iter_mut().filter_map(|m| m.cable.as_mut())).collect();
            if !own.is_empty() { cables::locate(&mut own); }
            let own: Vec<CableRef> = own.into_iter().map(|c| c.clone()).collect();
            for c in &mut ecfg.channels { if let Some(id) = c.cable.as_ref().and_then(|cb| cb.rec.clone()) { c.device = Some(id); } }
            for m in &mut ecfg.mixes { if let Some(id) = m.cable.as_ref().and_then(|cb| cb.play.clone()) { m.device = Some(id); } }
            let mut unavailable = HashSet::new();
            ecfg.channels.retain(|c| {
                if c.pending { return false; } // cable still being created
                if c.soundboard { return true; }
                let ok = devices::find(c.device.as_deref(), c.kind == SourceKind::Loopback).is_ok();
                if !ok { unavailable.insert(format!("c:{}", c.id)); }
                ok
            });
            ecfg.mixes.retain(|m| {
                if m.pending { return false; }
                let ok = devices::find(m.device.as_deref(), true).is_ok();
                if !ok { unavailable.insert(format!("m:{}", m.id)); }
                ok
            });
            ecfg.routes.retain(|r| ecfg.channels.iter().any(|c| c.id == r.channel) && ecfg.mixes.iter().any(|m| m.id == r.mix));
            let r = Engine::start_after(&ecfg, || { if let Some(h) = &old { h.stop(); } }).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Rebuilt { engine: r, unavailable, cables: own });
            ctx.request_repaint();
        });
        self.rebuild = Some((rx, structure));
    }

    /// Pick up a finished background rebuild.
    fn poll_rebuild(&mut self) {
        let Some((rx, structure)) = &self.rebuild else { return };
        let Rebuilt { engine: res, unavailable, cables } = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Rebuilt { engine: Err("the audio engine stopped while starting".into()), unavailable: HashSet::new(), cables: vec![] },
        };
        let same = *structure == self.structure();
        self.rebuild = None;
        self.unavailable = unavailable;
        for cb in cables {
            for c in self.cfg.channels.iter_mut().filter(|c| c.cable.as_ref().is_some_and(|x| x.serial == cb.serial)) { c.device = cb.rec.clone().or(c.device.take()); c.cable = Some(cb.clone()); }
            for m in self.cfg.mixes.iter_mut().filter(|m| m.cable.as_ref().is_some_and(|x| x.serial == cb.serial)) { m.device = cb.play.clone().or(m.device.take()); m.cable = Some(cb.clone()); }
        }
        self.named.clear(); // devices that came back may have their old names
        match res {
            Ok(h) => {
                // plugin settings changed on the old instances meanwhile: carry them over
                let changed = self.sync_states();
                if same {
                    for (k, id, i) in changed {
                        let Some((path, state)) = self.fx_at(k, &id).and_then(|l| l.get(i)).and_then(|f| f.as_plugin()).map(|p| (p.1.to_string(), p.2.clone())) else { continue };
                        let bytes = state.and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok());
                        if let (Some(p), Some(b)) = (h.fx_plugin(k, &id, i, &path), bytes) { let _ = p.load_state(&b); }
                    }
                }
                h.sync_live(&self.cfg);
                for f in h.failures.iter().chain(&h.fx_failures) { miclink_core::logfile::line(format!("audio engine: {f}")); }
                if h.failures.is_empty() {
                    self.retries = 0; self.retry_at = None;
                    if self.engine_error { self.error = None; self.engine_error = false; }
                    if !h.fx_failures.is_empty() && self.loading.is_empty() { self.error = Some(h.fx_failures.join("; ")); self.engine_error = true; }
                }
                else if self.retries < 6 { self.retries += 1; self.retry_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(1500)); }
                else { self.error = Some(h.failures.join("; ")); self.engine_error = true; self.retry_at = None; }
                for ((k, id, i), w) in &self.windows { if let Some(p) = self.fx_at(*k, id).and_then(|l| l.get(*i)).and_then(|f| f.as_plugin()).and_then(|f| h.fx_plugin(*k, id, *i, f.1)) { w.retarget(p); } }
                let old = self.engine.replace(Arc::new(h));
                std::thread::spawn(move || drop(old)); // unloading plugins can be slow
            }
            Err(e) => { self.error = Some(e); self.engine_error = true; }
        }
        // devices, channels or effects changed while the engine was being rebuilt: another pass
        if !same { self.restart = true; }
        else { for serial in std::mem::take(&mut self.dead_cables) { self.spawn_job(Job::RemoveCable(serial)); } }
        self.router_dirty = true;
        self.save = true;
    }

    fn fx_at(&self, k: StripKind, id: &str) -> Option<&Vec<FxCfg>> {
        match k {
            StripKind::Channel => self.cfg.channels.iter().find(|c| c.id == id).map(|c| &c.fx),
            StripKind::Mix => self.cfg.mixes.iter().find(|m| m.id == id).map(|m| &m.fx),
            StripKind::Route => { let (c, m) = id.split_once('|')?; self.cfg.routes.iter().find(|r| r.channel == c && r.mix == m).map(|r| &r.fx) }
        }
    }

    /// Tell the router which executable must play on which cable.
    pub fn update_router(&mut self) {
        self.router_dirty = false;
        let mut want: HashMap<String, String> = HashMap::new();
        for c in &self.cfg.channels {
            let Some(id) = c.cable.as_ref().and_then(|cb| cb.play.clone()) else { continue };
            if self.unavailable.contains(&format!("c:{}", c.id)) { continue; } // its apps would go silent
            for a in &c.apps { want.insert(a.exe.clone(), id.clone()); }
        }
        self.router.set_desired(want);
    }

    /// Our cables are shown in Windows under the name of the channel or output they carry.
    fn sync_names(&mut self) {
        let strips = self.cfg.channels.iter().map(|c| (&c.cable, &c.name)).chain(self.cfg.mixes.iter().map(|m| (&m.cable, &m.name)));
        let want: Vec<(String, String)> = strips.filter_map(|(cb, name)| Some((cb.as_ref()?, name.trim()))).filter(|(_, name)| !name.is_empty())
            .flat_map(|(cb, name)| [&cb.play, &cb.rec].into_iter().flatten().map(|id| (id.clone(), name.to_string())).collect::<Vec<_>>()).collect();
        if want != self.named { self.named = want.clone(); let _ = self.names_tx.send(want); }
    }

    /// Honour Windows "Animation effects = off" (re-checked every couple of seconds).
    fn sync_window_effects(&mut self, ctx: &egui::Context) {
        if self.sys_check.elapsed().as_secs() >= 2 {
            self.sys_check = std::time::Instant::now();
            theme::set_reduced_motion(!system::animations_enabled());
            ctx.all_styles_mut(|s| s.animation_time = if theme::reduced_motion() { 0.0 } else { 0.22 });
        }
    }

    /// What Windows calls a device the setup refers to by id, or by (part of) its name.
    pub fn device_name(&self, d: &str) -> String { self.devs.iter().find(|(id, _)| id.eq_ignore_ascii_case(d)).map_or_else(|| d.to_string(), |(_, n)| n.clone()) }

    pub fn refresh_apps(&mut self) {
        if self.apps_refreshed.is_some_and(|t| t.elapsed().as_secs() < 2) { return; }
        self.apps_refreshed = Some(std::time::Instant::now());
        let me = std::env::current_exe().ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_lowercase()));
        self.apps_active = miclink_core::policy::audio_apps().into_iter().filter(|a| Some(&a.exe) != me.as_ref()).collect();
        self.apps_running = miclink_core::policy::window_apps().into_iter().filter(|a| Some(&a.exe) != me.as_ref() && !self.apps_active.iter().any(|x| x.exe == a.exe)).collect();
    }

    fn poll_meters(&mut self) {
        let Some(h) = &self.engine else { return };
        self.xruns = 0;
        let fall = 36.0 * self.meters_at.elapsed().as_secs_f32().min(0.5); // dB per second, whatever the frame rate
        self.meters_at = std::time::Instant::now();
        for m in h.meters() {
            self.xruns += m.xruns;
            self.levels.entry(format!("{}:{}", m.kind, m.id)).or_default().follow(m.sides_db, fall);
        }
    }

    /// Engine kind + id of whatever an effect chain belongs to (channel, mix or crosspoint "channel|mix").
    pub fn target_id(&self, t: Target) -> Option<(StripKind, String)> {
        match t {
            Target::Channel(i) => self.cfg.channels.get(i).map(|c| (StripKind::Channel, c.id.clone())),
            Target::Mix(i) => self.cfg.mixes.get(i).map(|m| (StripKind::Mix, m.id.clone())),
            Target::Cell(ci, mi) => Some((StripKind::Route, format!("{}|{}", self.cfg.channels.get(ci)?.id, self.cfg.mixes.get(mi)?.id))),
        }
    }

    /// The effect list (and on/off flags) stored in the config for a target.
    pub fn target_fx(&mut self, t: Target) -> Option<(&mut Vec<FxCfg>, &mut Vec<bool>)> {
        match t {
            Target::Channel(i) => { let c = self.cfg.channels.get_mut(i)?; Some((&mut c.fx, &mut c.fx_on)) }
            Target::Mix(i) => { let m = self.cfg.mixes.get_mut(i)?; Some((&mut m.fx, &mut m.fx_on)) }
            Target::Cell(ci, mi) => {
                let (cid, mid) = (self.cfg.channels.get(ci)?.id.clone(), self.cfg.mixes.get(mi)?.id.clone());
                let r = self.cfg.routes.iter_mut().find(|r| r.channel == cid && r.mix == mid)?;
                Some((&mut r.fx, &mut r.fx_on))
            }
        }
    }

    /// Open the plugin's own window, or bring it to the front.
    pub fn open_plugin_window(&mut self, t: Target, idx: usize) {
        let Some((kind, id)) = self.target_id(t) else { return };
        let key = (kind, id, idx);
        if let Some((_, w)) = self.windows.iter().find(|(k, w)| *k == key && w.is_alive()) { w.show(); return; }
        let Some(path) = self.fx_at(kind, &key.1).and_then(|l| l.get(idx)).and_then(|f| f.as_plugin()).map(|p| p.1.to_string()) else { return };
        let Some((p, rate)) = self.engine.as_ref().and_then(|h| Some((h.fx_plugin(kind, &key.1, idx, &path)?, h.fx_rate(kind, &key.1)?))) else {
            // just added, or the engine is being rebuilt: open it as soon as the plugin runs
            if self.loading.is_empty() && self.rebuild.is_none() && !self.restart { self.error = Some("This plugin is not running, so its window cannot open.".into()); }
            else { self.window_when_ready = Some((t, idx)); }
            return;
        };
        match PluginWindow::open(&path, p, rate) { Ok(w) => self.windows.push((key, w)), Err(e) => self.error = Some(format!("Cannot open the plugin's window: {e}")) }
    }

    /// Forget windows that were closed; report the ones that failed.
    fn poll_windows(&mut self) {
        let mut err = None;
        self.windows.retain(|(_, w)| { let alive = w.is_alive(); if !alive { err = w.take_error().or(err.take()); } alive });
        if err.is_some() { self.error = err; }
    }

    pub fn window_open(&self, key: &FxKey) -> bool { self.windows.iter().any(|(k, _)| k == key) }

    /// Remove a channel or output; its cable goes with it and its apps return to the default output.
    pub fn remove_target(&mut self, t: Target) {
        let cable = match t {
            Target::Channel(i) if i < self.cfg.channels.len() => { let c = self.cfg.channels.remove(i); c.cable }
            Target::Mix(i) if i < self.cfg.mixes.len() => { let m = self.cfg.mixes.remove(i); m.cable }
            Target::Cell(..) => None,
            _ => None,
        };
        self.edit_open = None;
        let ids: HashSet<&String> = self.cfg.channels.iter().map(|c| &c.id).chain(self.cfg.mixes.iter().map(|m| &m.id)).collect();
        self.windows.retain(|((_, id, _), _)| id.split('|').all(|p| ids.contains(&p.to_string())));
        self.restart = true; self.router_dirty = true; self.save = true;
        // the cable goes once the engine and the apps playing on it have let go of it (see poll_rebuild)
        if let Some(cb) = cable { self.dead_cables.push(cb.serial); }
    }

    /// Add an effect to the strip being edited and open its card. A plugin appears at once and is checked and
    /// loaded in the background; until then audio passes through its slot.
    fn add_effect_to_target(&mut self, fx: FxCfg) {
        let Some(t) = self.edit_open else { return };
        let Some((kind, id)) = self.target_id(t) else { return };
        if let Some((_, path, _)) = fx.as_plugin() {
            self.next_token += 1;
            let (token, path, cfg, tx, ctx) = (self.next_token, path.to_string(), fx.clone(), self.jobs_tx.clone(), self.ctx.clone());
            let rate = self.engine.as_ref().and_then(|h| h.fx_reserve(kind, &id, token).ok()).unwrap_or(48000);
            self.loading.push((token, kind, id.clone(), path.clone()));
            std::thread::spawn(move || {
                // loading happens in the plugin's own process, so one that crashes only reports an error
                let fx = build_effect(&cfg, rate as f32).map_err(|e| format!("{e:#}"));
                let _ = tx.send(JobDone::Plugin { token, path, fx });
                ctx.request_repaint();
            });
        } else if let Some(h) = self.engine.as_ref() { let _ = h.fx_add(kind, &id, &fx); } // fails only if its device is away
        let Some((list, on)) = self.target_fx(t) else { return };
        list.push(fx);
        on.resize(list.len(), true);
        let idx = list.len() - 1;
        self.fx_expanded.insert((id, idx));
        self.save = true;
    }

    fn plugin_loaded(&mut self, token: u64, path: String, fx: Result<Box<dyn Effect>, String>) {
        let Some(p) = self.loading.iter().position(|l| l.0 == token) else { return };
        let (_, kind, id, _) = self.loading.remove(p);
        match fx {
            Ok(fx) => {
                let done = self.engine.as_ref().is_some_and(|h| h.fx_fulfil(token, fx, true));
                if let (true, Some(h)) = (done, &self.engine) { h.sync_live(&self.cfg); }
                // the engine was rebuilt meanwhile, with an empty slot for it
                if !done && self.fx_at(kind, &id).is_some_and(|l| l.iter().any(|f| f.as_plugin().is_some_and(|p| p.1 == path))) && self.engine.is_some() { self.restart = true; }
            }
            Err(e) => {
                // take its card away
                let list = match kind {
                    StripKind::Channel => self.cfg.channels.iter_mut().find(|c| c.id == id).map(|c| (&mut c.fx, &mut c.fx_on)),
                    StripKind::Mix => self.cfg.mixes.iter_mut().find(|m| m.id == id).map(|m| (&mut m.fx, &mut m.fx_on)),
                    StripKind::Route => self.cfg.routes.iter_mut().find(|r| format!("{}|{}", r.channel, r.mix) == id).map(|r| (&mut r.fx, &mut r.fx_on)),
                };
                if let Some((fx, on)) = list {
                    if let Some(i) = fx.iter().rposition(|f| f.as_plugin().is_some_and(|p| p.1 == path)) {
                        fx.remove(i);
                        if i < on.len() { on.remove(i); }
                        if let Some(h) = &self.engine { let _ = h.fx_remove(kind, &id, i); }
                    }
                }
                self.error = Some(e);
                self.save = true;
            }
        }
    }

    pub fn start_scan(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.scan_rx = Some(rx);
        let (dirs, ctx) = (self.cfg.vst2_dirs.clone(), self.ctx.clone());
        std::thread::spawn(move || { let _ = tx.send(plugin::scan(&dirs)); ctx.request_repaint(); });
    }

    /// Does a strip play or record on this device? One on "default" may follow any device that is not a virtual one,
    /// and a cable that was away may come back as a new device.
    fn uses_device(&self, id: &str, name: &str) -> bool {
        let (n, ours, foreign) = (name.to_lowercase(), name.contains("MicLink"), name.contains("Virtual Audio"));
        let waiting = |key: String| ours && self.unavailable.contains(&key);
        let named = |d: &Option<String>| match d { Some(d) => d.eq_ignore_ascii_case(id) || n.contains(&d.to_lowercase()), None => !ours && !foreign };
        self.cfg.channels.iter().any(|c| named(&c.device) || c.cable.is_some() && waiting(format!("c:{}", c.id)))
            || self.cfg.mixes.iter().any(|m| named(&m.device) || m.cable.is_some() && waiting(format!("m:{}", m.id)))
    }

    /// Results of small background tasks: plugin scan, folder picker, device list.
    fn poll_background(&mut self) {
        if let Some(s) = self.scan_rx.as_ref().and_then(|rx| rx.try_recv().ok()) { self.plugins = s; self.scan_rx = None; }
        if let Some(rx) = &self.folder_rx {
            match rx.try_recv() {
                Ok(d) => { self.folder_rx = None; if !self.cfg.vst2_dirs.contains(&d) { self.cfg.vst2_dirs.push(d); self.save = true; } self.start_scan(); }
                Err(mpsc::TryRecvError::Disconnected) => self.folder_rx = None, // cancelled
                Err(_) => {}
            }
        }
        if let Some(list) = self.devs_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.devs_rx = None;
            (self.in_names, self.out_names) = device_names(&list);
            let now: HashMap<String, String> = list.into_iter().map(|d| (d.id, d.name)).collect();
            let before = std::mem::replace(&mut self.devs, now);
            // something was plugged in or out: strips waiting for a device may work now, others may have lost theirs
            let mut changed = before.iter().filter(|(id, _)| !self.devs.contains_key(*id)).chain(self.devs.iter().filter(|(id, _)| !before.contains_key(*id)));
            if changed.any(|(id, name)| self.uses_device(id, name)) { self.restart = true; self.retries = 0; }
        }
        if self.devs_rx.is_none() && self.devs_at.elapsed().as_secs() >= 4 {
            self.devs_at = std::time::Instant::now();
            let (tx, rx) = mpsc::channel();
            self.devs_rx = Some(rx);
            std::thread::spawn(move || { let _ = tx.send(devices::list().unwrap_or_default()); });
        }
    }

    pub fn apply(&mut self, p: Pending) {
        if let Some((column, from, to)) = p.moved {
            if column { self.cfg.move_mix(from, to); } else { self.cfg.move_channel(from, to); }
            self.window_when_ready = None; // it points at a position
            self.save = true;
        }
        if let Some(t) = p.fx { self.edit_open = Some(t); self.edit_tab = 1; }
        if let Some(t) = p.edit { self.edit_open = Some(t); self.edit_tab = 0; }
        if p.toggle_settings { self.settings_open = !self.settings_open; }
        if let Some((t, i)) = p.plugin_window { self.open_plugin_window(t, i); }
        if let Some((key, id, v)) = p.plugin_param { if let Some((_, w)) = self.windows.iter().find(|(k, _)| *k == key) { w.send_param(id, v); } }
        // positions after the removed effect shift, so windows of that strip would control the wrong one
        if let Some((k, id)) = p.fx_removed { self.windows.retain(|((k2, i2, _), _)| (*k2, i2) != (k, &id)); }
        if p.pick_folder && self.folder_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.folder_rx = Some(rx);
            std::thread::spawn(move || { if let Some(d) = rfd::FileDialog::new().set_title("Folder with VST2 plugins").pick_folder() { let _ = tx.send(d); } });
        }
        for j in p.jobs { self.spawn_job(j); }
        if let Some((label, apps, edit)) = p.add_channel { self.add_channel(&label, apps, edit); }
        if let Some(label) = p.add_output { self.add_output(&label); }
        if let Some(d) = p.new_device_channel {
            let mut ch = ChannelCfg::new(self.next_id("ch"), short_name(&d));
            ch.device = Some(d);
            self.cfg.channels.push(ch);
            self.restart = true;
        }
        if let Some(d) = p.new_loopback_channel {
            let mut ch = ChannelCfg::new(self.next_id("ch"), short_name(&d));
            ch.kind = SourceKind::Loopback; ch.device = Some(d);
            self.cfg.channels.push(ch);
            self.restart = true;
        }
        if let Some(d) = p.new_output_device {
            let mut m = MixCfg::new(self.next_id("mix"), short_name(&d));
            m.device = Some(d);
            self.cfg.mixes.push(m);
            self.restart = true;
        }
        if let Some(t) = p.remove { self.remove_target(t); }
        if let Some(fx) = p.add_effect { self.add_effect_to_target(fx); }
        if let Some(po) = p.popup { self.popup = Some(po); self.create_query.clear(); self.app_query.clear(); self.apps_refreshed = None; }
        if p.router_dirty { self.router_dirty = true; }
        if p.live { self.save = true; }
        if p.structural { self.restart = true; self.retries = 0; }
    }
}

impl eframe::App for App {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    /// Everything that is not drawing. Runs before each frame, and goes on (more slowly) while the window is closed.
    fn logic(&mut self, ctx: &egui::Context, _f: &mut eframe::Frame) {
        self.poll_tray(ctx);
        // meters need a steady frame rate only while someone can see them
        let (hidden, focused) = ctx.input(|i| (self.hidden || i.viewport().minimized == Some(true) || i.viewport().occluded == Some(true), i.focused));
        ctx.request_repaint_after(std::time::Duration::from_millis(if hidden { 500 } else if focused { 33 } else { 66 }));
        // while hidden the input is that of the last frame shown
        let busy = !hidden && ctx.input(|i| i.pointer.any_down());
        self.sync_window_effects(ctx);
        self.drain_jobs();
        self.poll_background();
        self.poll_windows();
        self.poll_meters();
        self.poll_rebuild();
        self.poll_sounds(ctx, hidden);
        if self.rebuild.is_none() && self.engine.as_ref().is_some_and(|h| h.device_lost()) { self.restart = true; self.retries = 0; }
        self.run_stress();
        for n in plugin::take_notices().into_iter().chain(self.router.take_notices()) { self.error = Some(n); }
        if self.engine.is_some() && self.preview_add.is_some() { let fx = self.preview_add.take().unwrap(); self.add_effect_to_target(fx); }
        if self.loading.is_empty() && self.rebuild.is_none() && !self.restart && self.preview_add.is_none() { if let Some((t, i)) = self.window_when_ready.take() { self.open_plugin_window(t, i); } }
        // plugin settings changed by the user are saved shortly after
        if self.state_check.elapsed().as_secs() >= 3 && !busy {
            self.state_check = std::time::Instant::now();
            if !self.sync_states().is_empty() { self.save = true; }
        }
        if self.selftest.is_some_and(|t| t.elapsed().as_secs() > 18) && !self.cfg.channels.is_empty() { self.selftest = None; self.remove_target(Target::Channel(0)); }

        if self.retry_at.is_some_and(|t| std::time::Instant::now() >= t) { self.retry_at = None; self.restart = true; }
        if self.restart { self.restart_engine(); }
        else if self.save && !busy { self.save_config(); }
        if self.router_dirty && self.engine.is_some() { self.update_router(); }
        self.sync_names();

        // whatever is shown to the user as an error is also written down
        if self.error != self.logged_error {
            if let Some(e) = &self.error { miclink_core::logfile::line(format!("shown: {e}")); }
            self.logged_error = self.error.clone();
        }

        // an update was installed: relaunch the new build
        let installed = self.upd.lock().unwrap().1.take();
        if installed.is_some() {
            self.save_config();
            self.close_sounds();
            self.router.release_all();
            if let Some(h) = self.engine.take() { h.stop(); }
            tray::remove();
            drop(self.instance.take());
            if let Ok(exe) = std::env::current_exe() { let _ = std::process::Command::new(exe).args(self.hidden.then_some("--tray")).spawn(); }
            std::process::exit(0);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut pend = Pending { loading_or_rebuilding: !self.loading.is_empty() || self.rebuild.is_some() || self.restart, ..Default::default() };
        views::draw(self, ui, &mut pend);
        dialogs::draw(self, &ctx, &mut pend);
        self.apply(pend);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // the pointer was over the close button when the window went away
        if std::mem::take(&mut self.pointer_gone) { raw.events.push(egui::Event::PointerGone); }
        // the keys of a shortcut being chosen are not typed into the page
        if self.sounds.is_capturing() { raw.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_))); }
        if self.steps.is_empty() { return; }
        raw.focused = true; // a window under test is behind the user's own
        ctx.request_repaint();
        if self.steps.front().is_some_and(|c| self.born.elapsed().as_millis() >= c.0) {
            match self.steps.pop_front().unwrap().1 {
                Step::Move(p) => raw.events.push(egui::Event::PointerMoved(p)),
                Step::Button(pos, pressed) => { raw.events.push(egui::Event::PointerMoved(pos)); raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }); }
                Step::Text(t) => raw.events.push(egui::Event::Text(t)),
                Step::Drop(f) => raw.dropped_files.push(Arc::new(DroppedByTest(f))),
            }
        }
    }

    fn on_exit(&mut self) {
        tray::remove();
        // apps routed into a category would go silent without us: put them back on the default output
        self.router.release_all();
        self.save_config();
        self.close_sounds();
        // a cable removed a moment ago whose clean-up had not started yet
        if !self.dead_cables.is_empty() { if let Some(h) = &self.engine { h.stop(); } for s in std::mem::take(&mut self.dead_cables) { let _ = miclink_core::cables::remove(&s); } }
    }
}

/// Checks GitHub releases at start and every 6 hours (or on demand) and installs updates by itself.
fn spawn_updater(state: Arc<Mutex<(String, Option<String>)>>, rx: mpsc::Receiver<()>, auto: bool, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut first = true;
        loop {
            let manual = !first && rx.recv_timeout(std::time::Duration::from_secs(6 * 3600)).is_ok();
            if first && !auto { first = false; continue; }
            first = false;
            if !auto && !manual { continue; }
            state.lock().unwrap().0 = "checking for updates…".into();
            ctx.request_repaint();
            let r = miclink_core::update::update_now();
            let mut s = state.lock().unwrap();
            match r {
                Ok(Some(v)) => { miclink_core::logfile::line(format!("updated to {v}")); s.0 = format!("updated to v{v}, restarting…"); s.1 = Some(v); }
                Ok(None) => s.0 = "up to date".into(),
                Err(e) => { miclink_core::logfile::line(format!("update check failed: {e:#}")); s.0 = format!("update check failed: {e}") }
            }
            drop(s);
            ctx.request_repaint();
        }
    });
}

fn main() -> eframe::Result {
    if plugin_window::run_if_helper() { return Ok(()); }
    if std::env::args().any(|a| a == "--quit") { tray::quit_running(); return Ok(()); }
    // two running copies would fight over devices, app routing and the saved setup
    let test = std::env::var_os("MICLINK_CONFIG").is_some();
    let instance = if test { None } else { match system::claim_single_instance() { Some(i) => Some(i), None => return Ok(()) } };
    miclink_core::quiet::recover();
    miclink_core::logfile::line(format!("MicLink {} started", miclink_core::update::VERSION));
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_decorations(false).with_icon(egui::IconData { rgba: include_bytes!("../../../assets/icon_256.rgba").to_vec(), width: 256, height: 256 }).with_inner_size([1360.0, 760.0]).with_min_inner_size([980.0, 520.0]).with_title("MicLink"),
        ..Default::default()
    };
    let ended = eframe::run_native("MicLink", opts, Box::new(move |cc| { let mut app = App::new(cc); app.instance = instance; Ok(Box::new(app)) }));
    miclink_core::logfile::line(match &ended { Ok(()) => "MicLink closed".to_string(), Err(e) => format!("MicLink stopped with an error: {e}") });
    ended
}
