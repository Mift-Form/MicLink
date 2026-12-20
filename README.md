# MicLink

Virtual audio mixer for Windows, written in Rust. Model: **input channels × output mixes**, a crosspoint
(gain + mute) at every intersection, effect chains on every channel and every mix. Built primarily for the
**Elgato Wave:3**, but works with any WASAPI device.

## Status (engine phase)

| Feature | State |
|---|---|
| Device enumeration (WASAPI) | done |
| N channels × M mixes, per-crosspoint gain/mute, channel & mix faders | done, live-controllable |
| Capture and loopback sources | done |
| Mixed device clocks (drift-compensating resampler) | done |
| Built-in FX: EQ (peak/shelf/HP/LP), gate, compressor, gain | done, unit-tested |
| Standalone GUI (`miclink-app`): matrix mixer wired to the engine, live meters, FX editor | done (preview look) |
| Config file + start with Windows (`HKCU\...\Run`) | done |
| VST3 hosting (via `vst3-host`): load, process, save/restore state, native editor window, live add/remove (no restart) | done; tested with the Elgato EQ, editor window not yet verified |
| Monitor ("Listening to <mix> on <device>") | done |
| Feedback guard (loopback of a device never feeds a mix playing on it) | done |
| VST2, per-app routing, own virtual-audio driver, Wave:3 HID (hardware knob/mute) | later |

Channels like "Music/Game/Browser" need *virtual devices*; those can't be created from user mode.
Until MicLink ships its own driver, use any virtual cable as a capture source.

## Use

```
cargo build --release
miclink devices                       # list devices
miclink init                          # write %APPDATA%\MicLink\config.json (Wave:3 mic -> headphones)
miclink run                           # start engine, live peak meters
miclink autostart on|off|status
miclink -c examples\loopback-two-mixes.json run --seconds 10
```

Config: see `examples/`. Device = case-insensitive name substring (or exact id); omit for the system default.

## Installer (with virtual audio cables)

`installer\build.ps1` builds `installer\output\MicLink-Setup-<version>.exe` (needs Rust and Inno Setup 6).
It bundles MicLink plus, as an optional task, the virtual cables:

- [USBip (usbip-win2)](https://github.com/vadimgrn/usbip-win2), BSD-2-Clause, Microsoft-signed driver, installed silently
- [Virtual Cables](https://github.com/Tom56785/virtual-cables), MIT, set up as a Windows service with six cables:
  MicLink Music / Game / Browser / Voice Chat / Stream Mix / Record Mix

Both packages are pinned by version and SHA-256 in `build.ps1`; their licenses are installed under `licenses\`.
Each cable shows up as a normal playback + recording device: use the recording side as a MicLink input
and the playback side as a MicLink output.

## Updates

MicLink checks the public GitHub releases at start and every 6 hours, downloads the portable zip, verifies its
SHA-256 against the digest GitHub publishes for the release asset, swaps its own files and restarts. No admin
rights and no button. To publish an update: GitHub > Actions > **Release** > *Run workflow* (or push a `v*` tag).
