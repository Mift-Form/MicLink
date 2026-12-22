//! MicLink core: virtual-mixer audio engine (input channels x output mixes).
pub mod autostart;
pub mod cables;
pub mod config;
pub mod devices;
pub mod dsp;
pub mod engine;
pub mod policy;
pub mod plugin;
mod plugin_proc;
pub mod logfile;
pub mod plugin_window;
pub mod quiet;
pub mod resample;
pub mod router;
pub mod soundboard;
pub mod update;
pub mod vst2;
pub mod vst3;

pub use config::Config;
pub use engine::{Engine, EngineHandle};
