//! `podgo` — cross-platform CLI for Line 6 POD Go and HX / Helix devices.

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use podgo_core::editor::PresetEditor;
use podgo_core::midi::MidiOut;
use podgo_core::pgb::PgbFile;
use podgo_core::{
    BlockView, ChainItem, Connected, Family, ParamKind, ParamValue, ParamView, PresetView,
    list_attached,
};
use serde_json::{Value as Json, json};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "podgo",
    version,
    about = "Cross-platform editor for Line 6 POD Go and HX / Helix devices",
    long_about = "Controls POD Go and the HX / Helix family (HX Stomp, HX Stomp XL, HX Effects, Helix Floor/LT/Rack) over USB: preset lists, active preset decode, parameter and bypass edits, snapshots, save, POD Go .pgp import/export, and MIDI."
)]
struct Cli {
    /// Log level (error, warn, info, debug, trace)
    #[arg(long, default_value = "warn", global = true)]
    log: String,
    /// MIDI port name fragment (default: "POD Go")
    #[arg(long, global = true)]
    midi_port: Option<String>,
    /// USB product id of the device to open (default: first supported)
    #[arg(long, global = true)]
    product_id: Option<u16>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the graphical editor.
    #[cfg(feature = "gui")]
    Gui,
    /// List attached Line 6 USB devices and MIDI ports.
    Devices,
    /// Device identity, firmware and active preset.
    Info,
    /// Setlist names.
    Setlists,
    /// Preset list of a setlist (slot, index, name).
    Presets {
        /// Setlist index, name fragment, or `factory` / `user`.
        #[arg(long, default_value = "0")]
        setlist: String,
        #[arg(long)]
        json: bool,
    },
    /// Which preset is active on the pedal.
    Active,
    /// Full decoded content of the active preset.
    Show {
        #[arg(long)]
        json: bool,
        /// Also write a POD Go Edit .pgp file (POD Go only).
        #[arg(long)]
        export: Option<PathBuf>,
    },
    /// Recall a preset by slot.
    Recall {
        #[arg(long, default_value = "0")]
        setlist: String,
        slot: i64,
    },
    /// Select a snapshot (0-3).
    Snapshot { index: i64 },
    /// Change a parameter and send it to the pedal.
    SetParam {
        /// Block slot as printed by `show` (POD Go chain slot; HX slot position).
        slot: usize,
        /// Parameter index as printed by `show`.
        index: usize,
        /// Value: float, integer or `on`/`off` depending on the parameter.
        value: String,
        /// HX Amp+Cab: 0 for the amp, 1 for the cab (default 0).
        #[arg(long, default_value_t = 0)]
        model_slot: i64,
        /// Show the parse/send preview without sending.
        #[arg(long)]
        no_send: bool,
    },
    /// Bypass or enable a block.
    Bypass {
        slot: usize,
        #[arg(long, conflicts_with = "off")]
        on: bool,
        #[arg(long)]
        off: bool,
        #[arg(long, help = "Preview only, do not write to the pedal")]
        no_send: bool,
    },
    /// Move a block to another chain position.
    Move {
        from: usize,
        to: usize,
        #[arg(long, help = "Preview only, do not write to the pedal")]
        no_send: bool,
    },
    /// Save the edit buffer to a preset slot.
    Save {
        #[arg(long, default_value = "0")]
        setlist: String,
        slot: i64,
        name: String,
    },
    /// Export the active preset as POD Go Edit .pgp (POD Go only).
    Export {
        path: PathBuf,
        #[arg(long, default_value = "POD Go Preset")]
        name: String,
    },
    /// Read a .pgp, validate it, optionally write the chain to a POD Go.
    Import {
        path: PathBuf,
        #[arg(long, help = "Write the imported chain to the pedal")]
        write: bool,
        #[arg(long)]
        setlist: Option<String>,
        #[arg(long)]
        slot: Option<i64>,
    },
    /// Rename a preset (HX only).
    RenamePreset {
        #[arg(long, default_value = "0")]
        setlist: String,
        slot: i64,
        name: String,
    },
    /// Rename a snapshot (HX only, 0-3).
    RenameSnapshot { index: usize, name: String },
    /// Set the preset tempo (HX only, 40-240 BPM).
    SetTempo { bpm: f32 },
    /// List footswitches and what they control (HX only).
    Switches,
    /// Set or clear a footswitch label (HX only).
    SetSwitchLabel {
        switch: u8,
        #[arg(long, conflicts_with = "clear")]
        label: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    /// Set a footswitch colour id or Auto Color (HX only).
    SetSwitchColor {
        switch: u8,
        #[arg(long, conflicts_with = "auto")]
        color: Option<i64>,
        #[arg(long)]
        auto: bool,
    },
    /// Set a footswitch type (HX only).
    SetSwitchMomentary {
        switch: u8,
        #[arg(long, conflicts_with = "latching")]
        momentary: bool,
        #[arg(long)]
        latching: bool,
    },
    /// Impulse response slot operations (HX only).
    Ir {
        #[command(subcommand)]
        command: IrCommand,
    },
    /// Backup bundles: HX full bundle or POD Go preset capture.
    Backup {
        #[command(subcommand)]
        command: BackupCommand,
    },
    /// Inspect, verify or repack a POD Go Edit .pgb backup (offline).
    Pgb {
        #[command(subcommand)]
        command: PgbCommand,
    },
    /// MIDI commands, independent of the vendor session.
    Mid {
        #[command(subcommand)]
        command: MidCommand,
    },
}

#[derive(Subcommand)]
enum IrCommand {
    /// List occupied impulse response slots.
    List,
    /// Download an IR slot as 48 kHz mono float WAV.
    Export { slot: i64, path: PathBuf },
    /// Resample a WAV and upload it to an IR slot.
    Import {
        slot: i64,
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// Clear an IR slot.
    Clear { slot: i64 },
    /// Rename an IR slot.
    Rename { slot: i64, name: String },
}

#[derive(Subcommand)]
enum BackupCommand {
    /// Capture presets into a directory (POD Go uses recall, no flash).
    Capture { dir: PathBuf },
    /// Show what a backup bundle contains without connecting.
    Info { dir: PathBuf },
    /// Restore a backup bundle to the pedal (flash writes): HX all parts,
    /// POD Go requires `--all` or `--setlist` with `--slot`.
    Restore {
        dir: PathBuf,
        /// POD Go: restrict the restore to this setlist (with --slot).
        #[arg(long)]
        setlist: Option<String>,
        /// POD Go: restrict the restore to this slot (with --setlist).
        #[arg(long)]
        slot: Option<usize>,
        /// POD Go: restore every preset in the manifest.
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum PgbCommand {
    /// Print metadata, setlists and IR slots of a .pgb backup.
    Inspect {
        path: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Parse and validate every record of a .pgb backup.
    Verify { path: PathBuf },
    /// Read a .pgb and write it again from its decoded records.
    Repack { path: PathBuf, out: PathBuf },
    /// Extract one preset from a .pgb backup as a POD Go Edit .pgp file.
    ExportPgp {
        path: PathBuf,
        #[arg(long, default_value_t = 0)]
        setlist: u8,
        #[arg(long, default_value_t = 0)]
        slot: usize,
        out: PathBuf,
    },
    /// Extract every IR WAV stored in a .pgb backup into a directory.
    ExtractIrs { path: PathBuf, dir: PathBuf },
}

#[derive(Subcommand)]
enum MidCommand {
    /// Program Change in the active setlist.
    Recall {
        preset: u8,
    },
    /// CC32 (setlist) + Program Change.
    RecallIn {
        #[arg(long, default_value = "0")]
        setlist: String,
        preset: u8,
    },
    Snapshot {
        index: u8,
    },
    Footswitch {
        fs: u8,
        #[arg(long)]
        off: bool,
    },
    Tap,
    Expression {
        pedal: u8,
        value: u8,
    },
}

fn connect(product_id: Option<u16>) -> Result<Connected> {
    let attached = list_attached()?;
    let chosen = match product_id {
        Some(pid) => attached
            .iter()
            .find(|d| d.product_id == pid)
            .ok_or_else(|| anyhow!("no supported device with product id {pid:#06x}"))?,
        None => attached
            .first()
            .ok_or_else(|| anyhow!("no supported Line 6 USB device attached"))?,
    };
    Connected::open_detected(chosen).with_context(|| format!("open {}", chosen.name))
}

pub(crate) fn run() -> Result<()> {
    let cli = Cli::parse();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(&cli.log)).init();

    #[cfg(feature = "gui")]
    if cli
        .command
        .as_ref()
        .is_none_or(|command| matches!(command, Command::Gui))
    {
        return crate::gui::run().map_err(|e| anyhow!("GUI error: {e}"));
    }

    #[cfg(not(feature = "gui"))]
    if cli.command.is_none() {
        use clap::CommandFactory;
        Cli::command().print_help()?;
        println!();
        return Ok(());
    }

    let command = cli
        .command
        .as_ref()
        .expect("command present after GUI and no-command handling");

    if let Command::Mid { command } = command {
        return midi(command, cli.midi_port.as_deref());
    }

    match command {
        Command::Devices => devices(),
        Command::Info => {
            let mut dev = connect(cli.product_id)?;
            let state = dev.active_state()?;
            let view = dev.view()?;
            println!(
                "{} ({})  USB {:04x}:{:04x}",
                dev.name(),
                dev.family().label(),
                0x0e41,
                dev.product_id()
            );
            if !view.firmware.is_empty() {
                println!("firmware\t{}", view.firmware);
            }
            println!("setlist\t{}", state.setlist);
            println!("slot\t{}", state.slot);
            println!("name\t{}", state.name);
            Ok(())
        }
        Command::Setlists => {
            let mut dev = connect(cli.product_id)?;
            for (i, name) in dev.list_setlists()?.iter().enumerate() {
                println!("{i}\t{name}");
            }
            Ok(())
        }
        Command::Presets { setlist, json } => {
            let mut dev = connect(cli.product_id)?;
            let setlist = resolve_setlist(&mut dev, setlist)?;
            let entries = dev.list_presets(setlist)?;
            if *json {
                let arr: Vec<_> = entries
                    .iter()
                    .map(|e| json!({"slot": e.slot, "index": e.index, "name": e.name}))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&arr)?);
            } else {
                for e in entries {
                    println!("{:3}  {:5}  {}", e.slot, e.index, e.name);
                }
            }
            Ok(())
        }
        Command::Active => {
            let mut dev = connect(cli.product_id)?;
            let state = dev.active_state()?;
            println!("setlist\t{}", state.setlist);
            println!("slot\t{}", state.slot);
            println!("name\t{}", state.name);
            Ok(())
        }
        Command::Show { json, export } => {
            let mut dev = connect(cli.product_id)?;
            let view = dev.view()?;
            if let Some(path) = export {
                let podgo = dev
                    .as_podgo_mut()
                    .ok_or_else(|| anyhow!(".pgp export is only supported on POD Go"))?;
                let state = podgo.active_state()?;
                let preset = podgo.active_preset()?;
                write_pgp(&PresetEditor::new(preset), path, &state.name)?;
            }
            if *json {
                println!("{}", serde_json::to_string_pretty(&view_json(&view))?);
            } else {
                print_view(&view);
            }
            Ok(())
        }
        Command::Recall { setlist, slot } => {
            let mut dev = connect(cli.product_id)?;
            let setlist = resolve_setlist(&mut dev, setlist)?;
            let ok = dev.change_preset(setlist as i64, *slot)?;
            println!("{}", if ok { "recalled" } else { "failed" });
            Ok(())
        }
        Command::Snapshot { index } => {
            let mut dev = connect(cli.product_id)?;
            let ok = dev.set_snapshot(*index)?;
            println!("{}", if ok { "snapshot selected" } else { "failed" });
            Ok(())
        }
        Command::SetParam {
            slot,
            index,
            value,
            model_slot,
            no_send,
        } => {
            let mut dev = connect(cli.product_id)?;
            let view = dev.view()?;
            let block = view
                .find_block(*slot)
                .ok_or_else(|| anyhow!("no block at slot {slot}"))?;
            let param = find_param(block, *index, *model_slot).ok_or_else(|| {
                anyhow!("block {slot} has no parameter {index} (model slot {model_slot})")
            })?;
            let parsed = parse_param_value(param.kind, value)?;
            if *no_send {
                println!(
                    "would set {}.{} = {}",
                    block.model_name,
                    param.name,
                    param_text(parsed)
                );
                return Ok(());
            }
            let ok = send_param(&mut dev, &view, *slot, param, parsed)?;
            println!("{}", if ok { "sent" } else { "failed" });
            Ok(())
        }
        Command::Bypass {
            slot,
            on,
            off,
            no_send,
        } => {
            if !on && !off {
                bail!("pass --on or --off");
            }
            let enabled = *on;
            let mut dev = connect(cli.product_id)?;
            if *no_send {
                println!(
                    "would set slot {slot} {}",
                    if enabled { "on" } else { "off" }
                );
                return Ok(());
            }
            let ok = match &mut dev {
                Connected::PodGo(podgo) => {
                    let mut editor = PresetEditor::new(podgo.active_preset()?);
                    editor.set_bypass(*slot, enabled)?;
                    let blob = editor.to_blob()?;
                    podgo.write_chain_blob(&blob, Some(editor.block_index(*slot)?))?
                }
                Connected::Hx(hx) => hx.set_enabled(*slot as i64, enabled)?,
            };
            println!("{}", if ok { "sent" } else { "failed" });
            Ok(())
        }
        Command::Move { from, to, no_send } => {
            let mut dev = connect(cli.product_id)?;
            if *no_send {
                println!("would move slot {from} to {to}");
                return Ok(());
            }
            let ok = match &mut dev {
                Connected::PodGo(podgo) => {
                    let mut editor = PresetEditor::new(podgo.active_preset()?);
                    editor.move_block(*from, *to)?;
                    let blob = editor.to_blob()?;
                    podgo.write_chain_blob(&blob, Some(editor.block_index(*to)?))?
                }
                Connected::Hx(hx) => hx.move_block(*from, *to)?,
            };
            println!("{}", if ok { "sent" } else { "failed" });
            Ok(())
        }
        Command::Save {
            setlist,
            slot,
            name,
        } => {
            let mut dev = connect(cli.product_id)?;
            let setlist = resolve_setlist(&mut dev, setlist)?;
            let ok = dev.save_preset(setlist as i64, *slot, name)?;
            println!("{}", if ok { "saved" } else { "failed" });
            Ok(())
        }
        Command::Export { path, name } => {
            let mut dev = connect(cli.product_id)?;
            let podgo = dev
                .as_podgo_mut()
                .ok_or_else(|| anyhow!(".pgp export is only supported on POD Go"))?;
            let preset = podgo.active_preset()?;
            write_pgp(&PresetEditor::new(preset), path, name)?;
            Ok(())
        }
        Command::Import {
            path,
            write,
            setlist,
            slot,
        } => {
            let text = std::fs::read_to_string(path)?;
            let pgp: Json = serde_json::from_str(&text)?;
            if !*write {
                let (editor, warnings) = PresetEditor::from_pgp(&pgp)?;
                if !warnings.is_empty() {
                    eprintln!(
                        "warnings: models outside the catalog: {}",
                        warnings.join(", ")
                    );
                }
                let blob = editor.to_blob()?;
                println!("imported {} bytes", blob.len());
                return Ok(());
            }
            let mut dev = connect(cli.product_id)?;
            let podgo = dev
                .as_podgo_mut()
                .ok_or_else(|| anyhow!(".pgp import is only supported on POD Go"))?;
            let active = podgo.active_blob()?;
            let template = podgo_core::l6helix::parse_blob(&active)?.body;
            let (editor, warnings) = PresetEditor::from_pgp_with_template(&pgp, &template)?;
            if !warnings.is_empty() {
                eprintln!(
                    "warnings: models outside the catalog: {}",
                    warnings.join(", ")
                );
            }
            let blob = editor.to_blob()?;
            println!("imported {} bytes", blob.len());
            let ok = podgo.write_chain_blob(&blob, Some(0))?;
            println!("{}", if ok { "written" } else { "failed" });
            if ok {
                if let (Some(setlist), Some(slot)) = (setlist, slot) {
                    let setlist = resolve_podgo_setlist(podgo, setlist)?;
                    let name = pgp
                        .get("data")
                        .and_then(|d| d.get("meta"))
                        .and_then(|m| m.get("name"))
                        .and_then(|n| n.as_str())
                        .unwrap_or("Imported");
                    let saved = podgo.save_preset(setlist as i64, *slot, name)?;
                    println!("{}", if saved { "saved" } else { "save failed" });
                }
            }
            Ok(())
        }
        Command::RenamePreset {
            setlist,
            slot,
            name,
        } => {
            let mut dev = connect(cli.product_id)?;
            let setlist = resolve_setlist(&mut dev, setlist)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow!("rename-preset is HX-only"))?;
            hx.rename_preset(setlist as i64, *slot, name)?;
            println!("renamed setlist {setlist} slot {slot} to {name:?}");
            Ok(())
        }
        Command::RenameSnapshot { index, name } => {
            let mut dev = connect(cli.product_id)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow!("rename-snapshot is HX-only"))?;
            hx.rename_snapshot(*index, name)?;
            println!("renamed snapshot {} to {name:?}", index + 1);
            Ok(())
        }
        Command::SetTempo { bpm } => {
            let mut dev = connect(cli.product_id)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow!("set-tempo is HX-only"))?;
            hx.set_tempo(*bpm)?;
            println!("tempo set to {bpm} BPM");
            Ok(())
        }
        Command::Switches => {
            let mut dev = connect(cli.product_id)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow!("switches is HX-only"))?;
            for switch in hx.switches()? {
                let label = switch.label.as_deref().unwrap_or("");
                let colour = switch
                    .colour
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "auto".into());
                let kind = if switch.momentary {
                    "momentary"
                } else {
                    "latching"
                };
                let carries: Vec<String> = switch
                    .carries
                    .iter()
                    .map(|carried| format!("{}:{}", carried.block, carried.name))
                    .collect();
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    switch.switch,
                    kind,
                    colour,
                    label,
                    carries.join(", ")
                );
            }
            Ok(())
        }
        Command::SetSwitchLabel {
            switch,
            label,
            clear,
        } => {
            let label = if *clear {
                None
            } else {
                Some(
                    label
                        .clone()
                        .ok_or_else(|| anyhow!("pass --label NAME or --clear"))?,
                )
            };
            let mut dev = connect(cli.product_id)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow!("set-switch-label is HX-only"))?;
            hx.set_switch_label(*switch, label.as_deref())?;
            println!("switch {switch} label updated");
            Ok(())
        }
        Command::SetSwitchColor {
            switch,
            color,
            auto,
        } => {
            let colour = if *auto {
                None
            } else {
                Some(color.ok_or_else(|| anyhow!("pass --color N or --auto"))?)
            };
            let mut dev = connect(cli.product_id)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow!("set-switch-color is HX-only"))?;
            hx.set_switch_colour(*switch, colour)?;
            println!("switch {switch} colour updated");
            Ok(())
        }
        Command::SetSwitchMomentary {
            switch,
            momentary,
            latching,
        } => {
            if !momentary && !latching {
                bail!("pass --momentary or --latching");
            }
            let mut dev = connect(cli.product_id)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow!("set-switch-momentary is HX-only"))?;
            hx.set_switch_momentary(*switch, *momentary)?;
            println!(
                "switch {switch} set to {}",
                if *momentary { "momentary" } else { "latching" }
            );
            Ok(())
        }
        Command::Ir { command } => ir_command(command, cli.product_id),
        Command::Backup { command } => backup_command(command, cli.product_id),
        Command::Pgb { command } => pgb_command(command),
        Command::Mid { .. } => unreachable!(),
        #[cfg(feature = "gui")]
        Command::Gui => unreachable!(),
    }
}

