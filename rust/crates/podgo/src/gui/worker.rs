//! Background USB worker: one thread owns the device session and serializes
//! every operation, so the UI never blocks on a bulk transfer.

use eframe::egui;
use podgo_core::{
    ActiveState, Connected, Detected, Family, ParamValue, Preset, PresetEntry, PresetView,
    list_attached,
};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

pub enum Cmd {
    Scan,
    Connect {
        product_id: u16,
    },
    Disconnect,
    RefreshPresets(usize),
    ReadActive,
    Recall {
        setlist: i64,
        slot: i64,
    },
    SendParam {
        block: i64,
        model_slot: i64,
        index: i64,
        value: ParamValue,
    },
    /// POD Go-only: replace the chain with a full preset blob.
    WriteBlob {
        blob: Vec<u8>,
        block: Option<i64>,
    },
    /// HX-only edits.
    SetEnabled {
        slot: usize,
        enabled: bool,
    },
    SetModel {
        slot: usize,
        model: u32,
    },
    ClearBlock {
        slot: usize,
    },
    MoveBlock {
        from: usize,
        to: usize,
    },
    Save {
        setlist: i64,
        slot: i64,
        name: String,
    },
    Snapshot(i64),
    /// HX-only metadata edits.
    RenamePreset {
        setlist: i64,
        slot: i64,
        name: String,
    },
    RenameSnapshot {
        index: usize,
        name: String,
    },
    SetTempo {
        bpm: f32,
    },
    Shutdown,
}

pub enum Ev {
    Devices(Vec<Detected>),
    Connected {
        family: Family,
        name: String,
        product_id: u16,
    },
    Setlists(Vec<String>),
    Presets(Vec<PresetEntry>),
    State(ActiveState),
    PodGoPreset(Preset),
    View(PresetView),
    PedalChanged,
    Status(String),
    Error(String),
}

pub fn spawn(ctx: egui::Context) -> (Sender<Cmd>, Receiver<Ev>) {
    let (cmd_tx, cmd_rx) = channel();
    let (ev_tx, ev_rx) = channel();
    std::thread::Builder::new()
        .name("line6-usb".into())
        .spawn(move || worker(cmd_rx, ev_tx, ctx))
        .expect("spawn USB worker");
    (cmd_tx, ev_rx)
}

fn emit(tx: &Sender<Ev>, ctx: &egui::Context, ev: Ev) {
    let _ = tx.send(ev);
    ctx.request_repaint();
}

fn worker(rx: Receiver<Cmd>, tx: Sender<Ev>, ctx: egui::Context) {
    let mut device: Option<Connected> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(90)) {
            Ok(Cmd::Shutdown) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(cmd) => {
                if let Err(error) = handle(cmd, &mut device, &tx, &ctx) {
                    poll_backend(&mut device, &tx, &ctx);
                    emit(&tx, &ctx, Ev::Error(format!("{error:#}")));
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                poll_backend(&mut device, &tx, &ctx);
            }
        }
    }
}

fn poll_backend(device: &mut Option<Connected>, tx: &Sender<Ev>, ctx: &egui::Context) {
    let events = match device.as_mut() {
        Some(Connected::PodGo(dev)) => dev.poll_event(),
        _ => Vec::new(),
    };
    if !events.is_empty() {
        emit(tx, ctx, Ev::PedalChanged);
    }
}

fn device(device: &mut Option<Connected>) -> anyhow::Result<&mut Connected> {
    device
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("not connected: press Connect"))
}

fn emit_active(dev: &mut Connected, tx: &Sender<Ev>, ctx: &egui::Context) -> anyhow::Result<()> {
    let state = dev.active_state()?;
    emit(tx, ctx, Ev::State(state));
    match dev {
        Connected::PodGo(podgo) => {
            let preset = podgo.active_preset()?;
            emit(tx, ctx, Ev::PodGoPreset(preset));
        }
        Connected::Hx(hx) => {
            let view = hx.view()?;
            emit(tx, ctx, Ev::View(view));
        }
    }
    Ok(())
}

