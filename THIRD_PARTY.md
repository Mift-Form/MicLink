# Third-party software

The installer bundles, unmodified:

- **usbip-win2** (USBip driver and tools), BSD-2-Clause: https://github.com/vadimgrn/usbip-win2
- **Virtual Cables**, MIT: https://github.com/Tom56785/virtual-cables

Built into MicLink, unmodified:

- **Symphonia** 0.6.1 (reads the audio files of the Soundboard), Mozilla Public License 2.0. Its source code is at
  https://github.com/pdeljanov/Symphonia and https://crates.io/crates/symphonia/0.6.1, the license in `licenses/MPL-2.0.txt`.
- **vst3-host**, MIT, **egui**, MIT or Apache-2.0, **cpal**, Apache-2.0, and the other Rust crates listed in `Cargo.lock`,
  each under its own license.

The installer puts the license texts under `licenses\` next to MicLink.