fn hx_device<'a>(dev: &'a mut Connected, operation: &str) -> Result<&'a mut podgo_core::HxDevice> {
    dev.as_hx_mut()
        .ok_or_else(|| anyhow!("{operation} is HX-only"))
}

fn ir_command(command: &IrCommand, product_id: Option<u16>) -> Result<()> {
    match command {
        IrCommand::List => {
            let mut dev = connect(product_id)?;
            let hx = hx_device(&mut dev, "ir")?;
            for (slot, name) in hx.irs()? {
                println!("{slot}\t{name}");
            }
            Ok(())
        }
        IrCommand::Export { slot, path } => {
            let mut dev = connect(product_id)?;
            let hx = hx_device(&mut dev, "ir")?;
            let (name, samples) = hx
                .read_ir(*slot)?
                .ok_or_else(|| anyhow!("IR slot {slot} is empty"))?;
            podgo_core::wav::write_wav(path, &samples, 48_000)?;
            println!(
                "exported IR slot {slot} ({name}): {} samples -> {}",
                samples.len(),
                path.display()
            );
            Ok(())
        }
        IrCommand::Import { slot, path, name } => {
            let wav = podgo_core::wav::read_wav(path)?;
            let samples = podgo_core::HxDevice::prepare_ir(&wav.samples, wav.sample_rate)?;
            let name = name.clone().unwrap_or_else(|| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("IR {slot}"))
            });
            let mut dev = connect(product_id)?;
            let hx = hx_device(&mut dev, "ir")?;
            hx.upload_ir(*slot, &name, &samples)?;
            println!(
                "uploaded {} samples from {} to IR slot {slot} as {name:?}",
                samples.len(),
                path.display()
            );
            Ok(())
        }
        IrCommand::Clear { slot } => {
            let mut dev = connect(product_id)?;
            let hx = hx_device(&mut dev, "ir")?;
            hx.clear_ir(*slot)?;
            println!("cleared IR slot {slot}");
            Ok(())
        }
        IrCommand::Rename { slot, name } => {
            let mut dev = connect(product_id)?;
            let hx = hx_device(&mut dev, "ir")?;
            hx.rename_ir(*slot, name)?;
            println!("renamed IR slot {slot} to {name:?}");
            Ok(())
        }
    }
}

