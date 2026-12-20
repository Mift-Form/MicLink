#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! MicLink standalone: mixer matrix (inputs on the left x outputs on top) wired to the real engine.
use base64::Engine as _;
use eframe::egui::{self, Color32, RichText, Vec2};
use miclink_core::config::{BandCfg, BandKind, ChannelCfg, Config, FxCfg, MixCfg, MonitorCfg, RouteCfg, SourceKind};
use miclink_core::engine::StripKind;
use miclink_core::vst3::{self, PluginEntry};
use miclink_core::{autostart, devices, Engine, EngineHandle};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use vst3_host::PluginWindow;

const BG: Color32 = Color32::from_rgb(32, 32, 32);
const CELL: Color32 = Color32::from_rgb(45, 45, 45);
const CELL_MUTED: Color32 = Color32::from_rgb(74, 34, 34);
const CELL_BLOCKED: Color32 = Color32::from_rgb(38, 38, 38);
const ACCENT: Color32 = Color32::from_rgb(120, 170, 255);
const COL_W: f32 = 210.0;
const ROW_H: f32 = 56.0;

#[derive(Clone, Copy, PartialEq)]
enum Target { Channel(usize), Mix(usize) }

struct App {
    cfg: Config,
    path: PathBuf,
    engine: Option<EngineHandle>,
    error: Option<String>,
    restart: bool,
    save: bool,
    last_state_sync: std::time::Instant,
    peaks: HashMap<String, f32>,
    xruns: u64,
    in_names: Vec<String>,  // capture endpoints
    out_names: Vec<String>, // playback endpoints
    plugins: Vec<PluginEntry>,
    editors: Vec<PluginWindow>,
    autostart: bool,
    fx_open: Option<Target>,
    /// (status text, version installed and waiting for restart)
    upd: Arc<Mutex<(String, Option<String>)>>,
    upd_check: mpsc::Sender<()>,
}

fn ensure_matrix(cfg: &mut Config) {
    for c in &cfg.channels {
        for m in &cfg.mixes {
            if !cfg.routes.iter().any(|r| r.channel == c.id && r.mix == m.id) {
                cfg.routes.push(RouteCfg { channel: c.id.clone(), mix: m.id.clone(), gain: 0.0, muted: false });
            }
        }
    }
    let (cs, ms): (Vec<_>, Vec<_>) = (cfg.channels.iter().map(|c| c.id.clone()).collect(), cfg.mixes.iter().map(|m| m.id.clone()).collect());
    cfg.routes.retain(|r| cs.contains(&r.channel) && ms.contains(&r.mix));
    if let Some(m) = &mut cfg.monitor { if m.mix.as_ref().is_some_and(|id| !ms.contains(id)) { m.mix = None; } }
}

