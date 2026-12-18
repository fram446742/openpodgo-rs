# OpenPODGo — Rust rewrite (POD Go + HX / Helix)

Cross-platform editor for Line 6 POD Go and the HX / Helix family, for
Linux, Windows and macOS. One Rust core and one `podgo` binary: CLI plus
an `egui` desktop app (default `gui` feature). It talks to the pedals
directly over USB (no POD Go Edit / HX Edit, no libusb), decodes and edits
the active preset, saves to flash and sends MIDI.

The Python implementation in the parent directory is the reference for the
POD Go protocol; HX support uses the vendored MIT-licensed `hx-proto` /
`hx-usb` crates from TonePush. See `PARITY-CONTRACT.md`, `PORTING.md`,
`ALTERNATIVES.md` and `THIRD_PARTY_NOTICES.md`.

## Supported devices

| Family | Product | USB PID | Notes |
|---|---|---|---|
| POD Go | POD Go | `0x4247` | full editor, `.pgp` import/export, footswitch/controller edits |
| HX / Helix | HX Stomp | `0x4246` | full preset list/read/edit/save |
| HX / Helix | HX Stomp XL | `0x4253` | full preset list/read/edit/save |
| HX / Helix | HX Effects | `0x4245` | full preset list/read/edit/save |
| HX / Helix | Helix Floor | `0x4248` | two signal paths, 8 setlists |
| HX / Helix | Helix Rack | `0x4249` | full preset list/read/edit/save |
| HX / Helix | Helix LT | `0x424A` | full preset list/read/edit/save |

HX One and StompStation are not supported (different editors/protocols).
Only one process can hold the vendor USB interface: close HX Edit / the app
before running the CLI, and vice versa.

## Build

```bash
cd rust
cargo build --release -p podgo                      # one binary: CLI + GUI
cargo build --release -p podgo --no-default-features  # CLI only, no eframe
```

The default build is a single `target/release/podgo`; `gui` is an optional
feature (`default = ["gui"]`). Headless builds with `--no-default-features`
drop eframe and `podgo` without arguments prints the CLI help.

Requirements: Rust 1.87+. Linux needs an X11/Wayland session for the GUI;
native file dialogs use `rfd` (xdg-desktop-portal on Linux); no extra native
libraries are needed for USB (`nusb`) or MIDI (`midir`).

## Install udev rule (Linux)

