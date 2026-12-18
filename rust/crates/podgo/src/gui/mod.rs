//! Line 6 editor GUI (egui): POD Go and HX / Helix families.
//!
//! USB runs on a worker thread. The UI only draws the device-neutral
//! [`PresetView`] (and keeps a POD Go `PresetEditor` for local edit features).

mod worker;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, RichText, Stroke, StrokeKind, Vec2,
};
use podgo_core::catalog;
use podgo_core::editor::{BYPASS_TARGETS, FS_COLOR_NAMES, Io, PresetEditor};
use podgo_core::hx::models_in_category;
use podgo_core::view::podgo_view;
use podgo_core::{
    BlockView, ChainItem, Detected, Family, ParamKind, ParamValue, ParamView, PresetEntry,
    PresetView,
};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use worker::{Cmd, Ev};

// --- palette ---------------------------------------------------------------

const BG: Color32 = Color32::from_rgb(17, 19, 23);
const PANEL: Color32 = Color32::from_rgb(23, 26, 31);
const CARD: Color32 = Color32::from_rgb(34, 38, 45);
const CARD_HOVER: Color32 = Color32::from_rgb(44, 49, 58);
const CARD_SELECTED: Color32 = Color32::from_rgb(45, 55, 68);
const BORDER: Color32 = Color32::from_rgb(55, 61, 72);
const TEXT: Color32 = Color32::from_rgb(232, 235, 240);
const MUTED: Color32 = Color32::from_rgb(148, 156, 168);
const ACCENT: Color32 = Color32::from_rgb(245, 166, 35);
const GOOD: Color32 = Color32::from_rgb(112, 201, 143);
const WARN: Color32 = Color32::from_rgb(242, 184, 92);
const ERROR: Color32 = Color32::from_rgb(240, 108, 108);

pub(crate) fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([980.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "OpenPODGo — POD Go & HX",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = Color32::from_rgb(13, 15, 18);
    visuals.faint_bg_color = CARD;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.override_text_color = Some(TEXT);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = WARN;
    visuals.error_fg_color = ERROR;
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(7);
    for (widget, fill) in [
        (&mut visuals.widgets.inactive, CARD),
        (&mut visuals.widgets.hovered, CARD_HOVER),
        (&mut visuals.widgets.active, ACCENT.gamma_multiply(0.35)),
        (&mut visuals.widgets.open, CARD_HOVER),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, BORDER);
        widget.fg_stroke = Stroke::new(1.0, TEXT);
        widget.corner_radius = CornerRadius::same(7);
    }
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 4.0);
        style.spacing.interact_size.y = 26.0;
    });
}

fn category_color(key: &str) -> Color32 {
    match key {
        "Amp" | "Preamp" => Color32::from_rgb(245, 158, 11),
        "AmpCab" => Color32::from_rgb(235, 125, 75),
        "Cab" => Color32::from_rgb(214, 122, 84),
        "Distortion" | "Dist" => Color32::from_rgb(239, 99, 99),
        "Dynamic" | "Dyn" => Color32::from_rgb(72, 187, 190),
        "Eq" | "EQ" => Color32::from_rgb(96, 165, 250),
        "Delay" => Color32::from_rgb(167, 139, 250),
        "Reverb" => Color32::from_rgb(56, 189, 248),
        "Modulation" | "Mod" => Color32::from_rgb(74, 222, 128),
        "PitchSynth" | "Pitch" => Color32::from_rgb(251, 146, 60),
        "Filter" => Color32::from_rgb(250, 204, 21),
        "Wah" => Color32::from_rgb(163, 230, 53),
        "ImpulseResponse" => Color32::from_rgb(125, 211, 252),
        "SendReturn" | "Send/Return" => Color32::from_rgb(192, 132, 252),
        "VolumePan" | "Vol" => Color32::from_rgb(156, 163, 175),
        "Looper" => Color32::from_rgb(244, 114, 182),
        _ => MUTED,
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut short: String = text.chars().take(max.saturating_sub(1)).collect();
        short.push('…');
        short
    }
}

fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.22))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.8)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).strong().size(11.0).color(color));
        });
}

fn button_filled(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(text)
                .strong()
                .color(Color32::from_rgb(24, 20, 12)),
        )
        .fill(ACCENT)
        .stroke(Stroke::new(1.0, ACCENT)),
    )
}

fn param_text(value: ParamValue) -> String {
    match value {
        ParamValue::Bool(b) => if b { "On" } else { "Off" }.to_string(),
        ParamValue::Int(n) => n.to_string(),
        ParamValue::Float(x) => format!("{x:.2}"),
    }
}

/// A UI event collected while drawing so no panel holds a mutable borrow of
/// `App` across egui closures.
#[derive(Clone)]
enum Action {
    LocalParam {
        slot: usize,
        index: usize,
        model_slot: i64,
        value: ParamValue,
    },
    SendParam {
        wire: i64,
        index: usize,
        model_slot: i64,
        value: ParamValue,
    },
    SetEnabled {
        slot: usize,
        enabled: bool,
    },
    Move {
        from: usize,
        to: usize,
    },
    Clear {
        slot: usize,
    },
    OpenPicker {
        slot: usize,
    },
    RevertModel {
        slot: usize,
        model_id: i64,
    },
    PodgoSwitchAssign {
        slot: usize,
        target: Option<String>,
    },
    PodgoSwitchMeta {
        slot: usize,
        target: String,
        label: String,
        color: i64,
    },
    PodgoControllerSet {
        slot: usize,
        param: usize,
        lo: f64,
        hi: f64,
    },
    PodgoControllerDel {
        slot: usize,
        param: usize,
    },
    LocalIoParam {
        io: Io,
        index: usize,
        value: ParamValue,
    },
    SendIoParam {
        io: Io,
        index: usize,
        value: ParamValue,
    },
}

enum PickerTarget {
    PodGoName(String),
    HxModel(u32),
}