fn backup_command(command: &BackupCommand, product_id: Option<u16>) -> Result<()> {
    match command {
        BackupCommand::Capture { dir } => {
            let mut dev = connect(product_id)?;
            match &mut dev {
                Connected::PodGo(podgo) => {
                    let report = podgo_core::backup::capture_podgo_presets(
                        podgo,
                        dir,
                        |done, total, name| {
                            if done == 1 || done == total || done % 16 == 0 {
                                println!("captured {done}/{total} {name:?}");
                            }
                        },
                    )?;
                    println!(
                        "captured {} POD Go presets ({} empty slots skipped, {} failed) -> {}",
                        report.captured,
                        report.skipped,
                        report.failed.len(),
                        report.directory.display()
                    );
                    println!(
                        "initial preset {:?} restored: {}",
                        report.initial.name, report.initial_restored
                    );
                    for failure in report.failed {
                        eprintln!("warning: {failure}");
                    }
                }
                Connected::Hx(hx) => {
                    let manifest = hx.backup_capture(dir)?;
                    println!(
                        "captured {} ({}), firmware {}: {} setlists, {} presets, {} IRs, {} globals -> {}",
                        manifest.device,
                        manifest.captured,
                        manifest.firmware,
                        manifest.setlists.len(),
                        manifest
                            .setlist_presets()
                            .map(<[String]>::len)
                            .sum::<usize>(),
                        manifest.irs.len(),
                        manifest.globals,
                        dir.display()
                    );
                }
            }
            Ok(())
        }
        BackupCommand::Info { dir } => {
            let manifest = podgo_core::HxDevice::backup_open(dir)?;
            println!("device\t{}", manifest.device);
            println!("firmware\t{}", manifest.firmware);
            println!("captured\t{}", manifest.captured);
            println!("setlists\t{}", manifest.setlists.join(", "));
            for (index, presets) in manifest.setlist_presets().enumerate() {
                println!(
                    "presets\t{index}\t{}/{}",
                    presets.iter().filter(|name| !name.is_empty()).count(),
                    presets.len()
                );
            }
            println!("irs\t{}", manifest.irs.len());
            println!("globals\t{}", manifest.globals);
            Ok(())
        }
        BackupCommand::Restore {
            dir,
            setlist,
            slot,
            all,
        } => {
            let mut dev = connect(product_id)?;
            match &mut dev {
                Connected::PodGo(podgo) => {
                    let selection = if *all {
                        None
                    } else {
                        match (setlist, slot) {
                            (Some(raw), Some(slot)) => {
                                let setlist = resolve_podgo_setlist(podgo, raw)?;
                                Some((setlist, *slot))
                            }
                            _ => bail!("POD Go restore needs --all or --setlist NAME --slot N"),
                        }
                    };
                    let report = podgo_core::backup::restore_podgo_presets(
                        podgo,
                        dir,
                        selection,
                        |done, total, name| {
                            if done == total || done % 8 == 0 {
                                println!("restored {done}/{total} {name:?}");
                            }
                        },
                    )?;
                    println!(
                        "restored {}/{} presets ({} failed) -> {}",
                        report.restored,
                        report.total,
                        report.failed.len(),
                        dir.display()
                    );
                    println!(
                        "initial preset {:?} restored: {}",
                        report.initial.name, report.initial_restored
                    );
                    for failure in report.failed {
                        eprintln!("warning: {failure}");
                    }
                    Ok(())
                }
                Connected::Hx(hx) => {
                    if *all || setlist.is_some() || slot.is_some() {
                        bail!("HX restore does not take --all/--setlist/--slot");
                    }
                    hx.backup_restore(dir)?;
                    println!("restored {} onto the pedal", dir.display());
                    Ok(())
                }
            }
        }
    }
}

