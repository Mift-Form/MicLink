# MicLink

A virtual audio mixer for Windows, written in Rust: inputs in the rows, outputs in the columns, and at every
crossing its own volume, mute and effects. Built around the **Elgato Wave:3**, works with any audio device.

## What it does

- **Mixer**: any number of inputs and outputs. Inputs are microphones or categories (Music, Games, Browser...):
  put an app in a category and Windows sends its sound there by itself. Everything lights up in green with the sound.
- **Virtual cables**, made when you add a category or a virtual output and removed with it. They carry the name you
  give them, `<name> (MicLink)`, and follow it when you rename. Pick a virtual output as the microphone in Discord or OBS.
- **Audio Flow**: the whole setup drawn as a map, from the apps to the devices. Click a box to follow its sound.
- **Soundboard**: a page of sounds with an emoji or a picture each, categories, trimming, fades, volume, four ways of
  playing, and keyboard shortcuts that also work in other apps and while the window is closed. It has a channel of its own in the mixer,
  without a virtual cable. MP3, WAV, OGG Vorbis, FLAC, M4A/AAC and AIFF.
- **Effects** on every input, output and crossing: EQ, gate, compressor, gain, and your own **VST3** and **VST2**
  plugins, each in a process of its own so that a plugin that crashes does not take the mixer down.
- Closing the window keeps MicLink running next to the clock. Right-click the icon to quit.
- Starts with Windows (optional), and updates itself.

## Install

Take `MicLink-Setup-<version>.exe` from [Releases](https://github.com/Mift-Form/MicLink/releases). It also installs,
unless you untick it, what virtual cables need: the Microsoft-signed [USBip](https://github.com/vadimgrn/usbip-win2)
driver and the [Virtual Cables](https://github.com/Tom56785/virtual-cables) service.

Settings are in `%APPDATA%\MicLink\config.json`, the sounds in the `sounds` folder next to it, and what went wrong in `logs\miclink.log`.

## Build

```
cargo build --release              # target\release\miclink-app.exe and miclink.exe
cargo test --release --workspace
installer\build.ps1                # installer\output, needs Inno Setup 6
```

`miclink-app --tray` starts next to the clock, `miclink-app --quit` closes the copy that is running.
`miclink.exe` is the command line: `devices`, `init`, `run`, `autostart on|off|status`, `default`, `cables list|add|remove`.
Setups to try are in `examples/`.

## Updates

MicLink checks the GitHub releases at start and every 6 hours. It downloads the portable zip and installs it only if it is
signed with the MicLink release key (Ed25519, over the version and the SHA-256 of the file). No admin rights needed.
To publish one: GitHub > Actions > **Release** > *Run workflow*, with the key saved as the `MICLINK_SIGNING_KEY` secret.

## License

MIT. Software by others: see [THIRD_PARTY.md](THIRD_PARTY.md).
