#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! MicLink standalone: mixer matrix (inputs as rows x outputs as columns) wired to the real engine.
//! Categories (virtual channels) own a virtual cable that is created when you add them and removed with them.
mod dialogs;
mod system;
mod theme;
mod views;

use base64::Engine as _;
use eframe::egui;
use miclink_core::cables::{self, Cable};
use miclink_core::config::{AppRef, CableRef, ChannelCfg, Config, FxCfg, MixCfg, MonitorCfg, RouteCfg, SourceKind};
use miclink_core::engine::StripKind;
use miclink_core::policy::AppInfo;
use miclink_core::router::Router;
use miclink_core::vst3::{self, PluginEntry};
use miclink_core::{autostart, devices, Engine, EngineHandle};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};

/// A small floating menu anchored at a point (create channel, create output, add app).
#[derive(Clone, Copy, PartialEq)]
pub enum Popup { Channel(egui::Pos2), Output(egui::Pos2), AddApp(egui::Pos2), AddEffect(egui::Pos2) }

#[derive(Clone, Copy, PartialEq)]
pub enum Target { Channel(usize), Mix(usize), /// One crosspoint of the table: (input row, output column).
    Cell(usize, usize) }

/// Work that must not block the UI (creating a cable takes ~3 s).
pub enum Job {
    /// The channel/output with this id is already on screen (pending); create the cable that backs it.
    AddChannelCable { id: String, label: String },
    AddOutputCable { id: String, label: String },
    RemoveCable(String),
}
pub enum JobDone {
    Channel { id: String, cname: String, cable: Result<Cable, String> },
    Output { id: String, cname: String, cable: Result<Cable, String> },
    Removed(Result<(), String>),
}