struct App {
    tx: Sender<Cmd>,
    rx: Receiver<Ev>,
    devices: Vec<Detected>,
    device_sel: usize,
    connected: bool,
    family: Option<Family>,
    device_name: String,
    setlists: Vec<String>,
    setlist_sel: usize,
    presets: Vec<PresetEntry>,
    preset_filter: String,
    selected_preset: Option<usize>,
    state: Option<podgo_core::ActiveState>,
    /// POD Go local editing state.
    editor: Option<PresetEditor>,
    /// Device-neutral rendered preset.
    view: Option<PresetView>,
    selected_block: Option<usize>,
    picker_slot: Option<usize>,
    picker_search: String,
    save_setlist: usize,
    save_slot: i64,
    save_name: String,
    file_path: String,
    status: Vec<String>,
    dirty: bool,
    refresh_at: Option<Instant>,
    fs_block: Option<usize>,
    fs_label: String,
    fs_color: i64,
    show_log: bool,
    show_assignments: bool,
    show_rename_snapshot: bool,
    rename_snapshot_index: usize,
    rename_snapshot_name: String,
    show_tempo: bool,
    tempo_edit: f32,
    clipboard_pgp: Option<serde_json::Value>,
    model_revert: Option<(usize, i64)>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let (tx, rx) = worker::spawn(cc.egui_ctx.clone());
        let _ = tx.send(Cmd::Scan);
        Self {
            tx,
            rx,
            devices: Vec::new(),
            device_sel: 0,
            connected: false,
            family: None,
            device_name: String::new(),
            setlists: Vec::new(),
            setlist_sel: 0,
            presets: Vec::new(),
            preset_filter: String::new(),
            selected_preset: None,
            state: None,
            editor: None,
            view: None,
            selected_block: None,
            picker_slot: None,
            picker_search: String::new(),
            save_setlist: 0,
            save_slot: 0,
            save_name: "My Preset".into(),
            file_path: "preset.pgp".into(),
            status: vec!["Ready. Connect a POD Go or HX / Helix device.".into()],
            dirty: false,
            refresh_at: None,
            fs_block: None,
            fs_label: String::new(),
            fs_color: 0,
            show_log: false,
            show_assignments: false,
            show_rename_snapshot: false,
            rename_snapshot_index: 0,
            rename_snapshot_name: String::new(),
            show_tempo: false,
            tempo_edit: 120.0,
            clipboard_pgp: None,
            model_revert: None,
        }
    }

    fn log(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        log::info!("{msg}");
        if msg.starts_with("saved to slot") {
            self.dirty = false;
        }
        self.status.push(msg);
        if self.status.len() > 40 {
            self.status.remove(0);
        }
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    fn family(&self) -> Option<Family> {
        self.family
    }

    fn choose_selected(&mut self) {
        let Some(view) = &self.view else {
            self.selected_block = None;
            return;
        };
        if self
            .selected_block
            .is_some_and(|slot| view.find_block(slot).is_some())
        {
            return;
        }
        self.selected_block = view.blocks().next().map(|b| b.slot).or_else(|| {
            view.sections
                .iter()
                .flat_map(|s| s.items.iter())
                .find_map(|item| match item {
                    ChainItem::Empty { slot } => Some(*slot),
                    ChainItem::Block(_) => None,
                })
        });
    }

    fn sync_podgo_view(&mut self) {
        if let Some(editor) = &self.editor {
            if let Ok(preset) = editor.preset() {
                self.view = Some(podgo_view(&preset, editor));
                self.choose_selected();
            }
        }
    }

    fn reload(&mut self) {
        self.dirty = false;
        self.send(Cmd::ReadActive);
    }

    fn undo_redo(&mut self, undo: bool) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let changed = if undo { editor.undo() } else { editor.redo() };
        if changed {
            self.send_podgo_blob(None);
            self.sync_podgo_view();
            self.dirty = true;
        }
    }

    fn step_preset(&mut self, delta: isize) {
        if !self.connected || self.presets.is_empty() {
            return;
        }
        let current = self
            .state
            .as_ref()
            .and_then(|state| {
                (state.setlist as usize == self.setlist_sel).then(|| {
                    self.presets
                        .iter()
                        .position(|preset| preset.slot as i64 == state.slot)
                })?
            })
            .or(self.selected_preset)
            .unwrap_or(0);
        let next = (current as isize + delta).clamp(0, self.presets.len() as isize - 1) as usize;
        let entry = self.presets[next].clone();
        self.selected_preset = Some(next);
        self.send(Cmd::Recall {
            setlist: self.setlist_sel as i64,
            slot: entry.slot as i64,
        });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let redo_mods = egui::Modifiers {
            shift: true,
            ..egui::Modifiers::COMMAND
        };
        let redo = ctx.input_mut(|input| {
            input.consume_key(redo_mods, egui::Key::Z)
                || input.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)
        });
        let undo = ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Z));
        if undo {
            self.undo_redo(true);
        } else if redo {
            self.undo_redo(false);
        }
        if self.connected
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S))
        {
            self.save_now();
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::B)) {
            self.show_assignments = !self.show_assignments;
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::C)) {
            self.copy_preset();
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::V)) {
            self.paste_preset();
        }
    }

    fn copy_preset(&mut self) {
        let Some(editor) = self.editor.as_ref() else {
            self.log("error: no POD Go preset loaded to copy");
            return;
        };
        let name = if self.save_name.trim().is_empty() {
            "Preset".to_string()
        } else {
            self.save_name.trim().to_string()
        };
        match editor.to_pgp(&name) {
            Ok(pgp) => {
                self.clipboard_pgp = Some(pgp);
                self.log(format!("copied preset {name:?}"));
            }
            Err(error) => self.log(format!("error: copy failed: {error}")),
        }
    }

    fn paste_preset(&mut self) {
        if self.family == Some(Family::Hx) {
            self.log("error: preset paste is not supported for HX yet");
            return;
        }
        let Some(pgp) = self.clipboard_pgp.clone() else {
            self.log("error: nothing copied yet");
            return;
        };
        match PresetEditor::from_pgp(&pgp) {
            Ok((editor, warnings)) => {
                if self.family.is_none() {
                    self.family = Some(Family::PodGo);
                }
                self.editor = Some(editor);
                self.selected_block = None;
                self.fs_block = None;
                self.model_revert = None;
                self.sync_podgo_view();
                self.dirty = true;
                if warnings.is_empty() {
                    self.log("pasted preset into the edit buffer");
                } else {
                    self.log(format!(
                        "pasted with outside-catalog models: {}",
                        warnings.join(", ")
                    ));
                }
            }
            Err(error) => self.log(format!("error: paste failed: {error}")),
        }
    }

    fn send_podgo_blob(&mut self, block: Option<i64>) {
        if !self.connected {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        match editor.to_blob() {
            Ok(blob) => self.send(Cmd::WriteBlob { blob, block }),
            Err(e) => self.log(format!("encode failed: {e}")),
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Ev::Devices(list) => {
                    let selected_pid = self.devices.get(self.device_sel).map(|d| d.product_id);
                    self.devices = list;
                    self.device_sel = selected_pid
                        .and_then(|pid| self.devices.iter().position(|d| d.product_id == pid))
                        .unwrap_or(0);
                }
                Ev::Connected {
                    family,
                    name,
                    product_id,
                } => {
                    self.connected = true;
                    self.family = Some(family);
                    self.device_name = name.clone();
                    self.editor = None;
                    self.view = None;
                    self.presets.clear();
                    self.selected_preset = None;
                    self.selected_block = None;
                    self.state = None;
                    self.dirty = false;
                    self.picker_slot = None;
                    self.fs_block = None;
                    self.model_revert = None;
                    self.log(format!("Connected {} ({})", name, family.label()));
                    self.log(format!("USB device {:04x}:{:04x}", 0x0e41, product_id));
                }
                Ev::Setlists(names) => {
                    self.setlists = names;
                    if self.setlists.is_empty() {
                        self.setlists = vec!["Presets".into()];
                    }
                    self.setlist_sel = self.setlist_sel.min(self.setlists.len() - 1);
                    self.save_setlist = self.save_setlist.min(self.setlists.len() - 1);
                }
                Ev::Presets(list) => {
                    self.presets = list;
                    self.selected_preset = None;
                }
                Ev::State(state) => {
                    if !self.dirty {
                        self.save_name = state.name.clone();
                    }
                    self.state = Some(state);
                }
                Ev::PodGoPreset(preset) => {
                    if self.family == Some(Family::PodGo) {
                        self.editor = Some(PresetEditor::new(preset));
                        self.sync_podgo_view();
                        self.model_revert = None;
                    }
                }
                Ev::View(view) => {
                    if self.family == Some(Family::Hx) {
                        self.editor = None;
                        self.view = Some(view);
                        self.choose_selected();
                    }
                }
                Ev::PedalChanged => {
                    if self.dirty {
                        self.log("Pedal changed; local edits kept.");
                    } else {
                        self.refresh_at = Some(Instant::now() + Duration::from_millis(180));
                    }
                }
                Ev::Status(msg) => self.log(msg),
                Ev::Error(msg) => self.log(format!("error: {msg}")),
            }
        }
        if let Some(at) = self.refresh_at {
            if Instant::now() >= at {
                self.refresh_at = None;
                self.send(Cmd::ReadActive);
            }
        }
    }

    fn set_local_param(&mut self, slot: usize, index: usize, model_slot: i64, value: ParamValue) {
        if let Some(view) = self.view.as_mut() {
            if let Some(block) = view.find_block_mut(slot) {
                if model_slot == 0 {
                    if let Some(p) = block.params.iter_mut().find(|p| p.index == index) {
                        p.value = value;
                    }
                } else if let Some(paired) = &mut block.paired {
                    if let Some(p) = paired.params.iter_mut().find(|p| p.index == index) {
                        p.value = value;
                    }
                }
            }
        }
        if self.family == Some(Family::PodGo) {
            if let Some(editor) = self.editor.as_mut() {
                if let Err(e) = editor.set_param(slot, index, &value.to_value()) {
                    self.log(format!("edit failed: {e}"));
                    return;
                }
            }
            self.sync_podgo_view();
        }
        self.dirty = true;
    }

    fn do_bypass(&mut self, slot: usize, enabled: bool) {
        match self.family {
            Some(Family::PodGo) => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                if let Err(e) = editor.set_bypass(slot, enabled) {
                    self.log(format!("bypass failed: {e}"));
                    return;
                }
                self.send_podgo_blob(None);
                self.sync_podgo_view();
                self.dirty = true;
            }
            Some(Family::Hx) => {
                if let Some(view) = self.view.as_mut() {
                    if let Some(block) = view.find_block_mut(slot) {
                        block.enabled = enabled;
                    }
                }
                self.send(Cmd::SetEnabled { slot, enabled });
                self.dirty = true;
            }
            None => {}
        }
    }

    fn do_move(&mut self, from: usize, to: usize) {
        match self.family {
            Some(Family::PodGo) => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                if let Err(e) = editor.move_block(from, to) {
                    self.log(format!("move failed: {e}"));
                    return;
                }
                self.send_podgo_blob(None);
                self.sync_podgo_view();
                self.selected_block = Some(to);
                self.dirty = true;
            }
            Some(Family::Hx) => {
                self.selected_block = Some(to);
                self.send(Cmd::MoveBlock { from, to });
                self.dirty = true;
            }
            None => {}
        }
    }

    fn do_clear(&mut self, slot: usize) {
        match self.family {
            Some(Family::PodGo) => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                if let Err(e) = editor.clear_slot(slot) {
                    self.log(format!("clear failed: {e}"));
                    return;
                }
                self.send_podgo_blob(None);
                self.selected_block = None;
                self.sync_podgo_view();
                self.dirty = true;
            }
            Some(Family::Hx) => {
                self.selected_block = None;
                self.send(Cmd::ClearBlock { slot });
                self.dirty = true;
            }
            None => {}
        }
    }

    fn save_now(&mut self) {
        if !self.connected {
            self.log("error: not connected");
            return;
        }
        if self.family == Some(Family::PodGo) {
            self.send_podgo_blob(None);
        }
        let setlist = self.save_setlist.min(self.setlists.len().saturating_sub(1)) as i64;
        self.send(Cmd::Save {
            setlist,
            slot: self.save_slot,
            name: self.save_name.clone(),
        });
    }

    fn apply_action(&mut self, action: Action) {
        match action {
            Action::LocalParam {
                slot,
                index,
                model_slot,
                value,
            } => self.set_local_param(slot, index, model_slot, value),
            Action::SendParam {
                wire,
                index,
                model_slot,
                value,
            } => {
                self.send(Cmd::SendParam {
                    block: wire,
                    model_slot,
                    index: index as i64,
                    value,
                });
            }
            Action::SetEnabled { slot, enabled } => self.do_bypass(slot, enabled),
            Action::Move { from, to } => self.do_move(from, to),
            Action::Clear { slot } => self.do_clear(slot),
            Action::OpenPicker { slot } => {
                self.picker_slot = Some(slot);
                self.picker_search.clear();
            }
            Action::RevertModel { slot, model_id } => match self.family {
                Some(Family::PodGo) => {
                    let Some(name) = catalog::catalog()
                        .by_wire(model_id)
                        .map(|info| info.name.clone())
                    else {
                        self.log(format!("error: model {model_id} is not in the catalog"));
                        return;
                    };
                    let Some(editor) = self.editor.as_mut() else {
                        return;
                    };
                    if let Err(error) = editor.swap_model(slot, &name) {
                        self.log(format!("revert model failed: {error}"));
                        return;
                    }
                    let wire = editor.block_index(slot).ok();
                    self.send_podgo_blob(wire);
                    self.sync_podgo_view();
                    self.dirty = true;
                    self.model_revert = None;
                    self.log(format!("reverted model to {name}"));
                }
                Some(Family::Hx) => {
                    let Ok(model) = u32::try_from(model_id) else {
                        self.log("error: invalid revert model id");
                        return;
                    };
                    self.send(Cmd::SetModel { slot, model });
                    self.dirty = true;
                    self.model_revert = None;
                }
                None => {}
            },
            Action::PodgoSwitchAssign { slot, target } => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                let result = match target {
                    Some(target) => editor.set_bypass_assign(slot, &target),
                    None => editor.clear_bypass_assign(slot),
                };
                match result {
                    Ok(()) => {
                        self.fs_block = None;
                        self.send_podgo_blob(None);
                        self.sync_podgo_view();
                        self.dirty = true;
                    }
                    Err(e) => self.log(format!("switch assignment: {e}")),
                }
            }
            Action::PodgoSwitchMeta {
                slot,
                target,
                label,
                color,
            } => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                let label_ok = editor.set_fs_label_for(&target, &label).is_ok();
                let color_ok = editor.set_fs_color_index_for(&target, color).is_ok();
                if label_ok && color_ok {
                    let _ = slot;
                    self.send_podgo_blob(None);
                    self.sync_podgo_view();
                    self.dirty = true;
                } else {
                    self.log("switch label/color edit failed");
                }
            }
            Action::PodgoControllerSet {
                slot,
                param,
                lo,
                hi,
            } => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                match editor.set_controller_min_max(slot, param, lo, hi) {
                    Ok(()) => {
                        self.send_podgo_blob(None);
                        self.sync_podgo_view();
                        self.dirty = true;
                    }
                    Err(e) => self.log(format!("controller: {e}")),
                }
            }
            Action::PodgoControllerDel { slot, param } => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                match editor.clear_controller_assign(slot, param) {
                    Ok(()) => {
                        self.send_podgo_blob(None);
                        self.sync_podgo_view();
                        self.dirty = true;
                    }
                    Err(e) => self.log(format!("controller: {e}")),
                }
            }
            Action::LocalIoParam { io, index, value } => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                if let Err(e) = editor.set_io_param(io, index, &value.to_value()) {
                    self.log(format!("I/O edit failed: {e}"));
                    return;
                }
                self.sync_podgo_view();
                self.dirty = true;
            }
            Action::SendIoParam { io, index, value } => {
                let Some(editor) = self.editor.as_ref() else {
                    return;
                };
                match editor.io_block_index(io) {
                    Ok(wire) => self.send(Cmd::SendParam {
                        block: wire,
                        model_slot: 0,
                        index: index as i64,
                        value,
                    }),
                    Err(e) => self.log(format!("I/O send failed: {e}")),
                }
            }
        }
    }

    fn apply_actions(&mut self, actions: Vec<Action>) {
        for action in actions {
            self.apply_action(action);
        }
    }

    fn podgo_pick_model(&mut self, slot: usize, name: &str) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let previous = editor.model_id(slot);
        if let Err(e) = editor.swap_model(slot, name) {
            self.log(format!("model change failed: {e}"));
            return;
        }
        self.model_revert = previous.map(|id| (slot, id));
        let wire = editor.block_index(slot).ok();
        self.send_podgo_blob(wire);
        self.sync_podgo_view();
        self.dirty = true;
        self.log(format!("model changed to {name}"));
    }

    // --- top bar -----------------------------------------------------------

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let snapshots = self
            .view
            .as_ref()
            .map(|v| (v.snapshots.clone(), v.current_snapshot));
        let mut connect = false;
        let mut scan = false;
        let mut disconnect = false;
        let mut reload = false;
        let mut write_chain = false;
        let mut save = false;
        let mut snapshot_click: Option<usize> = None;
        let mut device_sel = self.device_sel;
        let mut menu_import = false;
        let mut menu_export = false;
        let mut menu_undo = false;
        let mut menu_redo = false;
        let mut menu_assignments = false;
        let mut menu_copy = false;
        let mut menu_paste = false;
        let can_undo = self.editor.as_ref().is_some_and(|editor| editor.can_undo());
        let can_redo = self.editor.as_ref().is_some_and(|editor| editor.can_redo());
        let connected = self.connected;
        let has_presets = !self.presets.is_empty();

        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("Import .pgp…").clicked() {
                    menu_import = true;
                    ui.close();
                }
                if ui.button("Export .pgp…").clicked() {
                    menu_export = true;
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(connected, egui::Button::new("Save to slot"))
                    .clicked()
                {
                    save = true;
                    ui.close();
                }
            });
            ui.menu_button("Edit", |ui| {
                if ui.button("Copy preset\tCtrl+C").clicked() {
                    menu_copy = true;
                    ui.close();
                }
                if ui
                    .add_enabled(
                        self.clipboard_pgp.is_some(),
                        egui::Button::new("Paste preset\tCtrl+V"),
                    )
                    .clicked()
                {
                    menu_paste = true;
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(can_undo, egui::Button::new("Undo\tCtrl+Z"))
                    .clicked()
                {
                    menu_undo = true;
                    ui.close();
                }
                if ui
                    .add_enabled(can_redo, egui::Button::new("Redo\tCtrl+Shift+Z"))
                    .clicked()
                {
                    menu_redo = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("Bypass & Controllers\tCtrl+B").clicked() {
                    menu_assignments = true;
                    ui.close();
                }
            });
            ui.menu_button("Device", |ui| {
                if ui
                    .add_enabled(!connected, egui::Button::new("Scan"))
                    .clicked()
                {
                    scan = true;
                    ui.close();
                }
                if ui
                    .add_enabled(connected, egui::Button::new("Reload preset"))
                    .clicked()
                {
                    reload = true;
                    ui.close();
                }
                if ui
                    .add_enabled(connected, egui::Button::new("Disconnect"))
                    .clicked()
                {
                    disconnect = true;
                    ui.close();
                }
            });
        });
        if menu_import {
            self.pick_import_pgp();
        }
        if menu_export {
            self.pick_export_pgp();
        }
        if menu_copy {
            self.copy_preset();
        }
        if menu_paste {
            self.paste_preset();
        }
        if menu_undo {
            self.undo_redo(true);
        }
        if menu_redo {
            self.undo_redo(false);
        }
        if menu_assignments {
            self.show_assignments = !self.show_assignments;
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new("OpenPODGo").size(20.0).strong().color(TEXT));
            ui.label(
                RichText::new("POD Go  /  HX & Helix")
                    .size(11.0)
                    .color(MUTED),
            );
            if let Some(family) = self.family() {
                if self.connected {
                    let color = match family {
                        Family::PodGo => Color32::from_rgb(86, 180, 233),
                        Family::Hx => ACCENT,
                    };
                    badge(ui, family.label(), color);
                }
            }
            ui.separator();
            if !self.connected {
                if self.devices.is_empty() {
                    ui.label(RichText::new("No supported device detected").color(MUTED));
                } else {
                    let selected_text = self
                        .devices
                        .get(device_sel)
                        .map(|d| format!("{} ({})", d.name, d.family.label()))
                        .unwrap_or_else(|| "Device".into());
                    egui::ComboBox::from_id_salt("device_select")
                        .selected_text(selected_text)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (i, d) in self.devices.iter().enumerate() {
                                ui.selectable_value(
                                    &mut device_sel,
                                    i,
                                    format!("{} ({})", d.name, d.family.label()),
                                );
                            }
                        });
                }
                if ui.button("Scan").clicked() {
                    scan = true;
                }
                let can_connect = !self.devices.is_empty();
                ui.add_enabled_ui(can_connect, |ui| {
                    if button_filled(ui, "Connect").clicked() {
                        connect = true;
                    }
                });
            } else {
                ui.label(RichText::new(&self.device_name).strong().color(TEXT));
                ui.add_enabled_ui(has_presets, |ui| {
                    if ui.button("Prev").clicked() {
                        self.step_preset(-1);
                    }
                    if ui.button("Next").clicked() {
                        self.step_preset(1);
                    }
                });
                if ui.button("Reload").clicked() {
                    reload = true;
                }
                if self.family == Some(Family::PodGo) && ui.button("Write chain").clicked() {
                    write_chain = true;
                }
                if button_filled(ui, "Save").clicked() {
                    save = true;
                }
                if ui.button("Disconnect").clicked() {
                    disconnect = true;
                }
            }
        });

        let mut rename_snapshot = false;
        if let Some((list, current)) = &snapshots {
            if !list.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Snapshots").size(11.0).color(MUTED));
                    for (i, snap) in list.iter().enumerate() {
                        let name = if snap.name.is_empty() {
                            format!("S{}", i + 1)
                        } else {
                            truncate(&snap.name, 16)
                        };
                        let label = format!("{}  {}", i + 1, name);
                        if ui
                            .selectable_label(i == *current, RichText::new(label).size(12.0))
                            .clicked()
                        {
                            snapshot_click = Some(i);
                        }
                    }
                    let can_rename_snapshot = (self.connected && self.family == Some(Family::Hx))
                        || (self.family == Some(Family::PodGo) && self.editor.is_some());
                    if can_rename_snapshot && ui.small_button("Rename").clicked() {
                        rename_snapshot = true;
                    }
                });
            }
        }
        if rename_snapshot {
            if let Some((list, current)) = &snapshots {
                self.rename_snapshot_index = *current;
                self.rename_snapshot_name = list
                    .get(*current)
                    .map(|snapshot| snapshot.name.clone())
                    .unwrap_or_default();
                self.show_rename_snapshot = true;
            }
        }

        let mut open_tempo: Option<f32> = None;
        if let Some(state) = &self.state {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Active: setlist {} · slot {} · {}",
                        state.setlist, state.slot, state.name
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
                if let Some(view) = &self.view {
                    if let Some(tempo) = view.tempo {
                        ui.label(
                            RichText::new(format!("·  {:.1} BPM", tempo))
                                .size(11.0)
                                .color(MUTED),
                        );
                        if self.connected
                            && self.family == Some(Family::Hx)
                            && ui.small_button("Tempo…").clicked()
                        {
                            open_tempo = Some(tempo);
                        }
                    }
                }
            });
        }
        if let Some(tempo) = open_tempo {
            self.tempo_edit = tempo;
            self.show_tempo = true;
        }

        // Process actions after drawing to keep borrows simple.
        if scan {
            self.send(Cmd::Scan);
        }
        self.device_sel = device_sel;
        if connect {
            if let Some(d) = self.devices.get(self.device_sel) {
                self.send(Cmd::Connect {
                    product_id: d.product_id,
                });
            }
        }
        if disconnect {
            self.send(Cmd::Disconnect);
            self.connected = false;
            self.family = None;
            self.editor = None;
            self.view = None;
            self.state = None;
            self.presets.clear();
            self.dirty = false;
            self.log("Disconnected.");
        }
        if reload {
            self.reload();
        }
        if write_chain {
            self.send_podgo_blob(None);
        }
        if save {
            self.save_now();
        }
        if let Some(i) = snapshot_click {
            self.send(Cmd::Snapshot(i as i64));
            if self.family == Some(Family::PodGo) {
                if let Some(view) = self.view.as_mut() {
                    view.current_snapshot = i;
                }
            }
        }
    }

    // --- preset browser ----------------------------------------------------

    fn render_presets(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(RichText::new("Presets").size(18.0).color(TEXT));
            if !self.presets.is_empty() {
                ui.label(
                    RichText::new(format!("{}", self.presets.len()))
                        .size(11.0)
                        .color(MUTED),
                );
            }
        });
        ui.add_space(2.0);

        if !self.connected {
            ui.label(
                RichText::new("Connect a device to browse setlists and presets.")
                    .size(12.0)
                    .color(MUTED),
            );
            return;
        }

        let mut setlist = self.setlist_sel;
        let mut refresh = false;
        ui.horizontal(|ui| {
            let selected_text = self
                .setlists
                .get(setlist)
                .cloned()
                .unwrap_or_else(|| "Setlist".into());
            egui::ComboBox::from_id_salt("setlist_select")
                .selected_text(selected_text)
                .width(190.0)
                .show_ui(ui, |ui| {
                    for (i, name) in self.setlists.iter().enumerate() {
                        ui.selectable_value(&mut setlist, i, name);
                    }
                });
            if ui.button("Load").clicked() {
                refresh = true;
            }
        });
        if setlist != self.setlist_sel {
            self.setlist_sel = setlist;
            refresh = true;
        }
        if refresh {
            self.send(Cmd::RefreshPresets(self.setlist_sel));
            self.selected_preset = None;
        }

        ui.add(
            egui::TextEdit::singleline(&mut self.preset_filter)
                .hint_text("Filter presets…")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(2.0);

        let needle = self.preset_filter.to_lowercase();
        let mut recall: Option<i64> = None;
        egui::ScrollArea::vertical()
            .id_salt("preset_list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.presets.is_empty() {
                    ui.label(
                        RichText::new("No presets loaded. Press Load.")
                            .size(12.0)
                            .color(MUTED),
                    );
                    return;
                }
                for (i, preset) in self.presets.iter().enumerate() {
                    if !needle.is_empty() && !preset.name.to_lowercase().contains(&needle) {
                        continue;
                    }
                    let active = self.state.as_ref().is_some_and(|s| {
                        s.setlist as usize == self.setlist_sel && s.slot == preset.slot as i64
                    });
                    let selected = self.selected_preset == Some(i);
                    let text = format!("{:3}  {}", preset.slot, truncate(&preset.name, 24));
                    let color = if active {
                        ACCENT
                    } else if selected {
                        TEXT
                    } else {
                        MUTED
                    };
                    let response =
                        ui.selectable_label(selected, RichText::new(text).size(12.5).color(color));
                    if response.clicked() {
                        self.selected_preset = Some(i);
                    }
                    if response.double_clicked() {
                        recall = Some(preset.slot as i64);
                    }
                    if active {
                        response.on_hover_text("Active preset");
                    }
                }
            });

        if let Some(slot) = recall {
            self.dirty = false;
            self.send(Cmd::Recall {
                setlist: self.setlist_sel as i64,
                slot,
            });
        }
    }

    // --- chain -------------------------------------------------------------

    fn render_chain(&mut self, ui: &mut egui::Ui) {
        let Some(view) = self.view.clone() else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new(if self.connected {
                        "Reading the active preset…"
                    } else {
                        "Connect a POD Go or HX / Helix device to begin."
                    })
                    .size(14.0)
                    .color(MUTED),
                );
            });
            return;
        };

        let mut selected = self.selected_block;
        let mut move_request: Option<(usize, usize)> = None;
        let mut toggle_request: Option<(usize, bool)> = None;
        ui.horizontal(|ui| {
            ui.heading(RichText::new("Signal chain").size(18.0).color(TEXT));
            ui.label(
                RichText::new(format!("{} blocks", view.blocks().count()))
                    .size(11.0)
                    .color(MUTED),
            );
            if self.dirty {
                badge(ui, "MODIFIED", WARN);
            }
        });
        ui.add_space(4.0);

        let dragging = egui::DragAndDrop::payload::<usize>(ui.ctx()).map(|slot| *slot);
        let pointer = ui.ctx().pointer_interact_pos();
        let released = ui.input(|input| input.pointer.any_released());
        let mut hover_target: Option<usize> = None;

        egui::ScrollArea::vertical()
            .id_salt("chain_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if view.sections.is_empty() {
                    ui.label(RichText::new("This preset has no blocks.").color(MUTED));
                    return;
                }
                for section in &view.sections {
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&section.label)
                                .size(11.5)
                                .strong()
                                .color(MUTED),
                        );
                    });
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        for item in &section.items {
                            match item {
                                ChainItem::Empty { slot } => {
                                    if empty_card(ui, selected == Some(*slot)).clicked() {
                                        selected = Some(*slot);
                                    }
                                }
                                ChainItem::Block(block) => {
                                    let response =
                                        block_card(ui, block, selected == Some(block.slot));
                                    if response.dragged() {
                                        egui::DragAndDrop::set_payload(ui.ctx(), block.slot);
                                    }
                                    if response.clicked() {
                                        selected = Some(block.slot);
                                    }
                                    if response.double_clicked() {
                                        selected = Some(block.slot);
                                        toggle_request = Some((block.slot, !block.enabled));
                                    }
                                    if let (Some(from), Some(pos)) = (dragging, pointer) {
                                        if from != block.slot && response.rect.contains(pos) {
                                            hover_target = Some(block.slot);
                                            let x = if pos.x < response.rect.center().x {
                                                response.rect.left()
                                            } else {
                                                response.rect.right()
                                            };
                                            ui.painter().line_segment(
                                                [
                                                    Pos2::new(x, response.rect.top() - 4.0),
                                                    Pos2::new(x, response.rect.bottom() + 4.0),
                                                ],
                                                Stroke::new(2.5, ACCENT),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });

        if released {
            if let (Some(from), Some(to)) = (dragging, hover_target) {
                if from != to {
                    move_request = Some((from, to));
                }
            }
            if dragging.is_some() {
                egui::DragAndDrop::clear_payload(ui.ctx());
            }
        }
        self.selected_block = selected;
        if let Some((from, to)) = move_request {
            self.do_move(from, to);
        }
        if let Some((slot, enabled)) = toggle_request {
            self.do_bypass(slot, enabled);
        }
    }

    // --- inspector ---------------------------------------------------------

    fn render_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(view) = self.view.clone() else {
            ui.label(RichText::new("Nothing selected.").size(13.0).color(MUTED));
            return;
        };
        let Some(slot) = self.selected_block else {
            ui.label(RichText::new("Select a block in the chain.").color(MUTED));
            return;
        };
        let Some(block) = view.find_block(slot).cloned() else {
            ui.add_space(10.0);
            ui.label(RichText::new("Empty slot").size(17.0).strong().color(TEXT));
            ui.label(
                RichText::new("Choose a block to edit, or use a block's Model action.")
                    .size(12.0)
                    .color(MUTED),
            );
            return;
        };

        let up = view.neighbour(slot, -1);
        let down = view.neighbour(slot, 1);
        let mut actions: Vec<Action> = Vec::new();

        ui.horizontal(|ui| {
            let color = category_color(&block.category_key);
            badge(ui, &block.category, color);
            ui.label(
                RichText::new(&block.model_name)
                    .size(19.0)
                    .strong()
                    .color(TEXT),
            );
        });
        ui.label(
            RichText::new(format!(
                "slot {}  ·  model id {}  ·  {}",
                block.slot, block.model_id, block.category
            ))
            .size(11.0)
            .color(MUTED),
        );
        ui.add_space(4.0);

        let mut enabled = block.enabled;
        let revert = self
            .model_revert
            .filter(|(revert_slot, _)| *revert_slot == block.slot);
        ui.horizontal(|ui| {
            if ui.checkbox(&mut enabled, "Enabled").changed() {
                actions.push(Action::SetEnabled {
                    slot: block.slot,
                    enabled,
                });
            }
            ui.separator();
            ui.add_enabled_ui(up.is_some(), |ui| {
                if ui.button("Up").clicked() {
                    if let Some(to) = up {
                        actions.push(Action::Move {
                            from: block.slot,
                            to,
                        });
                    }
                }
            });
            ui.add_enabled_ui(down.is_some(), |ui| {
                if ui.button("Down").clicked() {
                    if let Some(to) = down {
                        actions.push(Action::Move {
                            from: block.slot,
                            to,
                        });
                    }
                }
            });
            let can_pick = !(self.family == Some(Family::Hx) && block.paired.is_some());
            ui.add_enabled_ui(can_pick, |ui| {
                if ui.button("Change model").clicked() {
                    actions.push(Action::OpenPicker { slot: block.slot });
                }
            });
            if ui.button("Clear").clicked() {
                actions.push(Action::Clear { slot: block.slot });
            }
            if let Some((_, model_id)) = revert {
                if ui.button("Revert model").clicked() {
                    actions.push(Action::RevertModel {
                        slot: block.slot,
                        model_id,
                    });
                }
            }
        });

        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("inspector_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if block.params.is_empty() {
                    ui.label(RichText::new("No parameters.").color(MUTED));
                } else {
                    ui.label(RichText::new("Parameters").size(13.0).strong().color(MUTED));
                    render_param_rows(ui, &block.params, block.slot, block.wire, &mut actions);
                }
                if let Some(paired) = &block.paired {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Cab: {}", paired.name))
                            .size(13.0)
                            .strong()
                            .color(MUTED),
                    );
                    render_param_rows(ui, &paired.params, block.slot, block.wire, &mut actions);
                }

                if self.family == Some(Family::PodGo) {
                    self.podgo_extras(ui, slot, &block, &mut actions);
                    if !view.input_params.is_empty() {
                        ui.add_space(6.0);
                        ui.collapsing("Input parameters", |ui| {
                            render_io_rows(ui, Io::Input, &view.input_params, &mut actions);
                        });
                    }
                    if !view.output_params.is_empty() {
                        ui.collapsing("Output parameters", |ui| {
                            render_io_rows(ui, Io::Output, &view.output_params, &mut actions);
                        });
                    }
                }
            });

        self.apply_actions(actions);
    }

    fn podgo_extras(
        &mut self,
        ui: &mut egui::Ui,
        slot: usize,
        block: &BlockView,
        actions: &mut Vec<Action>,
    ) {
        ui.add_space(6.0);
        ui.separator();

        let current = self
            .editor
            .as_ref()
            .and_then(|e| e.bypass_assignments().get(&slot).cloned());
        let mut chosen = current.clone().unwrap_or_else(|| "None".into());
        let mut assign_now = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Bypass switch").size(12.0).color(MUTED));
            egui::ComboBox::from_id_salt("bypass_switch")
                .selected_text(&chosen)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut chosen, "None".into(), "None");
                    for target in BYPASS_TARGETS {
                        ui.selectable_value(&mut chosen, target.to_string(), target);
                    }
                });
            if chosen != current.clone().unwrap_or_else(|| "None".into()) {
                assign_now = true;
            }
        });
        if assign_now {
            actions.push(Action::PodgoSwitchAssign {
                slot,
                target: (chosen != "None").then_some(chosen),
            });
            return;
        }

        if let Some(target) = current {
            if self.fs_block != Some(slot) {
                if let Some(editor) = &self.editor {
                    self.fs_label = editor.footswitch_label_for(slot).unwrap_or_default();
                    self.fs_color = editor.footswitch_color_index_for(slot);
                }
                self.fs_block = Some(slot);
            }
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{target} label"))
                        .size(12.0)
                        .color(MUTED),
                );
                ui.add(egui::TextEdit::singleline(&mut self.fs_label).desired_width(130.0));
                let color_name = FS_COLOR_NAMES
                    .get(self.fs_color as usize)
                    .copied()
                    .unwrap_or("Auto")
                    .to_string();
                egui::ComboBox::from_id_salt("fs_color")
                    .selected_text(color_name)
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for (i, name) in FS_COLOR_NAMES.iter().enumerate() {
                            ui.selectable_value(&mut self.fs_color, i as i64, *name);
                        }
                    });
                if ui.button("Apply switch").clicked() {
                    actions.push(Action::PodgoSwitchMeta {
                        slot,
                        target: target.clone(),
                        label: self.fs_label.clone(),
                        color: self.fs_color,
                    });
                }
            });
        }

        // Controller assignments on the selected block's parameters.
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let mut controller_rows = Vec::new();
        for (i, param) in block.params.iter().enumerate() {
            if let Some(num) = editor.controller_assignment(slot, i) {
                let (lo, hi) = editor.controller_min_max(slot, i).unwrap_or((0.0, 1.0));
                controller_rows.push((i, param.name.clone(), num.as_i64().unwrap_or(0), lo, hi));
            }
        }
        if !controller_rows.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Controllers")
                    .size(12.0)
                    .strong()
                    .color(MUTED),
            );
            for (i, name, num, lo, hi) in controller_rows {
                let mut lo = lo;
                let mut hi = hi;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Ctrl {num} · {name}"))
                            .size(11.5)
                            .color(TEXT),
                    );
                    ui.add(egui::DragValue::new(&mut lo).speed(0.01).max_decimals(3));
                    ui.add(egui::DragValue::new(&mut hi).speed(0.01).max_decimals(3));
                    if ui.small_button("Set").clicked() {
                        actions.push(Action::PodgoControllerSet {
                            slot,
                            param: i,
                            lo,
                            hi,
                        });
                    }
                    if ui.small_button("Del").clicked() {
                        actions.push(Action::PodgoControllerDel { slot, param: i });
                    }
                });
            }
        }
    }

    fn render_tempo_window(&mut self, ctx: &egui::Context) {
        if !self.show_tempo {
            return;
        }
        let mut open = true;
        let mut apply = false;
        egui::Window::new("Set tempo")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("BPM").color(MUTED));
                    ui.add(
                        egui::DragValue::new(&mut self.tempo_edit)
                            .range(40.0..=240.0)
                            .speed(1.0),
                    );
                });
                ui.add_space(4.0);
                if button_filled(ui, "Set tempo").clicked() {
                    apply = true;
                }
            });
        if apply {
            self.send(Cmd::SetTempo {
                bpm: self.tempo_edit,
            });
            self.show_tempo = false;
        } else if !open {
            self.show_tempo = false;
        }
    }

    fn render_rename_snapshot_window(&mut self, ctx: &egui::Context) {
        if !self.show_rename_snapshot {
            return;
        }
        let mut open = true;
        let mut apply = false;
        egui::Window::new("Rename snapshot")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!("Snapshot {}", self.rename_snapshot_index + 1))
                        .size(12.0)
                        .color(MUTED),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.rename_snapshot_name)
                        .hint_text("Snapshot name")
                        .desired_width(260.0),
                );
                ui.add_space(4.0);
                if button_filled(ui, "Rename").clicked() {
                    apply = true;
                }
            });
        if apply && !self.rename_snapshot_name.trim().is_empty() {
            let index = self.rename_snapshot_index;
            let name = self.rename_snapshot_name.trim().to_string();
            match self.family {
                Some(Family::PodGo) => {
                    let result = self
                        .editor
                        .as_mut()
                        .ok_or_else(|| "no POD Go preset loaded".to_string())
                        .and_then(|editor| {
                            editor
                                .rename_snapshot(index, &name)
                                .map_err(|error| error.to_string())
                        });
                    match result {
                        Ok(()) => {
                            self.send_podgo_blob(None);
                            self.sync_podgo_view();
                            self.dirty = true;
                            self.log(format!("renamed snapshot {} to {name:?}", index + 1));
                            self.show_rename_snapshot = false;
                        }
                        Err(error) => self.log(format!("error: rename snapshot: {error}")),
                    }
                }
                _ => {
                    self.send(Cmd::RenameSnapshot { index, name });
                    self.show_rename_snapshot = false;
                }
            }
        } else {
            self.show_rename_snapshot = open;
        }
    }

    // --- bypass/controller overview ---------------------------------------

    fn render_assignments_window(&mut self, ctx: &egui::Context) {
        if !self.show_assignments {
            return;
        }
        let mut open = true;
        let mut select: Option<usize> = None;
        let mut pending: Option<Action> = None;
        egui::Window::new("Bypass & Controllers")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(560.0)
            .show(ctx, |ui| {
                match self.family() {
                    Some(Family::PodGo) => {
                        let Some(view) = self.view.as_ref() else {
                            ui.label(RichText::new("Reading preset…").color(MUTED));
                            return;
                        };
                        let Some(editor) = self.editor.as_ref() else {
                            return;
                        };
                        let bypass = editor.bypass_assignments();
                        let mut any = false;
                        for block in view.blocks() {
                            if let Some(target) = bypass.get(&block.slot) {
                                any = true;
                                let label =
                                    editor.footswitch_label_for(block.slot).unwrap_or_default();
                                let color = FS_COLOR_NAMES
                                    .get(editor.footswitch_color_index_for(block.slot) as usize)
                                    .copied()
                                    .unwrap_or("Auto");
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{:2}  {}",
                                            block.slot, block.model_name
                                        ))
                                        .size(12.0)
                                        .color(TEXT),
                                    );
                                    badge(ui, "BYPASS", ACCENT);
                                    ui.label(
                                        RichText::new(format!("{target}  {label:?}  {color}"))
                                            .size(11.5)
                                            .color(MUTED),
                                    );
                                    if ui.small_button("Select").clicked() {
                                        select = Some(block.slot);
                                    }
                                    if ui.small_button("Clear").clicked() {
                                        pending = Some(Action::PodgoSwitchAssign {
                                            slot: block.slot,
                                            target: None,
                                        });
                                    }
                                });
                            }
                        }
                        let mut controllers = Vec::new();
                        for block in view.blocks() {
                            for (index, param) in block.params.iter().enumerate() {
                                if let Some(number) = editor.controller_assignment(block.slot, index)
                                {
                                    let (lo, hi) = editor
                                        .controller_min_max(block.slot, index)
                                        .unwrap_or((0.0, 1.0));
                                    controllers.push((
                                        block.slot,
                                        block.model_name.clone(),
                                        index,
                                        param.name.clone(),
                                        number.as_i64().unwrap_or(0),
                                        lo,
                                        hi,
                                    ));
                                }
                            }
                        }
                        if !controllers.is_empty() {
                            any = true;
                            ui.separator();
                            ui.label(RichText::new("Controllers").strong().color(MUTED));
                            for (slot, model, index, name, number, lo, hi) in controllers {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("{slot:2}  {model}"))
                                            .size(12.0)
                                            .color(TEXT),
                                    );
                                    badge(ui, &format!("CTRL {number}"), ACCENT);
                                    ui.label(
                                        RichText::new(format!("{name}  [{lo:.2}..{hi:.2}]"))
                                            .size(11.5)
                                            .color(MUTED),
                                    );
                                    if ui.small_button("Select").clicked() {
                                        select = Some(slot);
                                    }
                                    if ui.small_button("Clear").clicked() {
                                        pending = Some(Action::PodgoControllerDel {
                                            slot,
                                            param: index,
                                        });
                                    }
                                });
                            }
                        }
                        if !any {
                            ui.label(
                                RichText::new("No bypass or controller assignments.")
                                    .color(MUTED),
                            );
                        }
                    }
                    Some(Family::Hx) => {
                        if !self.connected {
                            ui.label(
                                RichText::new("Connect a pedal to view assignments.")
                                    .color(MUTED),
                            );
                        } else {
                            ui.label(
                                RichText::new(
                                    "HX switch/controller assignments are not exposed in this panel yet.",
                                )
                                .color(MUTED),
                            );
                        }
                    }
                    None => {
                        ui.label(
                            RichText::new("Connect a pedal or import a .pgp to view assignments.")
                                .color(MUTED),
                        );
                    }
                }
            });
        self.show_assignments = open;
        if let Some(slot) = select {
            self.selected_block = Some(slot);
        }
        if let Some(action) = pending {
            self.apply_action(action);
        }
    }

    // --- model picker ------------------------------------------------------

    fn render_model_picker(&mut self, ctx: &egui::Context) {
        let Some(slot) = self.picker_slot else {
            return;
        };
        let Some(view) = self.view.as_ref() else {
            self.picker_slot = None;
            return;
        };
        let Some(block) = view.find_block(slot) else {
            self.picker_slot = None;
            return;
        };

        let entries: Vec<(PickerTarget, String, String)> = match self.family {
            Some(Family::PodGo) => {
                let Some(editor) = self.editor.as_ref() else {
                    self.picker_slot = None;
                    return;
                };
                let category = editor.slot_category(slot);
                let current = editor.model_name(slot);
                let mut names: Vec<(String, String)> = catalog::catalog()
                    .names()
                    .filter(|n| catalog::swap_allowed(category, current.as_deref(), n))
                    .map(|n| {
                        let info = catalog::catalog().info(n);
                        let label = info
                            .and_then(|i| i.display_name.clone())
                            .unwrap_or_else(|| n.to_string());
                        (n.to_string(), label)
                    })
                    .collect();
                names.sort_by_key(|entry| entry.1.to_lowercase());
                names
                    .into_iter()
                    .map(|(name, label)| (PickerTarget::PodGoName(name), label, "POD Go".into()))
                    .collect()
            }
            Some(Family::Hx) => {
                if block.paired.is_some() {
                    self.picker_slot = None;
                    return;
                }
                models_in_category(&block.category_key)
                    .into_iter()
                    .map(|m| {
                        (
                            PickerTarget::HxModel(m.id),
                            m.name.clone(),
                            podgo_core::hx_catalog::category_label(&m.category).to_string(),
                        )
                    })
                    .collect()
            }
            None => Vec::new(),
        };

        let mut open = true;
        let mut chosen: Option<PickerTarget> = None;
        let mut search = self.picker_search.clone();
        let current_name = block.model_name.clone();
        let previous_model_id = block.model_id;
        egui::Window::new("Change model")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!("Current: {current_name}"))
                        .size(11.0)
                        .color(MUTED),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut search)
                        .hint_text("Search models…")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                let needle = search.to_lowercase();
                egui::ScrollArea::vertical()
                    .id_salt("model_picker_scroll")
                    .max_height(430.0)
                    .show(ui, |ui| {
                        let mut any = false;
                        for (target, label, category) in &entries {
                            if !needle.is_empty() && !label.to_lowercase().contains(&needle) {
                                continue;
                            }
                            any = true;
                            if ui
                                .selectable_label(false, format!("{label}    [{category}]"))
                                .clicked()
                            {
                                chosen = Some(match target {
                                    PickerTarget::PodGoName(name) => {
                                        PickerTarget::PodGoName(name.clone())
                                    }
                                    PickerTarget::HxModel(id) => PickerTarget::HxModel(*id),
                                });
                            }
                        }
                        if !any {
                            ui.label(RichText::new("No match.").color(MUTED));
                        }
                    });
            });
        self.picker_search = search;

        if let Some(target) = chosen {
            match target {
                PickerTarget::PodGoName(name) => self.podgo_pick_model(slot, &name),
                PickerTarget::HxModel(model) => {
                    self.model_revert = Some((slot, previous_model_id));
                    self.send(Cmd::SetModel { slot, model });
                    self.dirty = true;
                    self.selected_block = Some(slot);
                }
            }
            self.picker_slot = None;
        } else if !open {
            self.picker_slot = None;
        }
    }

    // --- bottom bar --------------------------------------------------------

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        let mut undo = false;
        let mut redo = false;
        let mut save = false;
        let mut export = false;
        let mut import = false;
        let mut log_toggle = false;
        let mut save_setlist = self.save_setlist;
        let mut rename_preset = false;

        ui.horizontal(|ui| {
            if self.family == Some(Family::PodGo) {
                if ui.button("Undo").clicked() {
                    undo = true;
                }
                if ui.button("Redo").clicked() {
                    redo = true;
                }
                ui.separator();
            }
            ui.label(RichText::new("Save to").size(11.0).color(MUTED));
            let selected_text = self
                .setlists
                .get(save_setlist)
                .cloned()
                .unwrap_or_else(|| "Setlist".into());
            egui::ComboBox::from_id_salt("save_setlist")
                .selected_text(selected_text)
                .width(120.0)
                .show_ui(ui, |ui| {
                    for (i, name) in self.setlists.iter().enumerate() {
                        ui.selectable_value(&mut save_setlist, i, name);
                    }
                });
            ui.add(
                egui::DragValue::new(&mut self.save_slot)
                    .range(0..=127)
                    .prefix("slot "),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.save_name)
                    .desired_width(150.0)
                    .hint_text("Preset name"),
            );
            if button_filled(ui, "Save").clicked() {
                save = true;
            }
            if self.connected
                && self.family == Some(Family::Hx)
                && ui.button("Rename preset").clicked()
            {
                rename_preset = true;
            }

            if self.family != Some(Family::Hx) {
                ui.separator();
                ui.add(
                    egui::TextEdit::singleline(&mut self.file_path)
                        .desired_width(140.0)
                        .hint_text("preset.pgp"),
                );
                if ui.button("Export .pgp").clicked() {
                    export = true;
                }
                if ui.button("Import .pgp").clicked() {
                    import = true;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Log").clicked() {
                    log_toggle = true;
                }
            });
        });

        ui.horizontal(|ui| {
            let last = self.status.last().cloned().unwrap_or_default();
            let color = if last.starts_with("error:") {
                ERROR
            } else if last.starts_with("saved") || last.starts_with("Connected") {
                GOOD
            } else {
                MUTED
            };
            ui.label(RichText::new(truncate(&last, 120)).size(11.0).color(color));
            if self.dirty {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    badge(ui, "UNSAVED", WARN);
                });
            }
        });

        self.save_setlist = save_setlist.min(self.setlists.len().saturating_sub(1));
        if undo {
            self.undo_redo(true);
        }
        if redo {
            self.undo_redo(false);
        }
        if save {
            self.save_now();
        }
        if rename_preset {
            if let Some(state) = &self.state {
                self.send(Cmd::RenamePreset {
                    setlist: state.setlist,
                    slot: state.slot,
                    name: self.save_name.trim().to_string(),
                });
            }
        }
        if export {
            self.export_pgp();
        }
        if import {
            self.import_pgp();
        }
        if log_toggle {
            self.show_log = !self.show_log;
        }
    }

    fn pick_import_pgp(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("POD Go Edit preset", &["pgp"])
            .set_title("Import POD Go Edit .pgp")
            .pick_file()
        {
            self.file_path = path.display().to_string();
            self.import_pgp();
        }
    }

    fn pick_export_pgp(&mut self) {
        if self.family == Some(Family::Hx) {
            self.log("error: .pgp export is only supported on POD Go");
            return;
        }
        if self.editor.is_none() {
            self.log("error: no POD Go preset loaded (import a .pgp first)");
            return;
        }
        let filename = if self.save_name.trim().is_empty() {
            "preset.pgp".to_string()
        } else {
            format!("{}.pgp", self.save_name.trim())
        };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("POD Go Edit preset", &["pgp"])
            .set_title("Export POD Go Edit .pgp")
            .set_file_name(filename)
            .save_file()
        {
            self.file_path = path.display().to_string();
            self.export_pgp();
        }
    }

    fn export_pgp(&mut self) {
        if self.family == Some(Family::Hx) {
            self.log("error: .pgp export is only supported on POD Go");
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            self.log("error: no POD Go preset loaded (import a .pgp first)");
            return;
        };
        match editor.to_pgp(&self.save_name) {
            Ok(pgp) => match std::fs::write(
                &self.file_path,
                serde_json::to_string_pretty(&pgp).unwrap_or_default(),
            ) {
                Ok(()) => self.log(format!("wrote {}", self.file_path)),
                Err(e) => self.log(format!("error: export failed: {e}")),
            },
            Err(e) => self.log(format!("error: export failed: {e}")),
        }
    }

    fn import_pgp(&mut self) {
        if self.family == Some(Family::Hx) {
            self.log("error: .pgp import is only supported on POD Go");
            return;
        }
        match load_pgp(&self.file_path) {
            Ok((editor, warnings)) => {
                if self.family.is_none() {
                    self.family = Some(Family::PodGo);
                }
                self.editor = Some(editor);
                self.selected_block = None;
                self.model_revert = None;
                self.sync_podgo_view();
                self.dirty = true;
                if warnings.is_empty() {
                    self.log(format!("imported {}", self.file_path));
                } else {
                    self.log(format!(
                        "imported with outside-catalog models: {}",
                        warnings.join(", ")
                    ));
                }
            }
            Err(e) => self.log(format!("error: import failed: {e}")),
        }
    }
}