fn pgb_command(command: &PgbCommand) -> Result<()> {
    match command {
        PgbCommand::Inspect { path, json } => {
            let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
            let file = PgbFile::decode(&bytes)?;
            let summary = file.summary()?;
            if *json {
                let value = json!({
                    "file": path,
                    "bytes": bytes.len(),
                    "records": file.records.len(),
                    "device": format!("{:#010x}", summary.idgp.device),
                    "device_version": format!("{:#010x}", summary.idgp.device_version),
                    "build": format!("{:#010x}", summary.idgp.build),
                    "timestamp": summary.idgp.timestamp,
                    "comment": summary.comment,
                    "setlist_names": summary.setlist_names,
                    "setlists": summary.setlists.iter().map(|s| json!({
                        "index": s.index, "name": s.name,
                        "presets": s.presets, "nonempty": s.nonempty,
                    })).collect::<Vec<_>>(),
                    "ir_slots": summary.ir_slots,
                    "model_data_entries": summary.model_data_entries,
                    "globals": summary.globals,
                });
                println!("{}", serde_json::to_string_pretty(&value)?);
            } else {
                println!(
                    "file\t{}\t{} bytes\t{} records",
                    path.display(),
                    bytes.len(),
                    file.records.len()
                );
                println!(
                    "device\t{:#010x}\tversion\t{:#010x}\tbuild\t{:#010x}\ttimestamp\t{}",
                    summary.idgp.device,
                    summary.idgp.device_version,
                    summary.idgp.build,
                    summary.idgp.timestamp
                );
                if let Some(comment) = &summary.comment {
                    println!("comment\t{comment}");
                }
                println!("setlist names\t{}", summary.setlist_names.join(", "));
                for setlist in &summary.setlists {
                    println!(
                        "setlist\t{}\t{}\t{}/{} presets",
                        setlist.index, setlist.name, setlist.nonempty, setlist.presets
                    );
                }
                println!("IR slots\t{}", summary.ir_slots.len());
                if let Some(models) = summary.model_data_entries {
                    println!("model metadata entries\t{models}");
                }
                println!("globals\t{}", summary.globals.join(", "));
            }
            Ok(())
        }
        PgbCommand::Verify { path } => {
            let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
            let file = PgbFile::decode(&bytes)?;
            let summary = file.summary()?;
            println!(
                "ok\t{}\t{} bytes\t{} records\t{} setlists\t{} IR slots",
                path.display(),
                bytes.len(),
                file.records.len(),
                summary.setlists.len(),
                summary.ir_slots.len()
            );
            Ok(())
        }
        PgbCommand::Repack { path, out } => {
            let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
            let file = PgbFile::decode(&bytes)?;
            let encoded = file.encode()?;
            std::fs::write(out, &encoded).with_context(|| format!("write {}", out.display()))?;
            PgbFile::decode(&encoded)?
                .validate()
                .context("repacked .pgb failed validation")?;
            println!("repacked {} bytes -> {}", encoded.len(), out.display());
            Ok(())
        }
        PgbCommand::ExportPgp {
            path,
            setlist,
            slot,
            out,
        } => {
            let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
            let file = PgbFile::decode(&bytes)?;
            let pgp = file.preset_to_pgp(*setlist, *slot)?;
            let text = serde_json::to_string_pretty(&pgp)? + "\n";
            std::fs::write(out, text).with_context(|| format!("write {}", out.display()))?;
            println!(
                "exported setlist {setlist} slot {slot} -> {}",
                out.display()
            );
            Ok(())
        }
        PgbCommand::ExtractIrs { path, dir } => {
            let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
            let file = PgbFile::decode(&bytes)?;
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
            let irs = file.ir_files();
            for (slot, wav) in &irs {
                let out = dir.join(format!("ir-{slot:03}.wav"));
                std::fs::write(&out, wav).with_context(|| format!("write {}", out.display()))?;
            }
            println!("extracted {} IRs -> {}", irs.len(), dir.display());
            Ok(())
        }
    }
}

