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
  `swap_model`, I/O parameters, footswitch assignments, controller
  min/max) and `.pgp` import/export (`spec02_a.pgp`,
  `spec02_preset2.pgp`).
- **Wire bytes**: handshake, preset stream, chunk requests, write
  channel, event channel, vendor opens.
- **GUI**: feature coverage, not widget parity: chain/params/I/O/
  snapshots/footswitch/controller/save/pgp.

### HX / Helix (reference: vendored TonePush crates)

- **Session + codec**: vendored `hx-proto`/`hx-usb` with their round-trip
  and replay test suites (real HX Stomp capture `preset.bin` and
  protocol transcripts).
- **App wrapper** (`podgo-core/src/hx.rs`, `line6.rs`, `view.rs`): device
  detection for the six supported HX USB product IDs, setlists/preset
  list, active info, read active preset, view projection into the shared
  `PresetView`, typed parameter send, bypass, model change, clear, move,
  snapshot, save, recall, catalog lookup.
- **GUI**: same renderer as POD Go for chain/params/snapshots; POD Go-only
  panels are hidden for HX.

## 2. Acceptable differences

- Log wording, thread timing, GUI layout/theme.
- JSON key order/formatting.
- Verbose debug representations.
- POD Go's object-14 "edited" detection stays conservative `false`
  (formula unconfirmed in the source).
- HX uses TonePush's protocol API; its error wording and internal
  bookkeeping are not mirrored in a separate implementation.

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

## 4. How parity is measured

- `cargo test --workspace`: POD Go fixture corpus, blob rebuild
  equivalence, `.pgp` round-trips, packet tests, editor tests, catalog
  tests; HX fixture projection/catalog tests; vendored `hx-proto` (2
  tests + roundtrip) and `hx-usb` (117 unit tests + replay/device tests).
- `cargo clippy -p podgo-core -p podgo --all-targets -- -D warnings` and
  `cargo fmt -p ... -- --check`; `cargo check -p podgo --no-default-features`.
- `python -m pytest` from the repository root still passes (source
  reference untouched).
- Offline GUI run under Xvfb: launch, import `spec02_a.pgp`, inspect
  rendered chain/params, profiles, and snapshot strip.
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
- HX `.hlx` JSON import/export, add-block-to-empty-slot, rename
  preset/snapshot, controller/footswitch assignment UI, backup/IR UI,
  and Amp+Cab pair replacement in the GUI. (The vendored `hx-usb` crate
  already implements many of these at library level; the app does not
  expose them yet.)
- HX live event reload in the GUI (use Reload; notifications are
  consumed by `hx-usb`'s deferred-command handling).

## 7. Verification gaps (hardware)

- POD Go: full 5-packet handshake, chunk offsets, write cursor pacing,
  event burst drain, `set_param`/op 21/save echoes, `.pgp` re-import into
  POD Go Edit.
- HX / Helix: opening each of the six product IDs in this wrapper, typed
  parameter send for paired Amp+Cab, model/clear/move round-trips,
  snapshot select, save/recall, and a full GUI session. The protocol
  library itself is hardware-validated upstream, and its offline
  transcript/replay tests pass here.
- Cross-compilation on Windows and macOS.
