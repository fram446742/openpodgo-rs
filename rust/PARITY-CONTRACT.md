# Parity contract — Rust rewrite (POD Go + HX / Helix)

This file is the definition of done for the Rust port in `rust/`. POD Go
parity is measured against the Python implementation in the parent tree.
HX / Helix support is a new family in this app, backed by the MIT
`hx-proto` / `hx-usb` crates from TonePush (v0.13.0); its protocol
behaviour is inherited from that library, not re-derived here.

## 1. Units of parity

### POD Go (reference: `src/openpodgo/`)

- **Preset codec**: `l6helix` container parse/build, decoded chain,
  blocks, parameters, snapshots, metadata for `tests/fixtures/`
  (`spec02_knob.bin`, `spec02_preset2.bin`, `spec02_obj22_blob.bin`).
- **Editor**: in-memory mutations (`set_param`, `set_bypass`, `move_block`,
  `swap_model`, snapshot rename, I/O parameters, footswitch assignments,
  controller min/max) and `.pgp` import/export (`spec02_a.pgp`,
  `spec02_preset2.pgp`).
- **Wire bytes**: handshake, preset stream, chunk requests, write
  channel, event channel, vendor opens.
- **Backups**: official `.pgb` AF6L decode/re-encode, metadata
  inspection, IR extraction, per-preset `.pgp` export.
- **GUI**: feature coverage, not widget parity: chain/params/I/O/
  snapshots/footswitch/controller/save/pgp, official control labels,
  drag/drop, shortcuts, native dialogs, Bypass & Controllers overview,
  copy/paste, revert model.

### HX / Helix (reference: vendored TonePush crates)

- **Session + codec**: vendored `hx-proto`/`hx-usb` with their round-trip
  and replay test suites (real HX Stomp capture `preset.bin` and
  protocol transcripts).
- **App wrapper** (`podgo-core/src/hx.rs`, `line6.rs`, `view.rs`): device
  detection for the six supported HX USB product IDs, setlists/preset
  list, active info, read active preset, view projection into the shared
  `PresetView`, typed parameter send, bypass, model change, clear, move,
  snapshot, save, recall, catalog lookup, preset/snapshot rename, tempo,
  switch metadata, IR list/read/prepare/upload/clear/rename, full backup
  bundle capture/restore.
- **CLI**: POD Go-common commands plus HX-only rename/switch/IR/backup
  commands and WAV interchange.
- **GUI**: same renderer as POD Go for chain/params/snapshots; POD Go-only
  panels are hidden for HX. HX rename preset/snapshot and tempo dialogs.

## 2. Acceptable differences

- Log wording, thread timing, GUI layout/theme.
- JSON key order/formatting; PGB zlib bytes from `flate2` may differ in
  length from Python's zlib while decoding to identical records.
- Verbose debug representations.
- POD Go's object-14 "edited" detection stays conservative `false`
  (formula unconfirmed in the source).
- HX uses TonePush's protocol API; its error wording and internal
  bookkeeping are not mirrored in a separate implementation.
- Native file dialogs (`rfd`) are a GUI convenience; path-based
  import/export still works offline.

## 3. Not acceptable

- Any change to decoded POD Go preset content: chain order, model ids,
  categories, enabled flags, parameter order/values, snapshot
  enables/names/tempo, I/O values, product/firmware strings.
- Any change to `.pgp` values POD Go Edit reads.
- POD Go packet headers, sequence numbers, cursors, setlist byte, chunk
  offsets.
- POD Go visible writes: `set_param` key 28 (not 26), chain op 21 blob,
  save op 71 name with NUL, snapshot op 88.
- HX wrapper must address blocks by flattened slot position and params by
  key `26` model slot (0 primary, 1 cab), key `28` index, typed key `119`
  value; writes go through `hx-usb` commands.
- PGB AF6L header/footer framing and tags: header magic/version/footer
  offset/count; records 36 B with tag + 8 u32; `IDGP`/`CSED`/`MNLS` raw,
  `BOLG`/`SDMU`/setlists/IRs zlib level 9; tags `LS00`/`LS01` and
  `I000`..`I07F` stored as little-endian 4CC bytes.

## 4. How parity is measured