fn send_param(
    dev: &mut Connected,
    view: &PresetView,
    slot: usize,
    param: &ParamView,
    value: ParamValue,
) -> Result<bool> {
    let block = view
        .find_block(slot)
        .ok_or_else(|| anyhow!("no block at slot {slot}"))?;
    match dev {
        Connected::PodGo(podgo) => {
            Ok(podgo.set_param_value(block.wire, param.index as i64, value.to_value())?)
        }
        Connected::Hx(hx) => Ok(hx.set_param(
            block.slot as i64,
            param.model_slot,
            param.index as i64,
            value,
        )?),
    }
}

fn find_param(block: &BlockView, index: usize, model_slot: i64) -> Option<&ParamView> {
    block
        .params
        .iter()
        .find(|p| p.index == index && p.model_slot == model_slot)
        .or_else(|| {
            block.paired.as_ref().and_then(|paired| {
                paired
                    .params
                    .iter()
                    .find(|p| p.index == index && p.model_slot == model_slot)
            })
        })
}

fn parse_param_value(kind: ParamKind, raw: &str) -> Result<ParamValue> {
    match kind {
        ParamKind::Bool => match raw.to_lowercase().as_str() {
            "on" | "true" | "1" | "yes" => Ok(ParamValue::Bool(true)),
            "off" | "false" | "0" | "no" => Ok(ParamValue::Bool(false)),
            _ => bail!("expected on/off for this boolean parameter, got {raw:?}"),
        },
        ParamKind::Int { .. } => {
            Ok(ParamValue::Int(raw.parse().with_context(|| {
                format!("expected integer, got {raw:?}")
            })?))
        }
        ParamKind::Float { .. } => {
            Ok(ParamValue::Float(raw.parse().with_context(|| {
                format!("expected number, got {raw:?}")
            })?))
        }
    }
}