/// Things the UI asks for during a frame; applied after drawing.
#[derive(Default)]
pub struct Pending {
    pub structural: bool,
    pub live: bool,
    pub router_dirty: bool,
    pub plugin_editor: Option<(Target, usize)>,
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

pub struct App {
    pub cfg: Config,
    pub path: PathBuf,
    pub engine: Option<EngineHandle>,
    pub error: Option<String>,
    pub restart: bool,
    pub save: bool,
    pub last_state_sync: std::time::Instant,
    pub peaks: HashMap<String, f32>,
    pub xruns: u64,
    pub in_names: Vec<String>,
    pub out_names: Vec<String>,
    pub plugins: Vec<PluginEntry>,
    pub autostart: bool,
    pub fx_open: Option<Target>,
    pub edit_open: Option<Target>,
    pub settings_open: bool,
    pub upd: Arc<Mutex<(String, Option<String>)>>,
    pub upd_check: mpsc::Sender<()>,
    pub router: Router,
    pub router_dirty: bool,
    pub jobs_tx: mpsc::Sender<JobDone>,
    pub jobs_rx: mpsc::Receiver<JobDone>,
    pub busy: u32,
    pub rebuild: Option<(mpsc::Receiver<(Result<EngineHandle, String>, HashSet<String>)>, String)>,
    pub unavailable: HashSet<String>,
    pub create_query: String,
    pub app_query: String,
    pub apps_active: Vec<AppInfo>,
    pub apps_running: Vec<AppInfo>,
    pub apps_refreshed: Option<std::time::Instant>,
    pub popup: Option<Popup>,
    pub edit_tab: usize,
    pub selftest: Option<std::time::Instant>,
    pub icons: HashMap<String, Option<egui::TextureHandle>>,
    /// cable names being created right now (so two quick adds never pick the same name)
    pub reserved: HashSet<String>,
    /// effect cards currently expanded: (strip id, index)
    pub fx_expanded: HashSet<(String, usize)>,
    /// The MicLink logo (title bar).
    pub logo: egui::TextureHandle,
    /// When some device failed to open (e.g. a cable re-attaching), try again shortly instead of giving up.
    pub retry_at: Option<std::time::Instant>,
    /// Test hook (MICLINK_PREVIEW=vst3flow): scripted plugin actions, logged to stderr.
    pub script: Option<(std::time::Instant, u32)>,
    pub script_log: u64,
    pub retries: u32,
    pub sys_check: std::time::Instant,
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
        let in_names = devs.iter().filter(|d| d.input && !d.output).map(|d| d.name.clone()).collect();
        let out_names = devs.iter().filter(|d| d.output).map(|d| d.name.clone()).collect();
        miclink_core::update::cleanup();
        let upd = Arc::new(Mutex::new((String::new(), None)));
        let (upd_check, rx) = mpsc::channel::<()>();
        spawn_updater(upd.clone(), rx, cfg.auto_update && std::env::var_os("MICLINK_NO_UPDATE").is_none(), cc.egui_ctx.clone());
        let (jobs_tx, jobs_rx) = mpsc::channel();
        let logo = cc.egui_ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([64, 64], include_bytes!("../../../assets/icon_64.rgba")), egui::TextureOptions::LINEAR);
        let mut app = App {
            cfg, path, engine: None, error: None, restart: true, save: false, last_state_sync: std::time::Instant::now(), peaks: HashMap::new(), xruns: 0,
            in_names, out_names, plugins: vst3::scan(), autostart: autostart::is_enabled(), fx_open: None, edit_open: None, settings_open: false,
            upd, upd_check, router: Router::start(), router_dirty: true, jobs_tx, jobs_rx, busy: 0, rebuild: None, unavailable: HashSet::new(),
            create_query: String::new(), app_query: String::new(), apps_active: vec![], apps_running: vec![], apps_refreshed: None, popup: None, edit_tab: 0, selftest: None, icons: HashMap::new(), reserved: HashSet::new(), fx_expanded: HashSet::new(), logo, retry_at: None, retries: 0, script: None, script_log: 99,
            sys_check: std::time::Instant::now(),
        };
        if std::env::var_os("MICLINK_CONFIG").is_none() { app.reconcile_cables(); }
        app.restart_engine();
        if load_err.is_some() { app.error = load_err; }
        match std::env::var("MICLINK_PREVIEW").as_deref() {
            Ok("channel") => app.popup = Some(Popup::Channel(egui::pos2(252.0, 330.0))),
            Ok("output") => app.popup = Some(Popup::Output(egui::pos2(800.0, 150.0))),
            Ok("editor") => { app.edit_open = Some(Target::Channel(1)); }
            Ok("effects") => { app.edit_open = Some(Target::Channel(1)); app.edit_tab = 1; app.fx_expanded.insert(("ch1".into(), 0)); }
            Ok("cell") => { app.edit_open = Some(Target::Cell(0, 0)); app.fx_expanded.insert(("mic|monitor".into(), 0)); }
            Ok("vst3ui") => { app.edit_open = Some(Target::Channel(0)); app.edit_tab = 1; app.add_effect_to_target(FxCfg::Vst3 { path: r"C:\Program Files\Common Files\VST3\Elgato\ElgatoEq.vst3".to_string(), state: None }); }
            Ok("vst3flow") => { app.script = Some((std::time::Instant::now(), 0)); }
            Ok("addfx") => { app.edit_open = Some(Target::Channel(1)); app.edit_tab = 1; app.popup = Some(Popup::AddEffect(egui::pos2(640.0, 640.0))); }
            Ok("settings") => app.settings_open = true,
            Ok("selftest") => {
                app.selftest = Some(std::time::Instant::now());
                app.add_channel("Selftest", vec![AppRef { exe: "tone.exe".into(), name: "Tone".into(), path: None }], false);
            }
            _ => {}
        }
        app
    }

    /// Start-up housekeeping: re-create cables the service lost and drop stale "MicLink ..." cables no channel uses.
    fn reconcile_cables(&mut self) {
        let Ok(existing) = cables::list() else { return };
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
        self.busy += 1;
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
            self.busy = self.busy.saturating_sub(1);
            match done {
                JobDone::Channel { id, cname, cable } => {
                    self.reserved.remove(&cname);
                    let idx = self.cfg.channels.iter().position(|c| c.id == id);
                    match (cable, idx) {
                        (Ok(cb), Some(i)) => {
                            let ch = &mut self.cfg.channels[i];
                            ch.device = Some(cables::recording_name(&cb.name));
                            ch.cable = Some(CableRef { serial: cb.serial, name: cb.name });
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
                            m.device = Some(cables::playback_name(&cb.name));
                            m.cable = Some(CableRef { serial: cb.serial, name: cb.name });
                            m.pending = false;
                            self.restart = true; self.save = true;
                        }
                        (Ok(cb), None) => self.spawn_job(Job::RemoveCable(cb.serial)),
                        (Err(e), Some(i)) => { self.cfg.mixes.remove(i); self.edit_open = None; self.error = Some(e); ensure_matrix(&mut self.cfg); }
                        (Err(e), None) => self.error = Some(e),
                    }
                }
                JobDone::Removed(r) => if let Err(e) = r { self.error = Some(e); },
            }
        }
    }

    /// Copy live plugin state (base64) into the config so it survives restarts and relaunches.
    pub fn sync_states(&mut self) {
        let Some(h) = &self.engine else { return };
        let mut apply = |kind: StripKind, id: &str, fx: &mut Vec<FxCfg>| {
            let states = h.fx_states(kind, id);
            for (i, f) in fx.iter_mut().enumerate() {
                if let (FxCfg::Vst3 { state, .. }, Some(Some(bytes))) = (f, states.get(i)) {
                    *state = Some(base64::engine::general_purpose::STANDARD.encode(bytes));
                }
            }
        };
        for c in &mut self.cfg.channels { let id = c.id.clone(); apply(StripKind::Channel, &id, &mut c.fx); }
        for m in &mut self.cfg.mixes { let id = m.id.clone(); apply(StripKind::Mix, &id, &mut m.fx); }
        for r in &mut self.cfg.routes { let id = format!("{}|{}", r.channel, r.mix); apply(StripKind::Route, &id, &mut r.fx); }
    }

    pub fn save_config(&mut self) {
        self.sync_states();
        let _ = self.persistable().save(&self.path);
        self.save = false;
        self.last_state_sync = std::time::Instant::now();
    }

    /// Rebuild the audio engine in the background. The UI never waits: changes are made to the config at once,
    /// and a rebuild that finishes with an out-of-date config is simply followed by another one.
    pub fn restart_engine(&mut self) {
        if self.rebuild.is_some() { return; } // `restart` stays set: runs again when this one is done
        self.restart = false;
        self.sync_states();
        ensure_matrix(&mut self.cfg);
        let snapshot = serde_json::to_string(&self.persistable()).unwrap_or_default();
        let (cfg, old) = (self.cfg.clone(), self.engine.take());
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new().name("engine-rebuild".into()).spawn(move || {
            if let Some(h) = old { h.stop(); }
            // A missing device (unplugged mic, cable not yet there) must not stop everything else: leave that strip out.
            let mut ecfg = cfg;
            let mut unavailable = HashSet::new();
            ecfg.channels.retain(|c| {
                if c.pending { return false; } // cable still being created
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
            if let Some(mon) = &ecfg.monitor { if devices::find(mon.device.as_deref(), true).is_err() { ecfg.monitor = None; } }
            ecfg.routes.retain(|r| ecfg.channels.iter().any(|c| c.id == r.channel) && ecfg.mixes.iter().any(|m| m.id == r.mix));
            let r = Engine::start(&ecfg).map_err(|e| format!("{e:#}"));
            let _ = tx.send((r, unavailable));
        });
        self.rebuild = Some((rx, snapshot));
    }

    /// Pick up a finished background rebuild.
    fn poll_rebuild(&mut self) {
        let Some((rx, snapshot)) = &self.rebuild else { return };
        let Ok((res, unavailable)) = rx.try_recv() else { return };
        let snapshot = snapshot.clone();
        self.rebuild = None;
        self.unavailable = unavailable;
        match res {
            Ok(h) => {
                if h.failures.is_empty() { self.retries = 0; self.retry_at = None; self.error = None; }
                else if self.retries < 6 { self.retries += 1; self.retry_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(1500)); self.error = None; }
                else { self.error = Some(h.failures.join("; ")); self.retry_at = None; }
                self.engine = Some(h);
            }
            Err(e) => self.error = Some(e),
        }
        // anything changed while the engine was being rebuilt (volume, a new effect...) needs another pass
        if serde_json::to_string(&self.persistable()).unwrap_or_default() != snapshot { self.restart = true; }
        self.router_dirty = true;
        let _ = self.persistable().save(&self.path);
    }
    /// Tell the router which executable must play on which cable.
    pub fn update_router(&mut self) {
        self.router_dirty = false;
        let mut want: HashMap<String, String> = HashMap::new();
        for c in &self.cfg.channels {
            let Some(cb) = &c.cable else { continue };
            let Ok(dev) = devices::find(Some(&cables::playback_name(&cb.name)), true) else { continue };
            let id = devices::id_of(&dev);
            for a in &c.apps { want.insert(a.exe.clone(), id.clone()); }
        }
        self.router.set_desired(want);
    }

    /// Honour Windows "Animation effects = off" (re-checked every couple of seconds).
    fn sync_window_effects(&mut self, _ctx: &egui::Context) {
        if self.sys_check.elapsed().as_secs() >= 2 {
            self.sys_check = std::time::Instant::now();
            theme::set_reduced_motion(!system::animations_enabled());
        }
    }

    /// Scripted VST3 lifecycle for crash hunting: add, editor, close, rebuild, bypass, remove.
    fn run_script(&mut self) {
        let Some((t0, step)) = self.script else { return };
        let secs = t0.elapsed().as_secs();
        let path = r"C:\Program Files\Common Files\VST3\Elgato\ElgatoEq.vst3".to_string();
        if step != 99 { let n = self.cfg.channels.first().map(|c| c.fx.len()).unwrap_or(0); if secs % 2 == 0 && self.script_log != secs { self.script_log = secs; eprintln!("t={secs}s step={step} fx_in_cfg={n} engine={}", self.engine.is_some()); } }
        let next = match (step, secs) {
            (0, 4..) => { eprintln!("STEP 1 add VST3"); self.edit_open = Some(Target::Channel(0)); self.add_effect_to_target(FxCfg::Vst3 { path, state: None }); 1 }
            (1, 8..) => { eprintln!("STEP 2 open plugin editor"); let n = self.cfg.channels[0].fx.len() - 1; if let Some(pl) = self.engine.as_ref().and_then(|h| h.fx_plugin(StripKind::Channel, "mic", n)) { if let Ok(mut g) = pl.lock() { let r = g.update_parameters(|u| { u.set(917724590, 0.9); Ok(()) }); eprintln!("set parameter: {:?}", r.is_ok()); } } 2 }
            (2, 13..) => { eprintln!("STEP 3 close editor window"); miclink_core::vst3::close_editors(); 3 }
            (3, 15..) => { eprintln!("STEP 4 rebuild engine (restore plugin state)"); self.restart = true; 4 }
            (4, 20..) => { eprintln!("STEP 5 bypass off/on"); if let Some(h) = self.engine.as_ref() { let n = self.cfg.channels[0].fx.len() - 1; let _ = h.fx_set_enabled(StripKind::Channel, "mic", n, false); let _ = h.fx_set_enabled(StripKind::Channel, "mic", n, true); } 5 }
            (5, 23..) => { eprintln!("STEP 6 remove effect"); let n = self.cfg.channels[0].fx.len() - 1; self.cfg.channels[0].fx.remove(n); if let Some(h) = self.engine.as_ref() { let _ = h.fx_remove(StripKind::Channel, "mic", n); } 6 }
            (6, 26..) => { eprintln!("STEP 7 done, no crash"); std::process::exit(0); }
            _ => step,
        };
        self.script = Some((t0, next));
    }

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
        for m in h.meters() {
            self.xruns += m.xruns;
            let e = self.peaks.entry(format!("{}:{}", m.kind, m.id)).or_insert(-90.0);
            *e = if m.peak_db > *e { m.peak_db } else { (*e - 1.2).max(m.peak_db).max(-90.0) };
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

    pub fn open_plugin_editor(&mut self, t: Target, idx: usize) {
        let Some((kind, id)) = self.target_id(t) else { return };
        let Some(plugin) = self.engine.as_ref().and_then(|h| h.fx_plugin(kind, &id, idx)) else { self.error = Some("plugin not loaded".into()); return };
        let _ = plugin;
        // The plugin editor window is switched off for now: opening it hangs or crashes the app (under investigation).
        self.error = Some("The plugin editor window is temporarily unavailable. The plugin itself works.".into());
    }

    /// Remove a channel or output; its cable goes with it and its apps return to the default output.
    pub fn remove_target(&mut self, t: Target) {
        let cable = match t {
            Target::Channel(i) if i < self.cfg.channels.len() => { let c = self.cfg.channels.remove(i); c.cable }
            Target::Mix(i) if i < self.cfg.mixes.len() => { let m = self.cfg.mixes.remove(i); m.cable }
            Target::Cell(..) => None,
            _ => None,
        };
        self.fx_open = None; self.edit_open = None;
        self.restart = true; self.router_dirty = true;
        if let Some(cb) = cable { self.pending_cable_removal(cb.serial); }
    }

    fn pending_cable_removal(&mut self, serial: String) {
        // The engine must release the device first: stop it, release app routes, then drop the cable.
        if let Some(h) = self.engine.take() { h.stop(); }
        self.update_router();
        self.router.release_all();
        self.update_router();
        self.spawn_job(Job::RemoveCable(serial));
    }

    /// Add an effect to the strip being edited (live, plugins keep their state) and open its card.
    fn add_effect_to_target(&mut self, fx: FxCfg) {
        let Some(t) = self.edit_open else { return };
        let Some((kind, id)) = self.target_id(t) else { return };
        if let Some(h) = self.engine.as_ref() { if let Err(e) = h.fx_add(kind, &id, &fx) { self.error = Some(e.to_string()); return; } }
        let Some((list, on)) = self.target_fx(t) else { return };
        list.push(fx);
        on.resize(list.len(), true);
        let idx = list.len() - 1;
        self.fx_expanded.insert((id, idx));
        self.save = true;
    }

    pub fn apply(&mut self, p: Pending) {
        if let Some(t) = p.fx { self.edit_open = Some(t); self.edit_tab = 1; }
        if let Some(t) = p.edit { self.edit_open = Some(t); self.edit_tab = 0; }
        if p.toggle_settings { self.settings_open = !self.settings_open; }
        if let Some((t, i)) = p.plugin_editor { self.open_plugin_editor(t, i); }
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

    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
        self.sync_window_effects(&ctx);
        self.drain_jobs();
        self.poll_meters();
        if self.last_state_sync.elapsed().as_secs() >= 5 && self.cfg.channels.iter().map(|c| &c.fx).chain(self.cfg.mixes.iter().map(|m| &m.fx)).flatten().any(|f| matches!(f, FxCfg::Vst3 { .. })) {
            self.save_config();
        }

        self.poll_rebuild();
        self.run_script();
        if self.selftest.is_some_and(|t| t.elapsed().as_secs() > 18) && !self.cfg.channels.is_empty() { self.selftest = None; self.remove_target(Target::Channel(0)); }
        let mut pend = Pending::default();
        views::draw(self, ui, &mut pend);
        dialogs::draw(self, &ctx, &mut pend);
        self.apply(pend);

        if self.retry_at.is_some_and(|t| std::time::Instant::now() >= t) { self.retry_at = None; self.restart = true; }
        if self.restart { self.restart_engine(); }
        else if self.save && !ctx.input(|i| i.pointer.any_down()) { self.save_config(); }
        if self.router_dirty && self.engine.is_some() { self.update_router(); }

        // an update was installed: relaunch the new build
        let installed = self.upd.lock().unwrap().1.take();
        if installed.is_some() {
            self.save_config();
            self.router.release_all();
            if let Some(h) = self.engine.take() { h.stop(); }
            if let Ok(exe) = std::env::current_exe() { let _ = std::process::Command::new(exe).spawn(); }
            std::process::exit(0);
        }
    }

    fn on_exit(&mut self) {
        // apps routed into a category would go silent without us: put them back on the default output
        self.router.release_all();
        self.save_config();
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
                Ok(Some(v)) => { s.0 = format!("updated to v{v}, restarting…"); s.1 = Some(v); }
                Ok(None) => s.0 = "up to date".into(),
                Err(e) => s.0 = format!("update check failed: {e}"),
            }
            drop(s);
            ctx.request_repaint();
        }
    });
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_decorations(false).with_icon(egui::IconData { rgba: include_bytes!("../../../assets/icon_256.rgba").to_vec(), width: 256, height: 256 }).with_inner_size([1360.0, 760.0]).with_min_inner_size([980.0, 520.0]).with_title("MicLink"),
        ..Default::default()
    };
    eframe::run_native("MicLink", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
