use clap::{Parser, Subcommand};
use miclink_core::{autostart, config::Config, devices, Engine};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "miclink", version, about = "MicLink: virtual audio mixer (channels x mixes) for Windows")]
struct Cli {
    /// Config file (default: %APPDATA%\MicLink\config.json)
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List audio devices and their formats
    Devices,
    /// Write a starter config for the Elgato Wave:3 (mic -> headphones)
    Init { #[arg(long)] force: bool },
    /// Start the engine and show live meters
    Run {
        /// Stop after N seconds (default: run until Ctrl+C)
        #[arg(long)] seconds: Option<u64>,
        /// No meter output
        #[arg(long)] quiet: bool,
    },
    /// Start with Windows: on | off | status
    Autostart { action: String },
    /// Show or change the Windows default devices: `default get` | `default set out|in "<full device name>"`
    Default { action: String, flow: Option<String>, device: Option<String> },
    /// Virtual cables: `cables list` | `cables add "<name>"` | `cables remove <serial>`
    Cables { action: String, arg: Option<String> },
}

fn main() -> anyhow::Result<()> {
    // the engine starts this program again to run each plugin
    if miclink_core::plugin_window::run_if_helper() { return Ok(()); }
    let cli = Cli::parse();
    let path = cli.config.clone().unwrap_or_else(Config::default_path);
    match cli.cmd {
        Cmd::Devices => {
            for d in devices::list()? {
                let dir = match (d.input, d.output) { (true, true) => "in/out", (true, false) => "in", (false, true) => "out", _ => "-" };
                let def = format!("{}{}", if d.default_in { " [default in]" } else { "" }, if d.default_out { " [default out]" } else { "" });
                println!("{:<6} {}{}", dir, d.name, def);
                if let Some(c) = d.in_cfg { println!("         in : {c}"); }
                if let Some(c) = d.out_cfg { println!("         out: {c}"); }
            }
        }
        Cmd::Init { force } => {
            anyhow::ensure!(force || !path.exists(), "{} already exists (use --force)", path.display());
            Config::wave3_default().save(&path)?;
            println!("wrote {}", path.display());
        }
        Cmd::Run { seconds, quiet } => {
            let cfg = Config::load(&path).map_err(|e| anyhow::anyhow!("cannot load {}: {e} (try `miclink init`)", path.display()))?;
            let h = Engine::start(&cfg)?;
            for f in h.failures.iter().chain(&h.fx_failures) { eprintln!("warning: {f}"); }
            println!("running ({} channels, {} mixes). Ctrl+C to stop.", cfg.channels.len(), cfg.mixes.len());
            let t0 = std::time::Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(500));
                if !quiet {
                    let line: Vec<String> = h.meters().iter().filter(|m| m.kind != "route").map(|m| format!("{}:{} {:>6.1}dB x{}", m.kind, m.id, m.peak_db, m.xruns)).collect();
                    println!("{}", line.join("  |  "));
                }
                if seconds.is_some_and(|s| t0.elapsed().as_secs() >= s) { break; }
            }
            h.stop();
        }
        Cmd::Cables { action, arg } => match action.as_str() {
            "list" => { for c in miclink_core::cables::list()? { println!("{:>3}  {}  {}", c.id, c.serial, c.name); } }
            "add" => { let c = miclink_core::cables::add(&arg.ok_or_else(|| anyhow::anyhow!("name required"))?)?; println!("created {} ({})", c.name, c.serial); }
            "remove" => { miclink_core::cables::remove(&arg.ok_or_else(|| anyhow::anyhow!("serial required"))?)?; println!("removed"); }
            _ => anyhow::bail!("use: cables list | add <name> | remove <serial>"),
        },
        Cmd::Default { action, flow, device } => match action.as_str() {
            "get" => {
                for (label, render) in [("out", true), ("in", false)] {
                    let id = miclink_core::policy::get_default(render);
                    let name = devices::list()?.into_iter().find(|d| Some(&d.id) == id.as_ref()).map(|d| d.name).unwrap_or_default();
                    println!("default {label}: {name}");
                }
            }
            "set" => {
                let render = flow.as_deref() == Some("out");
                anyhow::ensure!(render || flow.as_deref() == Some("in"), "flow must be out or in");
                let dev = devices::find(Some(device.as_deref().ok_or_else(|| anyhow::anyhow!("device name required"))?), render)?;
                miclink_core::policy::set_default(&devices::id_of(&dev))?;
                println!("default {} set to {}", flow.unwrap(), devices::name_of(&dev));
            }
            "save" => {
                let p = std::path::PathBuf::from(flow.ok_or_else(|| anyhow::anyhow!("path required"))?);
                std::fs::write(&p, serde_json::to_string_pretty(&miclink_core::policy::save_defaults())?)?;
                println!("saved defaults to {}", p.display());
            }
            "restore" => {
                let p = flow.ok_or_else(|| anyhow::anyhow!("path required"))?;
                let d: miclink_core::policy::Defaults = serde_json::from_str(&std::fs::read_to_string(p)?)?;
                println!("restored {} default(s)", miclink_core::policy::restore_defaults(&d)?);
            }
            _ => anyhow::bail!("use: default get | default set out|in <device> | default save <file> | default restore <file>"),
        },
        Cmd::Autostart { action } => match action.as_str() {
            "on" => {
                let exe = std::env::current_exe()?;
                autostart::enable(&format!("\"{}\" run --quiet", exe.display()))?;
                println!("autostart enabled");
            }
            "off" => { autostart::disable()?; println!("autostart disabled"); }
            "status" => println!("autostart: {}", if autostart::is_enabled() { "on" } else { "off" }),
            _ => anyhow::bail!("use: on | off | status"),
        },
    }
    Ok(())
}
