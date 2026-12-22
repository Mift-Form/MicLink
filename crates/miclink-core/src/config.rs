use crate::plugin::Format;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where a channel gets its audio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// A capture endpoint (microphone, line in, virtual cable output).
    #[default]
    Capture,
    /// WASAPI loopback of a render endpoint (captures everything played on it).
    Loopback,
}

/// A virtual cable (Virtual Cables service) that carries a category channel or an output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CableRef {
    pub serial: String,
    /// The cable's own name in the service, always "MicLink ...". Windows shows the name of the channel instead.
    pub name: String,
    /// Ids of its playback and recording devices in Windows. Their names change with the channel, the ids do not.
    #[serde(default)] pub play: Option<String>,
    #[serde(default)] pub rec: Option<String>,
}

/// An application routed into a category channel, identified by its executable name (e.g. `chrome.exe`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRef { pub exe: String, pub name: String, /// Full path of the executable (for its icon); filled when the app is added.
    #[serde(default)] pub path: Option<String> }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChannelCfg {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: SourceKind,
    /// Case-insensitive device name substring (or exact device id). `None` = system default.
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default = "one")]
    pub volume: f32,
    #[serde(default)]
    pub muted: bool,
    /// Category channel: the cable that carries it (created on demand, removed with the channel).
    #[serde(default)]
    pub cable: Option<CableRef>,
    /// Apps whose audio is sent into the cable.
    #[serde(default)]
    pub apps: Vec<AppRef>,
    /// Cable still being created: shown right away, not opened by the engine yet. Not saved.
    #[serde(skip)]
    pub pending: bool,
    #[serde(default)]
    pub fx: Vec<FxCfg>,
    /// Per-effect on/off (missing entries = on).
    #[serde(default)]
    pub fx_on: Vec<bool>,
    /// Colour of the channel, fixed once channels are reordered so that it moves with its channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue: Option<u8>,
    /// Carries the sounds of the soundboard instead of a device.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub soundboard: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MixCfg {
    pub id: String,
    pub name: String,
    /// Output device name substring / id. `None` = system default output.
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default = "one")]
    pub volume: f32,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub fx: Vec<FxCfg>,
    #[serde(default)]
    pub fx_on: Vec<bool>,
    /// Output category: a cable whose playback side this mix plays on (apps like OBS record from its recording side).
    #[serde(default)]
    pub cable: Option<CableRef>,
    #[serde(skip)]
    pub pending: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RouteCfg {
    pub channel: String,
    pub mix: String,
    #[serde(default = "one")]
    pub gain: f32,
    #[serde(default)]
    pub muted: bool,
    /// Whether this crosspoint is switched on. `None` (old configs) = on if the gain is above zero.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Effects applied to this crosspoint only (after the channel, before the mix).
    #[serde(default)]
    pub fx: Vec<FxCfg>,
    #[serde(default)]
    pub fx_on: Vec<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BandKind {
    Peak,
    LowShelf,
    HighShelf,
    HighPass,
    LowPass,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BandCfg {
    pub kind: BandKind,
    pub freq: f32,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default = "default_q")]
    pub q: f32,
}