fn resolve_setlist(dev: &mut Connected, raw: &str) -> Result<usize> {
    if let Ok(index) = raw.parse::<usize>() {
        return Ok(index);
    }
    match raw.to_lowercase().as_str() {
        "factory" => return Ok(0),
        "user" => return Ok(1),
        _ => {}
    }
    let names = dev.list_setlists()?;
    let needle = raw.to_lowercase();
    names
        .iter()
        .position(|n| n.to_lowercase() == needle)
        .or_else(|| {
            names
                .iter()
                .position(|n| n.to_lowercase().contains(&needle))
        })
        .ok_or_else(|| anyhow!("unknown setlist {raw:?}; available: {names:?}"))
}

fn resolve_podgo_setlist(dev: &mut podgo_core::PodGo, raw: &str) -> Result<usize> {
    if let Ok(index) = raw.parse::<usize>() {
        return Ok(index);
    }
    match raw.to_lowercase().as_str() {
        "factory" => return Ok(0),
        "user" => return Ok(1),
        _ => {}
    }
    let names = dev.list_setlists()?;
    let needle = raw.to_lowercase();
    names
        .iter()
        .position(|n| n.to_lowercase() == needle)
        .or_else(|| {
            names
                .iter()
                .position(|n| n.to_lowercase().contains(&needle))
        })
        .ok_or_else(|| anyhow!("unknown setlist {raw:?}; available: {names:?}"))
}

