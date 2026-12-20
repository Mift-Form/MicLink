use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub input: bool,
    pub output: bool,
    pub default_in: bool,
    pub default_out: bool,
    pub in_cfg: Option<String>,
    pub out_cfg: Option<String>,
}

pub fn name_of(d: &cpal::Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "?".into())
}
pub fn id_of(d: &cpal::Device) -> String {
    d.id().map(|x| x.to_string()).unwrap_or_default()
}

pub fn list() -> anyhow::Result<Vec<DeviceInfo>> {
    let host = cpal::default_host();
    let din = host.default_input_device().map(|d| id_of(&d));
    let dout = host.default_output_device().map(|d| id_of(&d));
    let mut v = vec![];
    for d in host.devices()? {
        let id = id_of(&d);
        let fmt = |c: cpal::SupportedStreamConfig| format!("{}ch {}Hz {:?}", c.channels(), c.sample_rate(), c.sample_format());
        v.push(DeviceInfo {
            name: name_of(&d),
            input: d.supports_input(),
            output: d.supports_output(),
            default_in: din.as_deref() == Some(&id),
            default_out: dout.as_deref() == Some(&id),
            in_cfg: d.default_input_config().ok().map(fmt),
            out_cfg: d.default_output_config().ok().map(fmt),
            id,
        });
    }
    Ok(v)
}

/// Find a device by exact id, exact name, or case-insensitive name substring. `want_output` selects
/// render vs capture endpoints. `None` pattern -> system default.
pub fn find(pattern: Option<&str>, want_output: bool) -> anyhow::Result<cpal::Device> {
    let host = cpal::default_host();
    let Some(pat) = pattern else {
        return (if want_output { host.default_output_device() } else { host.default_input_device() })
            .ok_or_else(|| anyhow::anyhow!("no default {} device", if want_output { "output" } else { "input" }));
    };
    let lower = pat.to_lowercase();
    let cands: Vec<cpal::Device> = host
        .devices()?
        .filter(|d| if want_output { d.supports_output() } else { d.supports_input() })
        .collect();
    let best = cands.iter().find(|d| id_of(d) == pat)
        .or_else(|| cands.iter().find(|d| name_of(d).eq_ignore_ascii_case(pat)))
        .or_else(|| cands.iter().find(|d| name_of(d).to_lowercase().contains(&lower)));
    best.cloned().ok_or_else(|| {
        let names: Vec<_> = cands.iter().map(name_of).collect();
        anyhow::anyhow!("no {} device matches '{pat}'. Available: {names:?}", if want_output { "output" } else { "input" })
    })
}
