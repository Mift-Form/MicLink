#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! MicLink standalone: mixer matrix (inputs as rows x outputs as columns) wired to the real engine.
//! Categories (virtual channels) own a virtual cable that is created when you add them and removed with them.
mod dialogs;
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
use vst3_host::PluginWindow;

/// A small floating menu anchored at a point (create channel, create output, add app).
#[derive(Clone, Copy, PartialEq)]
pub enum Popup { Channel(egui::Pos2), Output(egui::Pos2), AddApp(egui::Pos2) }

#[derive(Clone, Copy, PartialEq)]
pub enum Target { Channel(usize), Mix(usize) }

/// Work that must not block the UI (creating a cable takes ~3 s).
pub enum Job {
    AddChannelCable { name: String, apps: Vec<AppRef>, edit: bool },
    AddOutputCable { name: String },
    RemoveCable(String),
}
pub enum JobDone {
    Channel { name: String, apps: Vec<AppRef>, edit: bool, cable: Result<Cable, String> },
    Output { name: String, cable: Result<Cable, String> },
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
    pub new_device_channel: Option<String>,
    pub new_loopback_channel: Option<String>,
    pub new_output_device: Option<String>,
    pub remove: Option<Target>,
    pub popup: Option<Popup>,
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
    pub editors: Vec<PluginWindow>,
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
    pub unavailable: HashSet<String>,
    pub create_query: String,
    pub app_query: String,
    pub apps_active: Vec<AppInfo>,
    pub apps_running: Vec<AppInfo>,
    pub apps_refreshed: Option<std::time::Instant>,
    pub popup: Option<Popup>,
    pub edit_tab: usize,
    pub selftest: Option<std::time::Instant>,
}

pub fn ensure_matrix(cfg: &mut Config) {
    for c in &cfg.channels {
        for m in &cfg.mixes {
            if !cfg.routes.iter().any(|r| r.channel == c.id && r.mix == m.id) {
                cfg.routes.push(RouteCfg { channel: c.id.clone(), mix: m.id.clone(), gain: 1.0, muted: false, enabled: Some(false) });
            }
        }
    }
    for r in &mut cfg.routes { if r.enabled.is_none() { r.enabled = Some(r.gain > 0.0); } }
    let (cs, ms): (Vec<_>, Vec<_>) = (cfg.channels.iter().map(|c| c.id.clone()).collect(), cfg.mixes.iter().map(|m| m.id.clone()).collect());
    cfg.routes.retain(|r| cs.contains(&r.channel) && ms.contains(&r.mix));
    if let Some(m) = &mut cfg.monitor { if m.mix.as_ref().is_some_and(|id| !ms.contains(id)) { m.mix = None; } }
}

pub fn kind_of(t: Target) -> StripKind { match t { Target::Channel(_) => StripKind::Channel, Target::Mix(_) => StripKind::Mix } }