fn devices() -> Result<()> {
    match list_attached() {
        Ok(devices) if devices.is_empty() => println!("no supported Line 6 USB device attached"),
        Ok(devices) => {
            for d in devices {
                println!(
                    "USB {:04x}:{:04x}  {:<14} {}",
                    d.vendor_id,
                    d.product_id,
                    d.family.label(),
                    d.name
                );
            }
        }
        Err(e) => println!("USB scan failed: {e}"),
    }
    match podgo_core::midi::list_output_ports() {
        Ok(ports) if ports.is_empty() => println!("no MIDI output ports"),
        Ok(ports) => {
            for name in ports {
                println!("MIDI {name}");
            }
        }
        Err(e) => println!("MIDI scan failed: {e}"),
    }
    Ok(())
}

fn midi(command: &MidCommand, port: Option<&str>) -> Result<()> {
    let mut out = MidiOut::new(port)?;
    match command {
        MidCommand::Recall { preset } => out.program_change(*preset)?,
        MidCommand::RecallIn { setlist, preset } => {
            out.recall(parse_midi_setlist(setlist)?, *preset)?
        }
        MidCommand::Snapshot { index } => out.snapshot(*index)?,
        MidCommand::Footswitch { fs, off } => out.footswitch(*fs, !off)?,
        MidCommand::Tap => out.tap_tempo()?,
        MidCommand::Expression { pedal, value } => out.expression(*pedal, *value)?,
    }
    Ok(())
}

fn parse_midi_setlist(raw: &str) -> Result<u8> {
    if let Ok(index) = raw.parse::<u8>() {
        return Ok(index);
    }
    match raw.to_lowercase().as_str() {
        "factory" => Ok(0),
        "user" => Ok(1),
        _ => bail!("MIDI CC32 needs a setlist index (0-127), factory or user"),
    }
}