/// An effect in a chain.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FxCfg {
    Gain { db: f32 },
    Eq { bands: Vec<BandCfg> },
    Gate { threshold_db: f32, #[serde(default = "d_gate_release")] release_ms: f32 },
    Compressor {
        threshold_db: f32,
        ratio: f32,
        #[serde(default = "d_attack")]
        attack_ms: f32,
        #[serde(default = "d_release")]
        release_ms: f32,
        #[serde(default)]
        makeup_db: f32,
    },
    /// VST3 plugin (path to the .vst3 bundle). `state` = base64 plugin state, filled when saving.
    Vst3 { path: String, #[serde(default)] state: Option<String> },
    /// VST2 plugin (path to the 64-bit .dll).
    Vst2 { path: String, #[serde(default)] state: Option<String> },
}

impl FxCfg {
    pub fn plugin(format: Format, path: String) -> Self { match format { Format::Vst3 => FxCfg::Vst3 { path, state: None }, Format::Vst2 => FxCfg::Vst2 { path, state: None } } }
    /// Format, path and saved state (base64) if this effect is a plugin.
    pub fn as_plugin(&self) -> Option<(Format, &str, &Option<String>)> {
        match self { FxCfg::Vst3 { path, state } => Some((Format::Vst3, path, state)), FxCfg::Vst2 { path, state } => Some((Format::Vst2, path, state)), _ => None }
    }
    pub fn plugin_state_mut(&mut self) -> Option<&mut Option<String>> { match self { FxCfg::Vst3 { state, .. } | FxCfg::Vst2 { state, .. } => Some(state), _ => None } }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub channels: Vec<ChannelCfg>,
    #[serde(default)]
    pub mixes: Vec<MixCfg>,
    #[serde(default)]
    pub routes: Vec<RouteCfg>,
    #[serde(default)]
    pub monitor: Option<MonitorCfg>,
    /// Check GitHub releases and update MicLink by itself.
    #[serde(default = "yes")]
    pub auto_update: bool,
    /// Extra folders to look for VST2 plugins in (they have no single standard place).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vst2_dirs: Vec<PathBuf>,
}

fn one() -> f32 { 1.0 }
fn yes() -> bool { true }
fn default_q() -> f32 { 0.707 }
fn d_attack() -> f32 { 10.0 }
fn d_release() -> f32 { 120.0 }
fn d_gate_release() -> f32 { 150.0 }

impl ChannelCfg {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        ChannelCfg { id: id.into(), name: name.into(), kind: SourceKind::Capture, device: None, volume: 1.0, muted: false, fx: vec![], fx_on: vec![], cable: None, apps: vec![], pending: false, hue: None, soundboard: false }
    }
    /// The channel of the soundboard. It names a device that does not exist: older versions leave it out, where without
    /// one they would open the default microphone.
    pub fn soundboard() -> Self { ChannelCfg { soundboard: true, device: Some("MicLink Soundboard".into()), ..ChannelCfg::new("soundboard", "Soundboard") } }
}

impl MixCfg {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        MixCfg { id: id.into(), name: name.into(), device: None, volume: 1.0, muted: false, fx: vec![], fx_on: vec![], cable: None, pending: false }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        if let Some(p) = std::env::var_os("MICLINK_CONFIG") { return PathBuf::from(p); }
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        base.join("MicLink").join("config.json")
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        take_full_chains(&mut json);
        let cfg: Config = serde_json::from_value(json)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
        // write a new file, then swap it in: a crash or power cut midway must never leave a truncated setup behind
        let tmp = path.with_extension("json.tmp");
        { use std::io::Write; let mut f = std::fs::File::create(&tmp)?; let mut json = serde_json::to_value(self)?; hide_new_effects(&mut json); f.write_all(serde_json::to_string_pretty(&json)?.as_bytes())?; f.sync_all()?; }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        let mut seen = std::collections::HashSet::new();
        for c in &self.channels {
            anyhow::ensure!(seen.insert(format!("c:{}", c.id)), "duplicate channel id '{}'", c.id);
        }
        for m in &self.mixes {
            anyhow::ensure!(seen.insert(format!("m:{}", m.id)), "duplicate mix id '{}'", m.id);
        }
        for r in &self.routes {
            anyhow::ensure!(self.channels.iter().any(|c| c.id == r.channel), "route references unknown channel '{}'", r.channel);
            anyhow::ensure!(self.mixes.iter().any(|m| m.id == r.mix), "route references unknown mix '{}'", r.mix);
        }
        Ok(())
    }

    /// Colour number of each channel: the stored one, or else the lowest one not taken.
    pub fn channel_hues(&self) -> Vec<u8> {
        let mut used: Vec<u8> = self.channels.iter().filter_map(|c| c.hue).collect();
        self.channels.iter().map(|c| c.hue.unwrap_or_else(|| {
            let h = (0..=u8::MAX).find(|h| !used.contains(h)).unwrap_or(0);
            used.push(h);
            h
        })).collect()
    }

    /// Move a channel to another row; it keeps its colour, and so do the others.
    pub fn move_channel(&mut self, from: usize, to: usize) {
        if from == to || from >= self.channels.len() || to >= self.channels.len() { return; }
        for (i, h) in self.channel_hues().into_iter().enumerate() { self.channels[i].hue = Some(h); }
        let c = self.channels.remove(from);
        self.channels.insert(to, c);
    }

    /// Move an output to another column.
    pub fn move_mix(&mut self, from: usize, to: usize) {
        if from == to || from >= self.mixes.len() || to >= self.mixes.len() { return; }
        let m = self.mixes.remove(from);
        self.mixes.insert(to, m);
    }

    /// Starter config for the Elgato Wave:3: mic -> headphones monitoring.
    pub fn wave3_default() -> Self {
        Config {
            autostart: false,
            monitor: None,
            auto_update: true,
            vst2_dirs: vec![],
            channels: vec![ChannelCfg { kind: SourceKind::Capture, device: Some("Mic In (Elgato Wave:3)".into()), ..ChannelCfg::new("mic", "Wave:3 Mic") }],
            mixes: vec![MixCfg { device: Some("Headphones (Elgato Wave:3)".into()), ..MixCfg::new("monitor", "Headphones") }],
            routes: vec![RouteCfg { channel: "mic".into(), mix: "monitor".into(), gain: 1.0, muted: false, enabled: Some(true), fx: vec![], fx_on: vec![] }],
        }
    }
}