- `cargo test --workspace`: POD Go fixture corpus, blob rebuild
  equivalence, `.pgp` round-trips, packet/editor/catalog tests, control
  label/alias tests, WAV codec tests, PGB AF6L encode/decode/export tests;
  HX fixture projection/catalog tests; vendored `hx-proto` (2 tests +
  roundtrip) and `hx-usb` (117 unit tests + replay/device tests).
- `cargo clippy -p podgo-core -p podgo --all-targets -- -D warnings` and
  `cargo fmt -p ... -- --check`; `cargo check -p podgo --no-default-features`.
- `python -m pytest` from the repository root still passes (source
  reference untouched).
- Offline GUI run under Xvfb: launch, import `spec02_a.pgp`, inspect
  rendered chain/params, profiles, and snapshot strip; drag/drop reorder,
  double-click bypass, snapshot rename dialog, Bypass & Controllers panel.
- Official `.pgb` corpus (13 files, external): `pgb inspect/verify` pass;
  repack keeps decoded records byte-identical; `pgb export-pgp` loads in
  both the Rust and Python reference parsers.
- Hardware-only behaviour is manual (see §7).

## 5. End state and seam

End state **A (replacement)**: one standalone `podgo` binary (CLI + GUI
behind the default `gui` feature, or CLI-only with `--no-default-features`);
no PyO3, no Python import. HX code is vendored under
`rust/vendor/tonepush/` as source path dependencies (not a system
service). The Python tree stays as the POD Go reference until the
hardware checklist is signed off; cut-over deletes it.

## 6. Deliberately not ported / not yet covered

- POD Go undo-gesture machinery for Qt slider drags (Rust coalesces by
  tag without Qt events).
- `amidi -S` subprocess handling: replaced by `midir`.
- Object 14 checksum comparison (RE-blocked).
- HX `.hlx` JSON import/export, add-block-to-empty-slot, controller /
  footswitch assignment UI, and Amp+Cab pair replacement in the GUI. The
  CLI exposes rename preset/snapshot, tempo, footswitch metadata, IRs and
  full backup bundles; the vendored `hx-usb` crate implements more at
  library level.
- HX live event reload in the GUI (use Reload; notifications are
  consumed by `hx-usb`'s deferred-command handling).
- POD Go Edit global settings / Command Center mapping, POD Go IR
  management protocol, setlist preset reordering, and stored-preset
  rename (needs flash write/protocol confirmation). `.pgb` parsing/repack
  and per-preset `.pgp` export are implemented offline.
- POD Go hardware IR upload/delete: only `.pgb` extraction is implemented.

## 7. Verification gaps (hardware)

Validated on a real POD Go (`0e41:4247`, firmware string
`v2.01-19-g6e98447`, which has the 2.50 param-count drifts):

- Handshake (read + write channels), preset stream/setlist read, active
  preset/info read, MIDI recall (`CC32` + program change), and raw read
  of all 256 stored presets for a complete backup bundle.
- `set-param` on a scratch preset, chain blob write (op 21), save
  (op 71) with retry after the expected write-session resync, save
  verification after recall away/back, and single-slot restore using
  the Rust `backup restore` CLI through both the `.blob` branch and the
  `.pgp`+template fallback branch. Restored slot values were read back
  with `show --json`; the initial active preset was restored after each
  run. Whole-bundle (`--all`) restore is untested on hardware.
- Firmware 2.50 wire drift: CabMicIr 7 values (no `IrData`) and
  ImpulseResponse 6 values (`Param6`); raw `.blob` is the lossless
  backup, `.pgp` fallback retains structural keys from the active body.
- A `.pgp` export/import round-trip into the device was verified through
  the single-slot restore path; direct `.pgp` import into POD Go Edit was
  not tested (proprietary app not run here).

Still unverified:

- POD Go: whole-bundle (all slots/setlists) restore in one run; real
  snapshot rename/copy-paste/bypass/controller/assignment writes and
  GUI drag/drop; event-burst live sync under load; POD Go IR management;
  official `.pgb` capture/restore; per-slot object-14 checksum formula.
- HX / Helix: opening each of the six product IDs in this wrapper, typed
  parameter send for paired Amp+Cab, model/clear/move round-trips,
  snapshot select, save/recall, and a full GUI session. The protocol
  library itself is hardware-validated upstream, and its offline
  transcript/replay tests pass here.
- HX CLI rename/switch/IR/backup commands and `rfd` native dialogs have
  not been exercised on hardware.
- Cross-compilation on Windows and macOS.