fn kind_of(t: Target) -> StripKind { match t { Target::Channel(_) => StripKind::Channel, Target::Mix(_) => StripKind::Mix } }

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.widgets.inactive.bg_fill = Color32::from_rgb(70, 70, 70);
        v.selection.bg_fill = ACCENT;
        cc.egui_ctx.set_visuals(v);
        let path = Config::default_path();
        let mut cfg = Config::load(&path).unwrap_or_else(|_| Config::wave3_default());
        if cfg.monitor.is_none() { cfg.monitor = Some(MonitorCfg { device: Some("Headphones (Elgato Wave:3)".into()), mix: None, volume: 1.0, muted: false }); }
        ensure_matrix(&mut cfg);
        let devs = devices::list().unwrap_or_default();
        let in_names = devs.iter().filter(|d| d.input && !d.output).map(|d| d.name.clone()).collect();
        let out_names = devs.iter().filter(|d| d.output).map(|d| d.name.clone()).collect();
        miclink_core::update::cleanup();
        let upd = Arc::new(Mutex::new((String::new(), None)));
        let (upd_check, rx) = mpsc::channel::<()>();
        spawn_updater(upd.clone(), rx, cfg.auto_update, cc.egui_ctx.clone());
        let mut app = App { cfg, path, engine: None, error: None, restart: true, save: false, last_state_sync: std::time::Instant::now(), peaks: HashMap::new(), xruns: 0, in_names, out_names, plugins: vst3::scan(), editors: vec![], autostart: autostart::is_enabled(), fx_open: None, upd, upd_check };
        app.restart_engine();
        app
    }

    /// Copy live plugin state (base64) into the config so it survives restarts and relaunches.
    fn sync_states(&mut self) {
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

    fn save_config(&mut self) {
        self.sync_states();
        let _ = self.cfg.save(&self.path);
        self.save = false;
        self.last_state_sync = std::time::Instant::now();
    }

    fn restart_engine(&mut self) {
        self.restart = false;
        self.editors.clear();
        self.sync_states();
        if let Some(h) = self.engine.take() { h.stop(); }
        ensure_matrix(&mut self.cfg);
        match Engine::start(&self.cfg) {
            Ok(h) => { self.engine = Some(h); self.error = None; }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        let _ = self.cfg.save(&self.path);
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

    fn open_editor(&mut self, t: Target, idx: usize) {
        let (kind, id) = match t { Target::Channel(i) => (StripKind::Channel, self.cfg.channels[i].id.clone()), Target::Mix(i) => (StripKind::Mix, self.cfg.mixes[i].id.clone()) };
        let Some(plugin) = self.engine.as_ref().and_then(|h| h.fx_plugin(kind, &id, idx)) else { self.error = Some("plugin not loaded".into()); return };
        let link = plugin.lock().ok().and_then(|p| p.control_link()).map(|l| (l, format!("{id} VST3")));
        let mut w = PluginWindow::with_link(plugin, link);
        match w.open() { Ok(()) => self.editors.push(w), Err(e) => self.error = Some(format!("editor: {e}")) }
    }
}

fn meter(ui: &mut egui::Ui, db: f32, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 6.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(25, 25, 25));
    let f = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let col = if db > -3.0 { Color32::from_rgb(230, 70, 70) } else if db > -12.0 { Color32::from_rgb(230, 200, 60) } else { Color32::from_rgb(70, 200, 100) };
    let mut r = rect;
    r.set_width(rect.width() * f);
    ui.painter().rect_filled(r, 3.0, col);
}

/// Output device picker. `None` = system default.
fn out_combo(ui: &mut egui::Ui, id: String, cur: &mut Option<String>, names: &[String], width: f32) -> bool {
    let before = cur.clone();
    let label = cur.clone().unwrap_or_else(|| "System default".into());
    egui::ComboBox::from_id_salt(id).width(width).selected_text(RichText::new(label).small()).show_ui(ui, |ui| {
        ui.selectable_value(cur, None, "System default");
        for n in names { ui.selectable_value(cur, Some(n.clone()), n); }
    });
    *cur != before
}

/// One list for all inputs: microphones/line-ins first, then playback devices (captured as loopback).
fn in_combo(ui: &mut egui::Ui, id: String, kind: &mut SourceKind, dev: &mut Option<String>, ins: &[String], outs: &[String]) -> bool {
    let (bk, bd) = (*kind, dev.clone());
    let label = match (&*kind, &*dev) { (SourceKind::Capture, None) => "Default microphone".to_string(), (SourceKind::Capture, Some(d)) => d.clone(), (SourceKind::Loopback, None) => "Default playback".into(), (SourceKind::Loopback, Some(d)) => format!("🔊 {d}") };
    egui::ComboBox::from_id_salt(id).width(COL_W - 24.0).selected_text(RichText::new(label).small()).show_ui(ui, |ui| {
        ui.label(RichText::new("Inputs").small().weak());
        if ui.selectable_label(*kind == SourceKind::Capture && dev.is_none(), "Default microphone").clicked() { *kind = SourceKind::Capture; *dev = None; }
        for n in ins { if ui.selectable_label(*kind == SourceKind::Capture && dev.as_deref() == Some(n), n).clicked() { *kind = SourceKind::Capture; *dev = Some(n.clone()); } }
        ui.separator();
        ui.label(RichText::new("Playback devices (what plays on them)").small().weak());
        for n in outs { if ui.selectable_label(*kind == SourceKind::Loopback && dev.as_deref() == Some(n), format!("🔊 {n}")).clicked() { *kind = SourceKind::Loopback; *dev = Some(n.clone()); } }
    });
    *kind != bk || *dev != bd
}

fn drag(ui: &mut egui::Ui, label: &str, v: &mut f32, r: std::ops::RangeInclusive<f32>) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| { ui.label(label); ch = ui.add(egui::DragValue::new(v).range(r).speed(0.1)).drag_stopped(); });
    ch
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
        self.poll_meters();
        // pump plugin editor windows (they live on this thread)
        for w in &self.editors { let _ = w.service_platform_events(); }
        self.editors.retain_mut(|w| { if w.closed_by_user() { w.close(); false } else { true } });
        if self.last_state_sync.elapsed().as_secs() >= 5 && self.cfg.channels.iter().map(|c| &c.fx).chain(self.cfg.mixes.iter().map(|m| &m.fx)).flatten().any(|f| matches!(f, FxCfg::Vst3 { .. })) {
            self.save_config();
        }

        let mut structural = false;
        let mut live_changed = false;
        let mut open_editor: Option<(Target, usize)> = None;

        egui::CentralPanel::default().show(ui, |ui| {
            // ---- top bar: engine status, "listening to", options
            ui.horizontal(|ui| {
                ui.heading("Mixer");
                ui.add_space(12.0);
                if self.engine.is_some() { ui.colored_label(Color32::from_rgb(70, 200, 100), "● running"); } else { ui.colored_label(Color32::from_rgb(230, 70, 70), "● stopped"); }
                if self.xruns > 0 { ui.label(RichText::new(format!("glitches: {}", self.xruns)).small().weak()); }
                { let st = self.upd.lock().unwrap().0.clone(); ui.label(RichText::new(format!("v{} · {}", miclink_core::update::VERSION, if st.is_empty() { "…".into() } else { st })).small().weak()); if ui.small_button("check updates").clicked() { let _ = self.upd_check.send(()); } }
                ui.add_space(16.0);
                if let Some(mon) = self.cfg.monitor.as_mut() {
                    ui.label("Listening to");
                    let cur = mon.mix.as_ref().and_then(|id| self.cfg.mixes.iter().find(|m| &m.id == id)).map(|m| m.name.clone()).unwrap_or_else(|| "No mix selected".into());
                    egui::ComboBox::from_id_salt("monmix").selected_text(cur).show_ui(ui, |ui| {
                        let mut sel = mon.mix.clone();
                        ui.selectable_value(&mut sel, None, "No mix selected");
                        for m in &self.cfg.mixes { ui.selectable_value(&mut sel, Some(m.id.clone()), &m.name); }
                        if sel != mon.mix { mon.mix = sel; live_changed = true; if let Some(h) = &self.engine { let _ = h.set_monitor_mix(mon.mix.as_deref()); } }
                    });
                    ui.label("on");
                    if out_combo(ui, "mondev".into(), &mut mon.device, &self.out_names, 190.0) { structural = true; }
                    if ui.selectable_label(mon.muted, "🔇").clicked() { mon.muted = !mon.muted; live_changed = true; if let Some(h) = &self.engine { h.set_monitor_mute(mon.muted); } }
                    if ui.add(egui::Slider::new(&mut mon.volume, 0.0..=1.5).show_value(false)).changed() { live_changed = true; if let Some(h) = &self.engine { h.set_monitor_volume(mon.volume); } }
                    meter(ui, *self.peaks.get("monitor:monitor").unwrap_or(&-90.0), 60.0);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.checkbox(&mut self.autostart, "Start with Windows").changed() {
                        let r = if self.autostart {
                            std::env::current_exe().map(|e| format!("\"{}\"", e.display())).map_err(Into::into).and_then(|c| autostart::enable(&c))
                        } else { autostart::disable() };
                        if let Err(e) = r { self.error = Some(format!("autostart: {e}")); self.autostart = !self.autostart; }
                        self.cfg.autostart = self.autostart; self.save = true;
                    }
                    if ui.button("Restart engine").clicked() { structural = true; }
                });
            });
            if let Some(e) = &self.error { ui.colored_label(Color32::from_rgb(230, 90, 90), e); }
            ui.add_space(8.0);

            egui::ScrollArea::both().show(ui, |ui| {
                // ---- header: outputs
                ui.horizontal(|ui| {
                    ui.add_space(COL_W + 23.0);
                    for mi in 0..self.cfg.mixes.len() {
                        let m = &mut self.cfg.mixes[mi];
                        egui::Frame::new().fill(CELL).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| ui.vertical(|ui| {
                            ui.set_width(COL_W - 16.0);
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(COL_W - 90.0).font(egui::TextStyle::Button));
                                if ui.small_button("FX").clicked() { self.fx_open = Some(Target::Mix(mi)); }
                                if ui.small_button("✕").on_hover_text("Remove output").clicked() { m.id = "\0del".into(); }
                            });
                            ui.horizontal(|ui| {
                                if ui.selectable_label(m.muted, "🔇").clicked() { m.muted = !m.muted; live_changed = true; if let Some(h) = &self.engine { let _ = h.set_mix_mute(&m.id, m.muted); } }
                                if ui.add(egui::Slider::new(&mut m.volume, 0.0..=1.5).show_value(false)).changed() { live_changed = true; if let Some(h) = &self.engine { let _ = h.set_mix_volume(&m.id, m.volume); } }
                            });
                            meter(ui, *self.peaks.get(&format!("mix:{}", m.id)).unwrap_or(&-90.0), COL_W - 16.0);
                            if out_combo(ui, format!("mixdev{mi}"), &mut m.device, &self.out_names, COL_W - 24.0) { structural = true; }
                        }));
                    }
                    if ui.add_sized([44.0, 44.0], egui::Button::new("+").fill(CELL)).on_hover_text("Add output").clicked() {
                        let n = self.cfg.mixes.len() + 1;
                        self.cfg.mixes.push(MixCfg { id: format!("mix{}_{}", n, self.cfg.mixes.len()), name: format!("Output {n}"), device: None, volume: 1.0, muted: false, fx: vec![] });
                        structural = true;
                    }
                });
                ui.add_space(6.0);

                // ---- rows: inputs
                for ci in 0..self.cfg.channels.len() {
                    ui.horizontal(|ui| {
                        let c = &mut self.cfg.channels[ci];
                        egui::Frame::new().fill(if c.muted { CELL_MUTED } else { CELL }).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| ui.vertical(|ui| {
                            ui.set_width(COL_W - 16.0);
                            ui.set_height(ROW_H);
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(COL_W - 90.0).font(egui::TextStyle::Button));
                                if ui.small_button("FX").clicked() { self.fx_open = Some(Target::Channel(ci)); }
                                if ui.small_button("✕").on_hover_text("Remove input").clicked() { c.id = "\0del".into(); }
                            });
                            ui.horizontal(|ui| {
                                if ui.selectable_label(c.muted, "🔇").clicked() { c.muted = !c.muted; live_changed = true; if let Some(h) = &self.engine { let _ = h.set_channel_mute(&c.id, c.muted); } }
                                if ui.add(egui::Slider::new(&mut c.volume, 0.0..=1.5).show_value(false)).changed() { live_changed = true; if let Some(h) = &self.engine { let _ = h.set_channel_volume(&c.id, c.volume); } }
                            });
                            meter(ui, *self.peaks.get(&format!("channel:{}", c.id)).unwrap_or(&-90.0), COL_W - 16.0);
                            if in_combo(ui, format!("chdev{ci}"), &mut c.kind, &mut c.device, &self.in_names, &self.out_names) { structural = true; }
                        }));
                        let (cid, ncol) = (self.cfg.channels[ci].id.clone(), self.cfg.mixes.len());
                        for mi in 0..ncol {
                            let mid = self.cfg.mixes[mi].id.clone();
                            let blocked = self.engine.as_ref().is_some_and(|h| h.route_blocked(&cid, &mid));
                            if let Some(r) = self.cfg.routes.iter_mut().find(|r| r.channel == cid && r.mix == mid) {
                                egui::Frame::new().fill(if blocked { CELL_BLOCKED } else if r.muted { CELL_MUTED } else { CELL }).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                                    ui.set_width(COL_W - 16.0);
                                    ui.set_height(ROW_H + 20.0);
                                    if blocked {
                                        ui.label(RichText::new("⛔ blocked: would feed back\n(this input captures the device this output plays on)").small().weak());
                                    } else {
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                if ui.selectable_label(r.muted, "🔇").clicked() { r.muted = !r.muted; live_changed = true; if let Some(h) = &self.engine { let _ = h.set_route_mute(&cid, &mid, r.muted); } }
                                                if ui.add(egui::Slider::new(&mut r.gain, 0.0..=1.5).show_value(false)).changed() { live_changed = true; if let Some(h) = &self.engine { let _ = h.set_route_gain(&cid, &mid, r.gain); } }
                                            });
                                            ui.label(RichText::new(format!("{:+.1} dB", 20.0 * r.gain.max(1e-4).log10())).small().weak());
                                        });
                                    }
                                });
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
                if ui.add_sized([COL_W, 40.0], egui::Button::new("+  Add input").fill(CELL)).clicked() {
                    let n = self.cfg.channels.len() + 1;
                    self.cfg.channels.push(ChannelCfg { id: format!("ch{}_{}", n, self.cfg.channels.len()), name: format!("Input {n}"), kind: SourceKind::Capture, device: None, volume: 1.0, muted: false, fx: vec![] });
                    structural = true;
                }
            });
        });

        // ---- FX window (live: no engine restart)
        if let Some(t) = self.fx_open {
            let mut open = true;
            let (title, id, fx) = match t {
                Target::Channel(i) if i < self.cfg.channels.len() => (format!("FX: {}", self.cfg.channels[i].name), self.cfg.channels[i].id.clone(), Some(&mut self.cfg.channels[i].fx)),
                Target::Mix(i) if i < self.cfg.mixes.len() => (format!("FX: {}", self.cfg.mixes[i].name), self.cfg.mixes[i].id.clone(), Some(&mut self.cfg.mixes[i].fx)),
                _ => ("FX".into(), String::new(), None),
            };
            if let Some(fx) = fx {
                let kind = kind_of(t);
                let engine = self.engine.as_ref();
                let plugins = &self.plugins;
                let mut err: Option<String> = None;
                egui::Window::new(title).open(&mut open).default_width(380.0).show(&ctx, |ui| {
                    let mut remove = None;
                    for (i, e) in fx.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            let name = match e {
                                FxCfg::Gain { .. } => "Gain".to_string(), FxCfg::Eq { .. } => "EQ".into(), FxCfg::Gate { .. } => "Gate".into(), FxCfg::Compressor { .. } => "Compressor".into(),
                                FxCfg::Vst3 { path, .. } => format!("VST3 · {}", std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy()),
                            };
                            ui.strong(name);
                            if matches!(e, FxCfg::Vst3 { .. }) && ui.small_button("Open editor").clicked() { open_editor = Some((t, i)); }
                            if ui.small_button("remove").clicked() { remove = Some(i); }
                        });
                        let mut ch = false;
                        match e {
                            FxCfg::Gain { db } => { ch |= drag(ui, "dB", db, -60.0..=24.0); }
                            FxCfg::Gate { threshold_db, release_ms } => { ch |= drag(ui, "threshold dB", threshold_db, -90.0..=0.0); ch |= drag(ui, "release ms", release_ms, 10.0..=1000.0); }
                            FxCfg::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => {
                                ch |= drag(ui, "threshold dB", threshold_db, -60.0..=0.0); ch |= drag(ui, "ratio", ratio, 1.0..=20.0);
                                ch |= drag(ui, "attack ms", attack_ms, 0.1..=200.0); ch |= drag(ui, "release ms", release_ms, 10.0..=1000.0); ch |= drag(ui, "makeup dB", makeup_db, 0.0..=24.0);
                            }
                            FxCfg::Eq { bands } => {
                                for (bi, b) in bands.iter_mut().enumerate() {
                                    ui.horizontal(|ui| {
                                        egui::ComboBox::from_id_salt(("band", i, bi)).selected_text(format!("{:?}", b.kind)).width(90.0).show_ui(ui, |ui| {
                                            for k in [BandKind::LowShelf, BandKind::Peak, BandKind::HighShelf, BandKind::HighPass, BandKind::LowPass] { ch |= ui.selectable_value(&mut b.kind, k, format!("{k:?}")).changed(); }
                                        });
                                        ch |= ui.add(egui::DragValue::new(&mut b.freq).range(20.0..=20000.0).suffix(" Hz").speed(5.0)).drag_stopped();
                                        ch |= ui.add(egui::DragValue::new(&mut b.gain_db).range(-18.0..=18.0).suffix(" dB").speed(0.1)).drag_stopped();
                                        ch |= ui.add(egui::DragValue::new(&mut b.q).range(0.2..=10.0).prefix("Q ").speed(0.02)).drag_stopped();
                                    });
                                }
                                if ui.small_button("+ band").clicked() { bands.push(BandCfg { kind: BandKind::Peak, freq: 1000.0, gain_db: 0.0, q: 1.0 }); ch = true; }
                            }
                            FxCfg::Vst3 { .. } => {}
                        }
                        if ch { if let Some(h) = engine { if let Err(x) = h.fx_replace(kind, &id, i, e) { err = Some(x.to_string()); } } live_changed = true; }
                        ui.separator();
                    }
                    if let Some(i) = remove {
                        let gone = fx.remove(i);
                        if let Some(h) = engine { let _ = h.fx_remove(kind, &id, i); }
                        if matches!(gone, FxCfg::Vst3 { .. }) { open_editor = None; }
                        live_changed = true;
                    }
                    let mut add: Option<FxCfg> = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Add:");
                        if ui.button("EQ").clicked() { add = Some(FxCfg::Eq { bands: vec![BandCfg { kind: BandKind::HighPass, freq: 80.0, gain_db: 0.0, q: 0.707 }, BandCfg { kind: BandKind::Peak, freq: 3000.0, gain_db: 3.0, q: 1.0 }] }); }
                        if ui.button("Gate").clicked() { add = Some(FxCfg::Gate { threshold_db: -50.0, release_ms: 150.0 }); }
                        if ui.button("Compressor").clicked() { add = Some(FxCfg::Compressor { threshold_db: -18.0, ratio: 3.0, attack_ms: 10.0, release_ms: 120.0, makeup_db: 3.0 }); }
                        if ui.button("Gain").clicked() { add = Some(FxCfg::Gain { db: 0.0 }); }
                        ui.menu_button("VST3 ▾", |ui| {
                            if plugins.is_empty() { ui.label("no .vst3 found in Common Files\\VST3"); }
                            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                                for p in plugins { if ui.button(&p.name).clicked() { add = Some(FxCfg::Vst3 { path: p.path.to_string_lossy().into_owned(), state: None }); ui.close(); } }
                            });
                        });
                    });
                    if let Some(a) = add {
                        match engine.map(|h| h.fx_add(kind, &id, &a)) { Some(Err(x)) => err = Some(x.to_string()), _ => { fx.push(a); live_changed = true; } }
                    }
                });
                if err.is_some() { self.error = err; }
            }
            if !open { self.fx_open = None; }
        }
        if let Some((t, i)) = open_editor { self.open_editor(t, i); }

        // ---- removals (marked with a sentinel id)
        let had = self.cfg.channels.len() + self.cfg.mixes.len();
        self.cfg.channels.retain(|c| c.id != "\0del");
        self.cfg.mixes.retain(|m| m.id != "\0del");
        if had != self.cfg.channels.len() + self.cfg.mixes.len() { self.fx_open = None; structural = true; }

        if live_changed { self.save = true; }
        if structural || self.restart { self.restart_engine(); }
        else if self.save && !ctx.input(|i| i.pointer.any_down()) { self.save_config(); }

        // an update was installed: relaunch the new build
        let installed = self.upd.lock().unwrap().1.take();
        if installed.is_some() {
            self.save_config();
            if let Some(h) = self.engine.take() { h.stop(); }
            if let Ok(exe) = std::env::current_exe() { let _ = std::process::Command::new(exe).spawn(); }
            std::process::exit(0);
        }
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 580.0]).with_min_inner_size([760.0, 420.0]).with_title("MicLink"),
        ..Default::default()
    };
    eframe::run_native("MicLink", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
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