fn render_value_control(
    ui: &mut egui::Ui,
    param: &ParamView,
    value: ParamValue,
    scope: &'static str,
    slider_width: f32,
) -> (ParamValue, bool) {
    if let Some(labels) = param.labels.as_ref().filter(|labels| labels.len() >= 2) {
        let base = match param.kind {
            ParamKind::Int { min, .. } => min,
            ParamKind::Float { min, .. } => min as i64,
            ParamKind::Bool => 0,
        };
        let max_index = labels.len() as i64 - 1;
        let index_of = |value: ParamValue| -> i64 {
            match value {
                ParamValue::Bool(on) => i64::from(on),
                ParamValue::Int(n) => n - base,
                ParamValue::Float(x) => (f64::from(x) - base as f64).round() as i64,
            }
            .clamp(0, max_index)
        };
        let mut index = index_of(value) as usize;
        let before = index;
        egui::ComboBox::from_id_salt((scope, param.model_slot, param.index))
            .selected_text(labels[index].as_str())
            .width(180.0)
            .show_ui(ui, |ui| {
                for (i, label) in labels.iter().enumerate() {
                    ui.selectable_value(&mut index, i, label);
                }
            });
        if index == before {
            return (value, false);
        }
        let next = match param.kind {
            ParamKind::Bool => ParamValue::Bool(index != 0),
            ParamKind::Int { min, .. } => ParamValue::Int(min + index as i64),
            ParamKind::Float { min, .. } => ParamValue::Float(min + index as f32),
        };
        return (next, true);
    }
    match param.kind {
        ParamKind::Bool => {
            let mut on = matches!(value, ParamValue::Bool(true));
            let label = if on { "On" } else { "Off" };
            let changed = ui.checkbox(&mut on, label).changed();
            (ParamValue::Bool(on), changed)
        }
        ParamKind::Int { min, max } => {
            let mut n = match value {
                ParamValue::Int(n) => n,
                _ => 0,
            };
            let changed = if max > min {
                ui.add_sized(
                    [slider_width, 20.0],
                    egui::Slider::new(&mut n, min..=max)
                        .clamping(egui::SliderClamping::Always)
                        .show_value(true),
                )
                .changed()
            } else {
                ui.add_sized(
                    [130.0, 20.0],
                    egui::DragValue::new(&mut n).range(min..=max).speed(1.0),
                )
                .changed()
            };
            (ParamValue::Int(n), changed)
        }
        ParamKind::Float { min, max } => {
            let mut x = value.as_f32();
            let changed = if (max - min).abs() < f32::EPSILON {
                ui.add_sized([130.0, 20.0], egui::DragValue::new(&mut x).speed(0.01))
                    .changed()
            } else {
                ui.add_sized(
                    [slider_width, 20.0],
                    egui::Slider::new(&mut x, min..=max)
                        .clamping(egui::SliderClamping::Always)
                        .show_value(true),
                )
                .changed()
            };
            (ParamValue::Float(x), changed)
        }
    }
}