/// Every object holding an effect chain: channels, outputs and crosspoints.
fn strips(json: &mut serde_json::Value) -> impl Iterator<Item = &mut serde_json::Map<String, serde_json::Value>> {
    json.as_object_mut().into_iter().flat_map(|o| o.iter_mut()).filter(|(k, _)| matches!(k.as_str(), "channels" | "mixes" | "routes"))
        .filter_map(|(_, v)| v.as_array_mut()).flatten().filter_map(|s| s.as_object_mut())
}

/// MicLink 0.2.x rejects the whole file (and starts over) if it meets an effect type it does not know. So a chain with
/// VST2 plugins is written twice: `fx` with what old versions understand, `fx_full` with everything.
fn hide_new_effects(json: &mut serde_json::Value) {
    for s in strips(json) {
        let Some(full) = s.get("fx").and_then(|f| f.as_array()).cloned() else { continue };
        let known: Vec<_> = full.iter().filter(|f| f["type"] != "vst2").cloned().collect();
        if known.len() != full.len() { s.insert("fx".into(), known.into()); s.insert("fx_full".into(), full.into()); }
    }
}

fn take_full_chains(json: &mut serde_json::Value) {
    for s in strips(json) { if let Some(full) = s.remove("fx_full") { s.insert("fx".into(), full); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_validate() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.json");
        let c = Config::wave3_default();
        c.save(&p).unwrap();
        let l = Config::load(&p).unwrap();
        assert_eq!(l.routes.len(), 1);
    }
    #[test]
    fn vst2_is_hidden_from_old_versions_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.json");
        let mut c = Config::wave3_default();
        c.channels[0].fx = vec![FxCfg::Gain { db: 1.0 }, FxCfg::plugin(Format::Vst2, "x.dll".into()), FxCfg::Gain { db: 2.0 }];
        c.channels[0].fx_on = vec![true, false, true];
        c.save(&p).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(raw["channels"][0]["fx"].as_array().unwrap().len(), 2);
        assert!(raw["channels"][0]["fx"].to_string().find("vst2").is_none());
        let back = Config::load(&p).unwrap();
        assert!(matches!(back.channels[0].fx[1], FxCfg::Vst2 { .. }) && back.channels[0].fx.len() == 3);
        assert_eq!(back.channels[0].fx_on, vec![true, false, true]);
    }

    #[test]
    fn moved_channels_keep_their_colour() {
        let mut c = Config::wave3_default();
        c.channels = ["a", "b", "c"].iter().map(|x| ChannelCfg::new(*x, *x)).collect();
        c.move_channel(0, 2);
        let now: Vec<_> = c.channels.iter().map(|x| x.id.as_str()).zip(c.channel_hues()).collect();
        assert_eq!(now, [("b", 1), ("c", 2), ("a", 0)]);
        c.channels.remove(0);
        c.channels.push(ChannelCfg::new("d", "d"));
        assert_eq!(c.channel_hues(), [2, 0, 1], "a new channel takes a free colour");
        c.move_channel(5, 0);
        assert_eq!(c.channels.len(), 3);
    }

    #[test]
    fn rejects_bad_route() {
        let mut c = Config::wave3_default();
        c.routes[0].mix = "nope".into();
        assert!(c.validate().is_err());
    }
}

/// "Listening to <mix> on <device>": a dedicated headphone/monitor output that can follow any mix.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MonitorCfg {
    #[serde(default)]
    pub device: Option<String>,
    /// Mix id being listened to (`None` = silence).
    #[serde(default)]
    pub mix: Option<String>,
    #[serde(default = "one")]
    pub volume: f32,
    #[serde(default)]
    pub muted: bool,
}
