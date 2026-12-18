# Third-party notices

This repository is MIT-licensed (see `../LICENSE`). The Rust tree also
contains or derives data from the following MIT-licensed projects; their
copyright notices are retained here.

## TonePush — vendored `hx-proto` and `hx-usb`

- Project: https://github.com/crmne/tonepush (v0.13.0, cloned 2026-12-18)
- Copyright (c) 2026 Carmine Paolino
- License: MIT (full text in `vendor/tonepush/LICENSE`)
- Files: `vendor/tonepush/crates/hx-proto/**`, `vendor/tonepush/crates/hx-usb/**`
- Used for the HX / Helix USB protocol codec, session, transport and
  editing commands. Their own tests and fixtures are vendored too.

## openhx / helix_usb — HX model catalog data

- openhx: https://github.com/allansomensi/openhx (MIT, Copyright (c) 2026
  Allan Somensi) — `crates/core/src/blocks/catalog.rs`
- helix_usb: https://github.com/kempline/helix_usb (MIT, Copyright (c)
  2021 Heiko Sparenberg) — model IDs and names used by openhx's table
- Derived file: `crates/podgo-core/data/hx_models.json` (model names,
  categories, parameter definitions extracted from openhx's table)

MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 SOFTWARE.

## Cargo dependencies

All crates are used under their own licenses from crates.io (MIT/Apache-2.0),
including `nusb`, `midir`, `egui`/`eframe`, `clap`, `serde`, `flate2`, `rfd`,
`anyhow`, `thiserror`, `log`, `env_logger`. No vendored source from these
crates is committed beyond `rust/vendor/tonepush/`.
