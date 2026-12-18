# PORTING.md — Python/POD Go and HX references → Rust

Reviewer-facing notes for `rust/`. The behaviour contract is
`PARITY-CONTRACT.md`.

## Correspondence — POD Go

| Python | Rust |
|---|---|
| `src/openpodgo/usb_transport.py` | `crates/podgo-core/src/usb.rs` (`nusb`) |
| `src/openpodgo/packets.py` | `crates/podgo-core/src/packets.rs` |
| `src/openpodgo/session.py` | `crates/podgo-core/src/session.rs` |
| `src/openpodgo/preset.py` | `crates/podgo-core/src/preset.rs` |
| `src/openpodgo/l6helix.py` | `crates/podgo-core/src/l6helix.rs` |
| `src/openpodgo/editor.py` | `crates/podgo-core/src/editor.rs` |
| `src/openpodgo/catalog.py` + `data/*.json` | `crates/podgo-core/src/catalog.rs` + `data/` |
| `src/openpodgo/device.py` | `crates/podgo-core/src/device.rs` |
| `src/openpodgo/midi.py` | `crates/podgo-core/src/midi.rs` (`midir`) |
 | `src/openpodgo/ui/` | `crates/podgo/src/gui/` (egui) |
 | `tools/*.py` | `crates/podgo/src/cli.rs` |
 | `src/openpodgo/pgb.py` | `crates/podgo-core/src/pgb.rs` (reader + AF6L writer) |
 | IR WAV interchange | `crates/podgo-core/src/wav.rs` + `hx-usb::ir::prepare` |

## Correspondence — HX / Helix

| Reference | Local |
|---|---|
| TonePush `crates/hx-proto` | `vendor/tonepush/crates/hx-proto` (vendored, MIT, v0.13.0) |
| TonePush `crates/hx-usb` | `vendor/tonepush/crates/hx-usb` (vendored, MIT, v0.13.0) |
| openhx `blocks/catalog.rs` (from helix_usb) | `crates/podgo-core/data/hx_models.json` + `hx_catalog.rs` (MIT, attributed) |
| openhx device profiles (HX Stomp/XL/Helix Floor) | `hx_proto::profile_for` in vendored crate (six HX devices) |
| new app layer | `hx.rs` (wrapper), `line6.rs` (detection), `view.rs` (`hx_view`) |
| GUI (POD Go only reference) | same GUI renderer in `crates/podgo/src/gui/` via shared `PresetView` |

## Intended divergences

- **POD Go MessagePack codec is local** (`value.rs`) instead of `rmpv`:
  raw strings and f32 survive exactly as the wire/offset table needs.
- **USB via `nusb`** (POD Go and HX) instead of `pyusb`/rusb; no libusb.
- **MIDI via `midir`** instead of `amidi -S`.
- **GUI is egui** with a shared device-neutral view; POD Go keeps the
  local `PresetEditor` for `.pgp`, footswitch/controller and I/O features.
- **HX registry**: `list_attached` reports the six HX product IDs plus
  POD Go (`0x4247`); `--product-id` selects one when several are attached.
- **HX typed parameter writes**: the wrapper sends key `26` = model slot
  (0 primary, 1 cab), key `28` = index, key `119` = typed value (Bool,
  Int or F32). `hx-usb::Session::set_param` is the primary-model case; the
  wrapper's direct request also covers paired cab params.
- **HX structure edits** (`set_model`, `clear_block`, `move_block`) run
  live; `move_block` mutates a freshly read `hx_proto::Preset` and commits
  via `write_preset` (which verifies the write landed).
- **POD Go save from the GUI** sends the pending chain blob before the
  save command, so Save no longer requires a separate Write chain click.
- **Offline `.pgp` preview** is allowed in the GUI (Import works without a
  pedal; Send/Save report not connected).
 - **Single binary**: `podgo` is both CLI and GUI. `gui` is a default Cargo
   feature; `podgo`/`podgo gui` open the GUI, `podgo <command>` runs the CLI,
   and `--no-default-features` builds a CLI-only binary. `devices` replaces
   the old `probe` command name so it reads naturally for both families.
 - **Offline PGB support**: `PgbFile` stores decoded records and re-encodes
   header/footer/zlib level 9. Tags are 4CCs stored little-endian (`IDGP`,
   `CSED`, `MNLS`, `BOLG`, `SDMU`, `LS00`/`LS01`, `I000`..`I07F`).
 - **Native dialogs via `rfd`** (optional with `gui`) for File→Import/Export;
   the bottom bar keeps path-based import/export for offline scripting.
 - **Local GUI workflow**: drag/drop reorder, Ctrl+Z/Y/S/C/V/B shortcuts,
   snapshot rename, copy/paste edit buffer, revert-model action, and
   offline-safe blob sends (no worker write until connected).

## Quirks kept intact

- POD Go `set_param` writes the parameter index in key 28, not 26.
- POD Go chain writes use op 21 with the full l6-helix blob and a fresh
  write handshake.
- POD Go save sends the name with a trailing NUL.
- POD Go preset slots are stream positions; `index` is the stable device
  id. HX entries use slot = index, since the device order is authoritative.
- Snapshots/controller values use `controller number - 1` and `64` for an
  empty slot.
- POD Go object 14 edited detection stays conservative `false`.

## Verification run

```bash
cd rust
cargo test --workspace
cargo clippy -p podgo-core -p podgo --all-targets -- -D warnings
cargo fmt -p podgo-core -p podgo -- --check
cargo check -p podgo --no-default-features
cargo build -p podgo
```

```bash
python -m pytest          # source POD Go suite still green
./rust/target/debug/podgo import tests/fixtures/spec02_a.pgp
```

Offline GUI: run under Xvfb, import a `.pgp`, inspect the rendered chain
and inspector.

## Follow-ups (not part of the port)

- Expose HX `.hlx` JSON import/export, add-block, rename, snapshot
  rename/colour, footswitch/controller/IR/backup UI; the vendored
  `hx-usb` crate already implements many of them.
- Expose HX model pairing (`set_model_pair`) using a compatible cab list
  (`hx-catalog`/HX Edit resources).
- Confirm POD Go object-14 checksum and looper `.pgp` representation.
- Hardware pass for both families and Windows/macOS builds.
