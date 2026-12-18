# Existing alternatives and the choice made

Searched August 2026, references refreshed 2026-12-18. All comparisons are
from each project's README/source, not from trying every binary on a pedal.

| Project | Language / UI | Platforms | POD Go | HX / Helix | Notes |
|---|---|---|---|---|---|
| [openpodgo](https://github.com/agarat/openpodgo) (this repo) | Python, PySide6 | Linux | ✅ validated | ❌ | POD Go protocol reference used by the rewrite. |
| [openhx](https://github.com/allansomensi/openhx) | Rust, CLI + iced GUI | Linux, Windows, macOS | ❌ | ✅ (HX Stomp edit; XL/Floor list/select) | MIT. Protocol docs and model catalog reference. |
| [tonepush](https://github.com/crmne/tonepush) | Rust, egui GUI + CLI, `nusb` | Linux, Windows, macOS | ❌ | ✅ six HX/Helix devices | MIT. Most complete HX editor; `hx-proto`/`hx-usb` are vendored here. |
| [fretwire](https://github.com/john-baxter-dev/fretwire) | Rust | Linux | ❌ | ❌ HX/Helix | Linux only. |
| [hxlinux](https://github.com/Scrouik/hxlinux) | Rust + Tauri | Linux | ❌ | ❌ HX Stomp XL | Linux only, single device. |
| [pod-ui](https://github.com/arteme/pod-ui) | Vala/GTK | Linux | ❌ (older POD) | ❌ | Different device generation/protocol. |

## Decision (updated: both families)

- **POD Go**: this repository is the reference; its protocol, editor and
  fixtures are ported into `rust/`.
- **HX / Helix**: TonePush's `hx-proto` and `hx-usb` crates are the best
  maintained multi-OS implementation, so they are vendored under
  `rust/vendor/tonepush/` (MIT) instead of reimplementing the HX wire
  protocol. The app's own layer adds device detection and the shared
  `PresetView` so the CLI and GUI handle both families.
- **HX catalog**: extracted from openhx (MIT), which in turn took model
  ids/names from helix_usb (MIT), embedded as `data/hx_models.json`.
- **UI stack**: egui/eframe kept from the first rewrite; the app is now
  one binary for both families, no Tauri/webview.

No GPL code was copied. All vendored/ported sources are MIT and listed in
`THIRD_PARTY_NOTICES.md`.