fn write_pgp(editor: &PresetEditor, path: &PathBuf, name: &str) -> Result<()> {
    let pgp = editor.to_pgp(name)?;
    std::fs::write(path, serde_json::to_string_pretty(&pgp)?)?;
    println!("wrote {}", path.display());
    Ok(())
}

fn param_text(value: ParamValue) -> String {
    match value {
        ParamValue::Bool(b) => b.to_string(),
        ParamValue::Int(n) => n.to_string(),
        ParamValue::Float(x) => format!("{x:.4}"),
    }
}

fn print_view(view: &PresetView) {
    println!(
        "{}  firmware {}  tempo {}  snapshot {}",
        view.product,
        view.firmware,
        view.tempo
            .map(|t| format!("{t:.1}"))
            .unwrap_or_else(|| "-".into()),
        view.current_snapshot + 1
    );
    for section in &view.sections {
        println!("[{}]", section.label);
        for item in &section.items {
            match item {
                ChainItem::Empty { slot } => println!(" [{slot:2}] (empty)"),
                ChainItem::Block(block) => {
                    let state = if block.enabled { "on " } else { "off" };
                    println!(
                        " [{:2}] {state} {:<14} {}  (model {})",
                        block.slot, block.category, block.model_name, block.model_id
                    );
                    let params: Vec<String> = block
                        .params
                        .iter()
                        .map(|p| format!("{}={}", p.name, param_text(p.value)))
                        .collect();
                    if !params.is_empty() {
                        println!("      {}", params.join("  "));
                    }
                    if let Some(paired) = &block.paired {
                        println!("      + cab: {}", paired.name);
                        let params: Vec<String> = paired
                            .params
                            .iter()
                            .map(|p| format!("{}={}", p.name, param_text(p.value)))
                            .collect();
                        if !params.is_empty() {
                            println!("        {}", params.join("  "));
                        }
                    }
                }
            }
        }
    }
    for (i, snap) in view.snapshots.iter().enumerate() {
        println!(
            "snap {} {} {:?} tempo {}",
            i + 1,
            if snap.valid { "valid" } else { "empty" },
            snap.name,
            snap.tempo
                .map(|t| format!("{t:.1}"))
                .unwrap_or_else(|| "-".into())
        );
    }
    if !view.input_params.is_empty() {
        let params: Vec<String> = view
            .input_params
            .iter()
            .map(|p| format!("{}={}", p.name, param_text(p.value)))
            .collect();
        println!("input : {}", params.join("  "));
    }
    if !view.output_params.is_empty() {
        let params: Vec<String> = view
            .output_params
            .iter()
            .map(|p| format!("{}={}", p.name, param_text(p.value)))
            .collect();
        println!("output: {}", params.join("  "));
    }
}

fn param_kind_json(kind: ParamKind) -> Json {
    match kind {
        ParamKind::Bool => json!("bool"),
        ParamKind::Int { min, max } => json!({"kind": "int", "min": min, "max": max}),
        ParamKind::Float { min, max } => json!({"kind": "float", "min": min, "max": max}),
    }
}

fn param_value_json(value: ParamValue) -> Json {
    match value {
        ParamValue::Bool(b) => json!(b),
        ParamValue::Int(n) => json!(n),
        ParamValue::Float(x) => json!(x),
    }
}

fn params_json(params: &[ParamView]) -> Vec<Json> {
    params
        .iter()
        .map(|p| {
            json!({
                "index": p.index,
                "model_slot": p.model_slot,
                "name": p.name,
                "value": param_value_json(p.value),
                "kind": param_kind_json(p.kind),
            })
        })
        .collect()
}

fn view_json(view: &PresetView) -> Json {
    let sections: Vec<Json> = view
        .sections
        .iter()
        .map(|section| {
            let items: Vec<Json> = section
                .items
                .iter()
                .map(|item| match item {
                    ChainItem::Empty { slot } => json!({"empty": true, "slot": slot}),
                    ChainItem::Block(block) => json!({
                        "slot": block.slot,
                        "wire": block.wire,
                        "model_id": block.model_id,
                        "model": block.model_name,
                        "category": block.category,
                        "category_key": block.category_key,
                        "enabled": block.enabled,
                        "params": params_json(&block.params),
                        "paired": block.paired.as_ref().map(|paired| json!({
                            "model_id": paired.model_id,
                            "model": paired.name,
                            "params": params_json(&paired.params),
                        })),
                    }),
                })
                .collect();
            json!({
                "path": section.path,
                "branch": section.branch,
                "label": section.label,
                "items": items,
            })
        })
        .collect();
    json!({
        "family": match view.family { Family::PodGo => "podgo", Family::Hx => "hx" },
        "product": view.product,
        "firmware": view.firmware,
        "tempo": view.tempo,
        "current_snapshot": view.current_snapshot,
        "snapshots": view.snapshots.iter().enumerate().map(|(i, s)| json!({
            "index": i, "name": s.name, "valid": s.valid, "tempo": s.tempo,
        })).collect::<Vec<_>>(),
        "sections": sections,
        "input_params": params_json(&view.input_params),
        "output_params": params_json(&view.output_params),
    })
}