fn render_param_rows(
    ui: &mut egui::Ui,
    params: &[ParamView],
    slot: usize,
    wire: i64,
    actions: &mut Vec<Action>,
) {
    for param in params {
        let mut value = param.value;
        let mut changed = false;
        let mut send = false;
        ui.horizontal(|ui| {
            ui.add_sized(
                [150.0, 20.0],
                egui::Label::new(RichText::new(&param.name).size(12.0).color(TEXT)),
            );
            let (next, changed_now) = render_value_control(ui, param, value, "block", 220.0);
            if changed_now {
                value = next;
                changed = true;
            }
            if ui
                .button(RichText::new("Send").size(11.0))
                .on_hover_text(format!(
                    "Send {} = {} to the pedal",
                    param.name,
                    param_text(value)
                ))
                .clicked()
            {
                send = true;
            }
        });
        if changed {
            actions.push(Action::LocalParam {
                slot,
                index: param.index,
                model_slot: param.model_slot,
                value,
            });
        }
        if send {
            actions.push(Action::SendParam {
                wire,
                index: param.index,
                model_slot: param.model_slot,
                value,
            });
        }
    }
}

fn render_io_rows(ui: &mut egui::Ui, io: Io, params: &[ParamView], actions: &mut Vec<Action>) {
    for param in params {
        let mut value = param.value;
        let mut changed = false;
        let mut send = false;
        ui.horizontal(|ui| {
            ui.add_sized(
                [130.0, 20.0],
                egui::Label::new(RichText::new(&param.name).size(12.0).color(TEXT)),
            );
            let (next, changed_now) = render_value_control(ui, param, value, "io", 180.0);
            if changed_now {
                value = next;
                changed = true;
            }
            if ui.small_button("Send").clicked() {
                send = true;
            }
        });
        if changed {
            actions.push(Action::LocalIoParam {
                io,
                index: param.index,
                value,
            });
        }
        if send {
            actions.push(Action::SendIoParam {
                io,
                index: param.index,
                value,
            });
        }
    }
}