```bash
sudo cp ../99-podgo.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Replug the pedal.

## CLI

```bash
podgo devices                            # attached Line 6 devices + MIDI ports
podgo info                               # identity, firmware, active preset
podgo setlists                           # setlists (e.g. Factory, User or 8 HX banks)
podgo presets --setlist 0                # setlist index, name, factory or user
podgo active
podgo show                               # decoded chain, parameters, snapshots
podgo show --json
podgo show --export preset.pgp           # POD Go only
podgo recall --setlist user 12
podgo snapshot 2
podgo set-param 1 0 0.75                 # slot, param index, value (on/off for bools)
podgo bypass 1 --off
podgo move 1 3
podgo save --setlist user 12 "My Preset"
podgo export preset.pgp                  # POD Go only
podgo import preset.pgp                  # offline validation, POD Go only
podgo import preset.pgp --write --setlist user --slot 12
podgo backup capture ~/podgo-bundle      # POD Go: recall every slot, save .blob + .pgp
podgo backup info ~/podgo-bundle
podgo backup restore ~/podgo-bundle --setlist user --slot 12   # flash write
podgo pgb inspect backup.pgb             # official POD Go Edit .pgb backup
podgo pgb verify backup.pgb              # validate every record
podgo pgb repack backup.pgb --out new.pgb
podgo pgb export-pgp backup.pgb --setlist 0 --slot 0 out.pgp
podgo pgb extract-irs backup.pgb irs/    # float WAV per IR slot
podgo mid recall 12                      # Program Change in active setlist
podgo mid recall-in --setlist user 12    # CC32 + PC
podgo mid snapshot 2
podgo mid fs 3
podgo mid tap
```

Pick a device when several are attached with the global
`--product-id 0x4246` option. `show` prints one line per block with its
slot, model, category and `name=value` parameters; `show --json` carries
the device-neutral `PresetView`. Slots are the numbers `show` prints:
POD Go chain slots (blocks only) and HX flattened slot positions
(including path 2, which starts at position 10).

`set-param` parses the value by the parameter's catalog kind: `on`/`off`
for Bool, integer for selectors, decimal for floats. HX Amp+Cab cab
parameters use `--model-slot 1`.

### HX-only commands

```bash
podgo rename-preset --setlist 0 12 "Lead"
podgo rename-snapshot 1 "Chorus"
podgo set-tempo 120
podgo switches                         # list footswitches and what they control
podgo set-switch-label 1 --label "Lead"
podgo set-switch-color 1 --auto
podgo set-switch-momentary 1 --momentary
podgo ir list
podgo ir export 0 lead.wav             # 48 kHz mono float WAV
podgo ir import 0 lead.wav --name "Lead IR"   # resampled to 48 kHz mono
podgo ir rename 0 "Lead IR"
podgo ir clear 0                       # flash write
podgo backup capture ~/hx-bundle       # read-only full-pedal capture
podgo backup info ~/hx-bundle
podgo backup restore ~/hx-bundle       # flash writes
```

`ir import/clear` and `backup restore` modify flash. `backup capture/info`
and `ir list/export` are read-only.

On POD Go, `backup capture DIR` recalls every stored preset over MIDI (no
flash writes) and saves both a lossless `.blob` (full l6-helix body,
including structural keys and footswitch/controller assignments that
`.pgp` does not represent) and a POD Go Edit `.pgp`, plus
`active-before.pgp`/`.blob` and `manifest.json`; it restores the original
active slot at the end. `backup info DIR` reads the manifest.
`backup restore DIR --setlist NAME --slot N` restores one slot;
`backup restore DIR --all` restores the whole bundle. Both are flash
writes: prefer the stored `.blob` (parsed and checked before writing;
it preserves structural/assignment data that `.pgp` does not carry); if
only `.pgp` is present, the importer borrows missing structural keys
from the active preset body. POD Go `set-param`, chain write (op 21),
save (op 71) and single-slot restore with the Rust `backup restore` CLI
were verified on hardware through both the `.blob` branch and the
`.pgp`+template fallback branch (including the write-session retry after
save). Whole-bundle (`--all`) restore remains untested on hardware.

### POD Go Edit `.pgb` backups

The AF6L container is decoded and re-encoded in `podgo-core/src/pgb.rs`:
header, footer records, zlib payloads, setlists (`LS00`, `LS01`), IR WAVs
(`I000`..`I07F`), globals, `IDGP` metadata and the model metadata archive.
`pgb export-pgp` wraps a preset body as `L6Preset`/version 6, including
`application/appversion/modifieddate`; it imports cleanly in both the Rust
and Python reference parsers.

Validated against 13 official backups: inspect/verify pass, repacking keeps
every decoded record byte-identical, and exported `.pgp` files load with
zero warnings. Official `.pgb` live capture/restore onto a POD Go is still
pending hardware validation; `pgb` operations are offline. The separate
`.blob`/`.pgp` POD Go backup bundle above was validated live.

## GUI

```bash
podgo          # opens the GUI (default build)
podgo gui      # explicit GUI command
```

- **Menus & toolbar:** `File` (Import/Export `.pgp` with native dialogs,
  Save), `Edit` (Copy/Paste preset, Undo/Redo, Bypass & Controllers),
  `Device` (Scan, Reload, Disconnect), plus Scan / device selector /
  Connect, Prev/Next preset, family badge, Reload, Write chain (POD Go),
  Save, snapshots with names and Rename, active setlist/slot, HX Tempo.
- **Presets panel:** setlist selector, Filter, row selection and
  double-click recall; the active preset is highlighted.
- **Signal chain:** category-coloured block cards with on/bypassed state;
  drag a card onto another to reorder (insertion caret shown); double-click
  toggles bypass. HX shows Path 1 / Path 2 and split upper/lower lanes
  separately. Select a block to edit it.
- **Inspector:** Enable toggle, Up/Down, Change model (searchable browser
  filtered by category), Revert model, Clear, parameter controls from the
  official `controls.json` labels (combos for labelled discretes, integer
  sliders, float sliders) with per-parameter Send, Amp+Cab cab parameters,
  and for POD Go: bypass switch assignment with label/LED colour, controller
  min/max/delete, and Input/Output parameters.
- **Bottom bar:** Undo/Redo (POD Go), save setlist/slot/name/Save (Rename
  preset for HX), `.pgp` export/import (works offline for POD Go previews),
  compact status and a Log window.
- **Bypass & Controllers window (Ctrl+B):** overview of POD Go bypass
  assignments and controllers with Select/Clear.
- **Keyboard:** `Ctrl+Z`/`Ctrl+Shift+Z`/`Ctrl+Y` undo/redo, `Ctrl+S` save,
  `Ctrl+C`/`Ctrl+V` copy/paste preset (POD Go), `Ctrl+B` assignments.
- **Snapshot rename:** POD Go edits the local body and sends it with the
  chain blob; HX sends the direct command.

USB runs on a worker thread, so the window never blocks on a bulk
transfer. POD Go also opens the event channel; knob/footswitch changes
reload the view when there are no unsaved local edits. HX uses Reload
(notification bursts are handled inside `hx-usb`).

### Family differences in the GUI

- POD Go: local edit buffer (`PresetEditor`), `.pgp` import/export,
  footswitch/controller editing, Input/Output parameters, live event
  sync. Save sends the pending chain blob first.
- HX / Helix: edits are sent live (per parameter, bypass, model, clear,
  move). Save commits the edit buffer to flash. Rename preset/snapshot,
  tempo, footswitch metadata, IRs and full backup bundles are available
  through the CLI; the HX assignments panel and `.hlx` import/export UI are
  still pending. Amp+Cab model replacement is not offered in the GUI (its
  parameters are editable).

## Tests

```bash
cd rust
cargo test --workspace
cargo clippy -p podgo-core -p podgo --all-targets -- -D warnings
cargo fmt -p podgo-core -p podgo -- --check
cargo check -p podgo --no-default-features
```

Offline only:

- POD Go fixtures in `../tests/fixtures/` (real captures): l6-helix
  decode/rebuild, `.pgp` round-trips, editor mutations, controls labels.
  Firmware 2.50 CabMicIr blocks omit the trailing `IrData` wire parameter;
  both editor ports trim that catalog name when the value count is one less.
  Extra trailing values (e.g. `Param6` on `HD2_ImpulseResponse1024Mono`)
  are preserved in order as `ParamN` instead of being dropped.
- HX: the real HX Stomp `preset.bin` fixture via `hx-proto`, the
  vendored `hx-proto`/`hx-usb` round-trip and replay suites, plus
  `hx_view` projection and catalog checks. New HX CLI commands are
  compile/unit-tested only (no HX hardware in this environment).
- PGB: synthetic AF6L encode/decode/export tests; external validation
  against 13 official `.pgb` files.
- Online/CI matrix: `.github/workflows/rust.yml` covers Linux tests and
  Windows/macOS builds.

Hardware verification is manual; see `PARITY-CONTRACT.md` §Verification
gaps. On a real POD Go (firmware `v2.01-19-g6e98447`, reported as 2.01
though the device stores 2.50-era drifted parameter counts): full
capture/read of all 256 stored presets, MIDI recall, `set-param`, chain
write (op 21), save (op 71) and single-slot restore were exercised on a
scratch preset. HX hardware has not been tested here.

## Credits / license

MIT. HX protocol code and catalog data are ported from MIT projects; see
`THIRD_PARTY_NOTICES.md` and `vendor/tonepush/LICENSE`.
