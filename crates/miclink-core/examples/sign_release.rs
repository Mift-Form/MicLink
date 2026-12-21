//! Signs release downloads; installed copies of MicLink only accept updates signed with this key.
//!   sign_release keygen <key file>           create a key, print the public half (goes into update.rs)
//!   sign_release sign <version> <zip>        key in MICLINK_SIGNING_KEY; writes <zip>.sig and checks it
use miclink_core::update;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("keygen") => {
            let path = std::path::Path::new(args.get(2).ok_or_else(|| anyhow::anyhow!("key file path required"))?);
            anyhow::ensure!(!path.exists(), "{} already exists: not overwritten", path.display());
            let mut secret = [0u8; 32];
            getrandom::fill(&mut secret).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
            if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
            std::fs::write(path, hex::encode(secret))?;
            println!("public key: {}", update::public_key_of(&hex::encode(secret))?);
        }
        Some("sign") => {
            let (version, zip) = (args.get(2).ok_or_else(|| anyhow::anyhow!("version required"))?, args.get(3).ok_or_else(|| anyhow::anyhow!("zip path required"))?);
            let key = std::env::var("MICLINK_SIGNING_KEY").ok().filter(|k| !k.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("MICLINK_SIGNING_KEY is empty: add the signing key to the repository secrets"))?;
            let bytes = std::fs::read(zip)?;
            let sig = update::sign(key.trim(), version, &bytes)?;
            // fails if the key is not the one installed copies trust
            update::verify(version, &bytes, &sig)?;
            std::fs::write(format!("{zip}.sig"), sig)?;
            println!("signed {zip} as version {version}");
        }
        _ => anyhow::bail!("use: sign_release keygen <key file> | sign <version> <zip>"),
    }
    Ok(())
}