fn block_card(ui: &mut egui::Ui, block: &BlockView, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(184.0, 58.0), egui::Sense::click_and_drag());
    let fill = if selected {
        CARD_SELECTED
    } else if response.hovered() {
        CARD_HOVER
    } else {
        CARD
    };
    let stroke = if selected {
        Stroke::new(1.5, ACCENT)
    } else {
        Stroke::new(1.0, BORDER)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    painter.rect_stroke(rect, CornerRadius::same(10), stroke, StrokeKind::Inside);
    let dot = Pos2::new(rect.left() + 17.0, rect.top() + 21.0);
    painter.circle_filled(dot, 4.5, category_color(&block.category_key));
    let name_color = if block.enabled { TEXT } else { MUTED };
    painter.text(
        Pos2::new(rect.left() + 29.0, rect.top() + 10.0),
        Align2::LEFT_TOP,
        truncate(&block.model_name, 21),
        FontId::proportional(13.0),
        name_color,
    );
    let sub = if block.enabled {
        block.category.clone()
    } else {
        format!("{}  /  bypassed", block.category)
    };
    painter.text(
        Pos2::new(rect.left() + 29.0, rect.top() + 32.0),
        Align2::LEFT_TOP,
        truncate(&sub, 25),
        FontId::proportional(10.5),
        MUTED,
    );
    response.on_hover_text(format!(
        "{} (model {})\nClick to edit",
        block.model_name, block.model_id
    ))
}