fn handle(
    cmd: Cmd,
    slot: &mut Option<Connected>,
    tx: &Sender<Ev>,
    ctx: &egui::Context,
) -> anyhow::Result<()> {
    match cmd {
        Cmd::Scan => {
            let devices = list_attached().unwrap_or_default();
            emit(tx, ctx, Ev::Devices(devices));
        }
        Cmd::Connect { product_id } => {
            let attached = list_attached()?;
            let detected = attached
                .iter()
                .find(|d| d.product_id == product_id)
                .or_else(|| attached.first())
                .ok_or_else(|| anyhow::anyhow!("no supported Line 6 device attached"))?
                .clone();
            let mut dev = Connected::open_detected(&detected)?;
            emit(
                tx,
                ctx,
                Ev::Connected {
                    family: dev.family(),
                    name: dev.name(),
                    product_id: dev.product_id(),
                },
            );
            let setlists = dev.list_setlists().unwrap_or_default();
            emit(tx, ctx, Ev::Setlists(setlists));
            if let Connected::PodGo(podgo) = &mut dev {
                if let Err(e) = podgo.open_event_channel() {
                    emit(tx, ctx, Ev::Status(format!("live sync unavailable: {e}")));
                }
            }
            emit_active(&mut dev, tx, ctx)?;
            let presets = dev.list_presets(0).unwrap_or_default();
            emit(tx, ctx, Ev::Presets(presets));
            *slot = Some(dev);
        }
        Cmd::Disconnect => {
            *slot = None;
            emit(tx, ctx, Ev::Status("disconnected".into()));
        }
        Cmd::RefreshPresets(setlist) => {
            let dev = device(slot)?;
            let presets = dev.list_presets(setlist)?;
            emit(tx, ctx, Ev::Presets(presets));
        }
        Cmd::ReadActive => {
            let dev = device(slot)?;
            emit_active(dev, tx, ctx)?;
        }
        Cmd::Recall {
            setlist,
            slot: index,
        } => {
            let dev = device(slot)?;
            dev.change_preset(setlist, index)?;
            emit(tx, ctx, Ev::Status(format!("recalled slot {index}")));
            emit_active(dev, tx, ctx)?;
        }
        Cmd::SendParam {
            block,
            model_slot,
            index,
            value,
        } => {
            let dev = device(slot)?;
            match dev {
                Connected::PodGo(podgo) => {
                    let ok = podgo.set_param_value(block, index, value.to_value())?;
                    emit(
                        tx,
                        ctx,
                        if ok {
                            Ev::Status(format!("param {index} sent"))
                        } else {
                            Ev::Error("pedal rejected the parameter".into())
                        },
                    );
                }
                Connected::Hx(hx) => {
                    let ok = hx.set_param(block, model_slot, index, value)?;
                    emit(
                        tx,
                        ctx,
                        if ok {
                            Ev::Status(format!("param {index} sent"))
                        } else {
                            Ev::Error("pedal rejected the parameter".into())
                        },
                    );
                }
            }
        }
        Cmd::WriteBlob { blob, block } => {
            let dev = device(slot)?;
            let podgo = dev
                .as_podgo_mut()
                .ok_or_else(|| anyhow::anyhow!("chain blob write is POD Go only"))?;
            let ok = podgo.write_chain_blob(&blob, block)?;
            emit(
                tx,
                ctx,
                if ok {
                    Ev::Status("chain written".into())
                } else {
                    Ev::Error("pedal rejected the chain blob".into())
                },
            );
        }
        Cmd::SetEnabled {
            slot: block,
            enabled,
        } => {
            let dev = device(slot)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow::anyhow!("direct bypass is HX-only"))?;
            let ok = hx.set_enabled(block as i64, enabled)?;
            emit(
                tx,
                ctx,
                if ok {
                    Ev::Status(format!(
                        "block {block} {}",
                        if enabled { "on" } else { "off" }
                    ))
                } else {
                    Ev::Error("pedal rejected bypass".into())
                },
            );
        }
        Cmd::SetModel { slot: block, model } => {
            let dev = device(slot)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow::anyhow!("model change is HX-only"))?;
            hx.set_model(block as i64, model)?;
            let view = hx.view()?;
            emit(tx, ctx, Ev::View(view));
            emit(tx, ctx, Ev::Status(format!("model {model} loaded")));
        }
        Cmd::ClearBlock { slot: block } => {
            let dev = device(slot)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow::anyhow!("clear is HX-only"))?;
            hx.clear_block(block as i64)?;
            let view = hx.view()?;
            emit(tx, ctx, Ev::View(view));
            emit(tx, ctx, Ev::Status(format!("block {block} cleared")));
        }
        Cmd::MoveBlock {
            from: block_from,
            to,
        } => {
            let dev = device(slot)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow::anyhow!("move is HX-only"))?;
            hx.move_block(block_from, to)?;
            let view = hx.view()?;
            emit(tx, ctx, Ev::View(view));
            emit(tx, ctx, Ev::Status("block moved".into()));
        }
        Cmd::Save {
            setlist,
            slot: index,
            name,
        } => {
            let dev = device(slot)?;
            let ok = dev.save_preset(setlist, index, &name)?;
            emit(
                tx,
                ctx,
                if ok {
                    Ev::Status(format!("saved to slot {index}"))
                } else {
                    Ev::Error("save failed".into())
                },
            );
        }
        Cmd::Snapshot(index) => {
            let dev = device(slot)?;
            let ok = dev.set_snapshot(index)?;
            emit(
                tx,
                ctx,
                if ok {
                    Ev::Status(format!("snapshot {}", index + 1))
                } else {
                    Ev::Error("snapshot rejected".into())
                },
            );
            if matches!(dev, Connected::Hx(_)) {
                emit_active(dev, tx, ctx)?;
            }
        }
        Cmd::RenamePreset {
            setlist,
            slot: index,
            name,
        } => {
            let dev = device(slot)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow::anyhow!("preset rename is HX-only"))?;
            hx.rename_preset(setlist, index, &name)?;
            emit(tx, ctx, Ev::Status(format!("renamed preset to {name:?}")));
            emit_active(dev, tx, ctx)?;
        }
        Cmd::RenameSnapshot { index, name } => {
            let dev = device(slot)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow::anyhow!("snapshot rename is HX-only"))?;
            hx.rename_snapshot(index, &name)?;
            emit(tx, ctx, Ev::Status(format!("renamed snapshot to {name:?}")));
            emit_active(dev, tx, ctx)?;
        }
        Cmd::SetTempo { bpm } => {
            let dev = device(slot)?;
            let hx = dev
                .as_hx_mut()
                .ok_or_else(|| anyhow::anyhow!("tempo edit is HX-only"))?;
            hx.set_tempo(bpm)?;
            emit(tx, ctx, Ev::Status(format!("tempo set to {bpm} BPM")));
            emit_active(dev, tx, ctx)?;
        }
        Cmd::Shutdown => {}
    }
    Ok(())
}