/// Short friendly name for a device ("Microphone (PRO X 2 LIGHTSPEED)" -> "PRO X 2 LIGHTSPEED").
pub fn short_name(dev: &str) -> String {
    match (dev.find('('), dev.rfind(')')) { (Some(a), Some(b)) if b > a + 1 => dev[a + 1..b].to_string(), _ => dev.to_string() }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::setup(&cc.egui_ctx);
        let path = Config::default_path();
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
        if cfg.monitor.is_none() { cfg.monitor = Some(MonitorCfg { device: Some("Headphones (Elgato Wave:3)".into()), mix: None, volume: 1.0, muted: false }); }
        ensure_matrix(&mut cfg);
        let devs = devices::list().unwrap_or_default();
        let in_names = devs.iter().filter(|d| d.input && !d.output).map(|d| d.name.clone()).collect();
        let out_names = devs.iter().filter(|d| d.output).map(|d| d.name.clone()).collect();
        miclink_core::update::cleanup();
        let upd = Arc::new(Mutex::new((String::new(), None)));
        let (upd_check, rx) = mpsc::channel::<()>();
        spawn_updater(upd.clone(), rx, cfg.auto_update && std::env::var_os("MICLINK_NO_UPDATE").is_none(), cc.egui_ctx.clone());
        let (jobs_tx, jobs_rx) = mpsc::channel();
        let mut app = App {
            cfg, path, engine: None, error: None, restart: true, save: false, last_state_sync: std::time::Instant::now(), peaks: HashMap::new(), xruns: 0,
            in_names, out_names, plugins: vst3::scan(), editors: vec![], autostart: autostart::is_enabled(), fx_open: None, edit_open: None, settings_open: false,
            upd, upd_check, router: Router::start(), router_dirty: true, jobs_tx, jobs_rx, busy: 0, unavailable: HashSet::new(),
            create_query: String::new(), app_query: String::new(), apps_active: vec![], apps_running: vec![], apps_refreshed: None, popup: None, edit_tab: 0, selftest: None,
        };
        if std::env::var_os("MICLINK_CONFIG").is_none() { app.reconcile_cables(); }
        app.restart_engine();
        if load_err.is_some() { app.error = load_err; }
        match std::env::var("MICLINK_PREVIEW").as_deref() {
            Ok("channel") => app.popup = Some(Popup::Channel(egui::pos2(252.0, 330.0))),
            Ok("output") => app.popup = Some(Popup::Output(egui::pos2(800.0, 150.0))),
            Ok("editor") => { app.edit_open = Some(Target::Channel(1)); }
            Ok("effects") => { app.edit_open = Some(Target::Channel(1)); app.edit_tab = 1; }
            Ok("settings") => app.settings_open = true,
            Ok("selftest") => {
                app.selftest = Some(std::time::Instant::now());
                app.spawn_job(Job::AddChannelCable { name: "Selftest".into(), apps: vec![AppRef { exe: "tone.exe".into(), name: "Tone".into() }], edit: false });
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
        let cname = match &job { Job::AddChannelCable { name, .. } | Job::AddOutputCable { name } => Some(self.cable_name(name)), _ => None };
        self.busy += 1;
        std::thread::spawn(move || {
            let done = match job {
                Job::AddChannelCable { name, apps, edit } => { let cable = cables::add(cname.as_deref().unwrap_or(&name)).map_err(|e| format!("{e:#}")); JobDone::Channel { name, apps, edit, cable } }
                Job::AddOutputCable { name } => { let cable = cables::add(cname.as_deref().unwrap_or(&name)).map_err(|e| format!("{e:#}")); JobDone::Output { name, cable } }
                Job::RemoveCable(serial) => JobDone::Removed(cables::remove(&serial).map_err(|e| format!("{e:#}"))),
            };
            let _ = tx.send(done);
        });
    }

    /// Unique cable name "MicLink <label>".
    pub fn cable_name(&self, label: &str) -> String {
        let base = cables::clean_name(&format!("MicLink {label}"));
        let taken: HashSet<String> = self.cfg.channels.iter().filter_map(|c| c.cable.as_ref()).chain(self.cfg.mixes.iter().filter_map(|m| m.cable.as_ref())).map(|c| c.name.clone()).collect();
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
                JobDone::Channel { name, apps, edit, cable } => match cable {
                    Ok(cb) => {
                        let mut ch = ChannelCfg::new(self.next_id("ch"), name);
                        ch.device = Some(cables::recording_name(&cb.name));
                        ch.cable = Some(CableRef { serial: cb.serial, name: cb.name });
                        ch.apps = apps;
                        self.cfg.channels.push(ch);
                        if edit { self.edit_open = Some(Target::Channel(self.cfg.channels.len() - 1)); }
                        self.restart = true; self.router_dirty = true;
                    }
                    Err(e) => self.error = Some(e),
                },
                JobDone::Output { name, cable } => match cable {
                    Ok(cb) => {
                        let mut m = MixCfg::new(self.next_id("mix"), name);
                        m.device = Some(cables::playback_name(&cb.name));
                        m.cable = Some(CableRef { serial: cb.serial, name: cb.name });
                        self.cfg.mixes.push(m);
                        self.restart = true;
                    }
                    Err(e) => self.error = Some(e),
                },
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
    }

    pub fn save_config(&mut self) {
        self.sync_states();
        let _ = self.cfg.save(&self.path);
        self.save = false;
        self.last_state_sync = std::time::Instant::now();
    }

    pub fn restart_engine(&mut self) {
        self.restart = false;
        self.editors.clear();
        self.sync_states();
        if let Some(h) = self.engine.take() { h.stop(); }
        ensure_matrix(&mut self.cfg);
        // A missing device (unplugged mic, cable not yet created) must not stop everything else: leave that strip out.
        let mut ecfg = self.cfg.clone();
        self.unavailable.clear();
        ecfg.channels.retain(|c| {
            let ok = devices::find(c.device.as_deref(), c.kind == SourceKind::Loopback).is_ok();
            if !ok { self.unavailable.insert(format!("c:{}", c.id)); }
            ok
        });
        ecfg.mixes.retain(|m| {
            let ok = devices::find(m.device.as_deref(), true).is_ok();
            if !ok { self.unavailable.insert(format!("m:{}", m.id)); }
            ok
        });
        if let Some(mon) = &ecfg.monitor { if devices::find(mon.device.as_deref(), true).is_err() { ecfg.monitor = None; } }
        ecfg.routes.retain(|r| ecfg.channels.iter().any(|c| c.id == r.channel) && ecfg.mixes.iter().any(|m| m.id == r.mix));
        match Engine::start(&ecfg) {
            Ok(h) => { self.engine = Some(h); self.error = None; }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        let _ = self.cfg.save(&self.path);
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

    pub fn open_plugin_editor(&mut self, t: Target, idx: usize) {
        let (kind, id) = match t { Target::Channel(i) => (StripKind::Channel, self.cfg.channels[i].id.clone()), Target::Mix(i) => (StripKind::Mix, self.cfg.mixes[i].id.clone()) };
        let Some(plugin) = self.engine.as_ref().and_then(|h| h.fx_plugin(kind, &id, idx)) else { self.error = Some("plugin not loaded".into()); return };
        let link = plugin.lock().ok().and_then(|p| p.control_link()).map(|l| (l, format!("{id} VST3")));
        let mut w = PluginWindow::with_link(plugin, link);
        match w.open() { Ok(()) => self.editors.push(w), Err(e) => self.error = Some(format!("editor: {e}")) }
    }

    /// Remove a channel or output; its cable goes with it and its apps return to the default output.
    pub fn remove_target(&mut self, t: Target) {
        let cable = match t {
            Target::Channel(i) if i < self.cfg.channels.len() => { let c = self.cfg.channels.remove(i); c.cable }
            Target::Mix(i) if i < self.cfg.mixes.len() => { let m = self.cfg.mixes.remove(i); m.cable }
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

    pub fn apply(&mut self, p: Pending) {
        if let Some(t) = p.fx { self.edit_open = Some(t); self.edit_tab = 1; }
        if let Some(t) = p.edit { self.edit_open = Some(t); self.edit_tab = 0; }
        if p.toggle_settings { self.settings_open = !self.settings_open; }
        if let Some((t, i)) = p.plugin_editor { self.open_plugin_editor(t, i); }
        for j in p.jobs { self.spawn_job(j); }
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
        if let Some(po) = p.popup { self.popup = Some(po); self.create_query.clear(); self.app_query.clear(); self.apps_refreshed = None; }
        if p.router_dirty { self.router_dirty = true; }
        if p.live { self.save = true; }
        if p.structural { self.restart = true; }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
        self.drain_jobs();
        self.poll_meters();
        for w in &self.editors { let _ = w.service_platform_events(); }
        self.editors.retain_mut(|w| { if w.closed_by_user() { w.close(); false } else { true } });
        if self.last_state_sync.elapsed().as_secs() >= 5 && self.cfg.channels.iter().map(|c| &c.fx).chain(self.cfg.mixes.iter().map(|m| &m.fx)).flatten().any(|f| matches!(f, FxCfg::Vst3 { .. })) {
            self.save_config();
        }

        if self.selftest.is_some_and(|t| t.elapsed().as_secs() > 18) && !self.cfg.channels.is_empty() { self.selftest = None; self.remove_target(Target::Channel(0)); }
        let mut pend = Pending::default();
        views::draw(self, ui, &mut pend);
        dialogs::draw(self, &ctx, &mut pend);
        self.apply(pend);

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
        viewport: egui::ViewportBuilder::default().with_inner_size([1360.0, 760.0]).with_min_inner_size([980.0, 520.0]).with_title("MicLink"),
        ..Default::default()
    };
    eframe::run_native("MicLink", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