fn empty_card(ui: &mut egui::Ui, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(120.0, 58.0), egui::Sense::click());
    let fill = if selected {
        CARD_SELECTED
    } else if response.hovered() {
        CARD_HOVER
    } else {
        Color32::from_rgb(27, 30, 36)
    };
    let stroke = if selected {
        Stroke::new(1.5, ACCENT)
    } else {
        Stroke::new(1.0, BORDER)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    painter.rect_stroke(rect, CornerRadius::same(10), stroke, StrokeKind::Inside);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "Empty",
        FontId::proportional(11.5),
        MUTED,
    );
    response.on_hover_text("Empty slot")
}

fn load_pgp(path: &str) -> anyhow::Result<(PresetEditor, Vec<String>)> {
    let text = std::fs::read_to_string(path)?;
    let json: serde_json::Value = serde_json::from_str(&text)?;
    Ok(PresetEditor::from_pgp(&json)?)
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.drain_events();
        self.handle_shortcuts(&ctx);

        egui::Panel::top("top").show(root, |ui| self.top_bar(ui));
        egui::Panel::bottom("bottom").show(root, |ui| self.bottom_bar(ui));
        egui::Panel::left("presets")
            .resizable(true)
            .default_size(270.0)
            .min_size(210.0)
            .show(root, |ui| self.render_presets(ui));
        egui::Panel::right("inspector")
            .resizable(true)
            .default_size(455.0)
            .min_size(340.0)
            .show(root, |ui| self.render_inspector(ui));
        egui::CentralPanel::default().show(root, |ui| self.render_chain(ui));

        self.render_model_picker(&ctx);
        self.render_assignments_window(&ctx);
        self.render_rename_snapshot_window(&ctx);
        self.render_tempo_window(&ctx);

        if self.show_log {
            let lines = self.status.clone();
            let mut open = self.show_log;
            egui::Window::new("Log")
                .open(&mut open)
                .default_width(520.0)
                .default_height(280.0)
                .show(&ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("log_scroll")
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &lines {
                                ui.label(RichText::new(line).size(11.5).color(MUTED));
                            }
                        });
                });
            self.show_log = open;
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}
