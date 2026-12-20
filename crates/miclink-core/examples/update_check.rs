//! Dry run of the updater: finds the latest release, downloads + verifies it into a temp dir, never swaps files.
//! Build with MICLINK_VERSION=0.1.0 to pretend to be an old version.
fn main() {
    println!("running as v{}", miclink_core::update::VERSION);
    match miclink_core::update::check() {
        Ok(None) => println!("up to date"),
        Ok(Some(rel)) => {
            println!("newer release v{} ({})", rel.version, rel.zip_url);
            let dir = std::env::temp_dir().join("miclink-update-dryrun");
            match miclink_core::update::stage(&rel, &dir) {
                Ok(files) => {
                    for f in files { println!("verified + extracted: {} ({} bytes)", f.display(), std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0)); }
                }
                Err(e) => println!("stage failed: {e:#}"),
            }
        }
        Err(e) => println!("check failed: {e:#}"),
    }
}
