//! In-memory editing of the active preset and `.pgp` import/export.
//!
//! Ported from `src/openpodgo/editor.py`. Mutations touch the raw body map,
//! so unknown keys survive; the decoded view is re-derived with
//! `l6helix::parse_body`. `.pgp` is the JSON format POD Go Edit uses.

use crate::catalog;
use crate::error::{Error, Result};
use crate::l6helix::{
    self, BLK_CATEGORY, BLK_ENABLED, BLK_MODEL, BLK_PARAMS, BODY_CONTROLLER, BODY_DSP0,
    BODY_FOOTSWITCH, BODY_GLOBAL, BODY_META, BODY_SNAPSHOTS, CLASS_BLOCK, CLASS_EMPTY, CLASS_INPUT,
    CLASS_LOOPER, CLASS_OUTPUT, DSP_CHAIN, ENTRY_CLASS, ENTRY_PAYLOAD, GLOBAL_TEMPO,
    IO_INPUT_SETTING, IO_OUTPUT_SETTING, IO_PARAMS, LOOPER_MODEL_ID, MODEL_ID,
    MODEL_NO_SNAPSHOT_BYPASS, MODEL_UNKNOWN_26, PARAMS_SNAPSHOTTABLE, PARAMS_TOTAL, PARAMS_VALUES,
    Preset, SNAP_ENABLES, SNAP_NAME, SNAP_TEMPO, SNAP_VALID, SNAPS_CURRENT, SNAPS_LIST,
};
use crate::value::Value;
use serde_json::{Map, Value as Json, json};
use std::collections::BTreeMap;

pub const DEVICE_ID: i64 = 2_162_695;
pub const PGP_SCHEMA: &str = "L6Preset";
pub const PGP_VERSION: i64 = 6;
pub const APP_NAME: &str = "POD Go Edit";
pub const APP_VERSION: i64 = 33_554_432;

pub const INPUT_PARAM_NAMES: [&str; 3] = ["noiseGate", "threshold", "decay"];
pub const OUTPUT_PARAM_NAMES: [&str; 2] = ["pan", "gain"];
pub const INPUT_MODEL: &str = "P34_AppDSPFlowInput";
pub const OUTPUT_MODEL: &str = "P34_AppDSPFlowOutput";

pub const BLK_PARAMS_AUX: i64 = 12;
pub const CATEGORY_AMP: i64 = 17;
pub const LOOPER_STORED_PARAMS: usize = 4;

const SLOT_CLASSES: [i64; 3] = [CLASS_BLOCK, CLASS_LOOPER, CLASS_EMPTY];
const OCCUPIED_CLASSES: [i64; 2] = [CLASS_BLOCK, CLASS_LOOPER];

pub const FS_GROUPS: i64 = 8;
pub const FS_ORDER: i64 = 10;
pub const FS_TARGET: i64 = 11;
pub const FS_MOMENTARY: i64 = 12;
pub const FS_COLOR_CUSTOM: i64 = 15;
pub const FS_COLOR_INDEX: i64 = 16;
pub const FST_LABEL: i64 = 5;
pub const FST_LEDCOLOR: i64 = 6;
pub const FST_ENABLED: i64 = 7;
pub const FST_BLOCK: i64 = 8;

pub const FS_COLOR_NAMES: [&str; 12] = [
    "Auto",
    "White",
    "Red",
    "Dark Orange",
    "Light Orange",
    "Yellow",
    "Green",
    "Turquoise",
    "Blue",
    "Violet",
    "Pink",
    "Off",
];

pub const CTL_DEF: i64 = 1;
pub const CTLD_NUM: i64 = 0;
pub const CTLD_MIN: i64 = 2;
pub const CTLD_MAX: i64 = 3;
pub const CTLD_PARAM: i64 = 4;

pub const SNAP_CTL_VALUES: i64 = 2;
pub const SNAP_LEDCOLOR: i64 = 12;
pub const SNAPS_PEDALSTATE: i64 = 8;
pub const MAX_UNDO: usize = 100;
pub const SNAP_CTL_NONE: i64 = 64;
pub const FS_GROUP_EXP_TOE: usize = 8;

pub const BYPASS_TARGETS: [&str; 9] = [
    "FS1", "FS2", "FS3", "FS4", "FS5", "FS6", "FS7", "FS8", "EXP Toe",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Io {
    Input,
    Output,
}

impl Io {
    fn class(self) -> i64 {
        match self {
            Io::Input => CLASS_INPUT,
            Io::Output => CLASS_OUTPUT,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Io::Input => "input",
            Io::Output => "output",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PresetEditor {
    pub body: Value,
    undo: Vec<Value>,
    redo: Vec<Value>,
    gesture: Option<(i64, i64, i64)>,
}

fn is_slot_class(class: i64) -> bool {
    SLOT_CLASSES.contains(&class)
}

fn is_occupied(class: i64) -> bool {
    OCCUPIED_CLASSES.contains(&class)
}

fn entry_class(entry: &Value) -> Option<i64> {
    entry.get(ENTRY_CLASS).and_then(Value::as_i64)
}

fn entry_model_id(entry: &Value) -> Option<i64> {
    let payload = entry.get(ENTRY_PAYLOAD)?;
    if entry_class(entry) == Some(CLASS_LOOPER) {
        payload.get(LOOPER_MODEL_ID).and_then(Value::as_i64)
    } else {
        payload.get(BLK_MODEL)?.get(MODEL_ID)?.as_i64()
    }
}

fn entry_params_node(entry: &Value) -> Option<&Value> {
    let payload = entry.get(ENTRY_PAYLOAD)?;
    let key = if entry_class(entry) == Some(CLASS_LOOPER) {
        IO_PARAMS
    } else {
        BLK_PARAMS
    };
    payload.get(key)
}

fn entry_params_node_mut(entry: &mut Value) -> Option<&mut Value> {
    let is_looper = entry_class(entry) == Some(CLASS_LOOPER);
    entry
        .get_mut(ENTRY_PAYLOAD)?
        .get_mut(if is_looper { IO_PARAMS } else { BLK_PARAMS })
}

fn values_mut(node: &mut Value) -> Result<&mut Vec<Value>> {
    node.get_mut(PARAMS_VALUES)
        .and_then(Value::array_mut)
        .ok_or_else(|| Error::Invalid("params values missing".into()))
}

fn coerce(old: &Value, new: &Value) -> Value {
    match old {
        Value::Bool(_) => Value::Bool(
            new.as_bool()
                .or_else(|| new.as_f64().map(|x| x != 0.0))
                .unwrap_or(false),
        ),
        Value::Int(_) if !matches!(new, Value::F32(_) | Value::F64(_)) => {
            Value::Int(new.as_i64().unwrap_or(0))
        }
        Value::UInt(_) if !matches!(new, Value::F32(_) | Value::F64(_)) => {
            Value::UInt(new.as_u64().unwrap_or(0))
        }
        _ => Value::F32(new.as_f64().unwrap_or(0.0) as f32),
    }
}

impl PresetEditor {
    pub fn new(preset: Preset) -> Self {
        Self {
            body: preset.body,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
        }
    }

    pub fn from_body(body: Value) -> Self {
        Self {
            body,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
        }
    }

    pub fn preset(&self) -> Result<Preset> {
        l6helix::parse_body(self.body.clone())
    }

    pub fn to_blob(&self) -> Result<Vec<u8>> {
        l6helix::build_blob(&self.body)
    }

    // --- undo/redo ---

    fn checkpoint(&mut self, tag: Option<(i64, i64, i64)>) {
        if tag.is_some() && tag == self.gesture {
            return;
        }
        self.undo.push(self.body.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.gesture = tag;
    }

    pub fn end_gesture(&mut self) {
        self.gesture = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.body, prev));
        self.gesture = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.body, next));
        self.gesture = None;
        true
    }

    // --- chain access ---

    fn chain(&self) -> Result<&[Value]> {
        let chain = self
            .body
            .get(BODY_DSP0)
            .and_then(|d| d.get(DSP_CHAIN))
            .ok_or_else(|| Error::Invalid("preset has no DSP chain".into()))?;
        Ok(chain.array())
    }

    fn chain_positions(&self) -> Vec<usize> {
        self.chain()
            .unwrap_or(&[])
            .iter()
            .enumerate()
            .filter_map(|(i, e)| is_slot_class(entry_class(e)?).then_some(i))
            .collect()
    }

    fn chain_mut(&mut self) -> Result<&mut Vec<Value>> {
        self.body
            .get_mut(BODY_DSP0)
            .and_then(|d| d.get_mut(DSP_CHAIN))
            .and_then(Value::array_mut)
            .ok_or_else(|| Error::Invalid("preset has no DSP chain".into()))
    }

    fn slot_positions(&self, slot: usize) -> Result<usize> {
        self.chain_positions()
            .get(slot)
            .copied()
            .ok_or_else(|| Error::Invalid(format!("slot {slot} out of range")))
    }

    fn slot_entry(&self, slot: usize) -> Result<&Value> {
        let pos = self.slot_positions(slot)?;
        self.chain()?
            .get(pos)
            .ok_or_else(|| Error::Invalid("slot index vanished".into()))
    }

    fn slot_entry_mut(&mut self, slot: usize) -> Result<&mut Value> {
        let pos = self.slot_positions(slot)?;
        self.chain_mut()?
            .get_mut(pos)
            .ok_or_else(|| Error::Invalid("slot index vanished".into()))
    }

    fn block_payload_mut(&mut self, slot: usize) -> Result<&mut Value> {
        let entry = self.slot_entry_mut(slot)?;
        let class = entry_class(entry).unwrap_or(-1);
        if !is_occupied(class) {
            return Err(Error::Invalid(format!("slot {slot} is empty")));
        }
        entry
            .get_mut(ENTRY_PAYLOAD)
            .ok_or_else(|| Error::Invalid("block without payload".into()))
    }

    pub fn params_node(&self, slot: usize) -> Result<&Value> {
        let entry = self.slot_entry(slot)?;
        if !is_occupied(entry_class(entry).unwrap_or(-1)) {
            return Err(Error::Invalid(format!("slot {slot} is empty")));
        }
        entry_params_node(entry).ok_or_else(|| Error::Invalid("params node missing".into()))
    }

    /// Raw index of the slot inside DSP_CHAIN (input=0), used on the wire.
    pub fn block_index(&self, slot: usize) -> Result<i64> {
        let entry = self.slot_entry(slot)?;
        if !is_occupied(entry_class(entry).unwrap_or(-1)) {
            return Err(Error::Invalid(format!("slot {slot} is empty")));
        }
        Ok(self.slot_positions(slot)? as i64)
    }

    pub fn slot_from_block_index(&self, raw_idx: i64) -> Option<usize> {
        let raw = usize::try_from(raw_idx).ok()?;
        self.chain_positions().iter().position(|p| *p == raw)
    }

    // --- mutations ---

    pub fn set_param(&mut self, slot: usize, idx: usize, value: &Value) -> Result<()> {
        self.checkpoint(Some((0, slot as i64, idx as i64)));
        let entry = self.slot_entry_mut(slot)?;
        let node = entry_params_node_mut(entry)
            .ok_or_else(|| Error::Invalid("params node missing".into()))?;
        let values = values_mut(node)?;
        let old = values
            .get(idx)
            .ok_or_else(|| Error::Invalid(format!("param {idx} out of range")))?
            .clone();
        values[idx] = coerce(&old, value);
        Ok(())
    }

    pub fn param_value(&self, slot: usize, idx: usize) -> Result<Value> {
        self.params_node(slot)?
            .get(PARAMS_VALUES)
            .and_then(|v| v.array().get(idx))
            .cloned()
            .ok_or_else(|| Error::Invalid(format!("param {idx} out of range")))
    }

    pub fn set_bypass(&mut self, slot: usize, enabled: bool) -> Result<()> {
        self.checkpoint(None);
        let payload = self.block_payload_mut(slot)?;
        payload.set(BLK_ENABLED, Value::Bool(enabled));
        Ok(())
    }

    pub fn enabled(&self, slot: usize) -> Result<bool> {
        self.block_payload_mut_read(slot)?
            .get(BLK_ENABLED)
            .and_then(Value::as_bool)
            .ok_or_else(|| Error::Invalid("block has no enabled flag".into()))
    }

    fn block_payload_mut_read(&self, slot: usize) -> Result<&Value> {
        let entry = self.slot_entry(slot)?;
        if !is_occupied(entry_class(entry).unwrap_or(-1)) {
            return Err(Error::Invalid(format!("slot {slot} is empty")));
        }
        entry
            .get(ENTRY_PAYLOAD)
            .ok_or_else(|| Error::Invalid("block without payload".into()))
    }

    pub fn model_id(&self, slot: usize) -> Option<i64> {
        self.slot_entry(slot).ok().and_then(entry_model_id)
    }

    pub fn model_name(&self, slot: usize) -> Option<String> {
        let id = self.model_id(slot)?;
        catalog::catalog().by_wire(id).map(|m| m.name.clone())
    }

    pub fn slot_category(&self, slot: usize) -> Option<&'static str> {
        catalog::display_category(&self.model_name(slot)?)
    }

    pub fn move_block(&mut self, from_slot: usize, to_slot: usize) -> Result<()> {
        let positions = self.chain_positions();
        let n = positions.len();
        if from_slot >= n || to_slot >= n {
            return Err(Error::Invalid(format!(
                "slots out of range (0-{})",
                n.saturating_sub(1)
            )));
        }
        let class = self
            .slot_entry(from_slot)
            .ok()
            .and_then(entry_class)
            .unwrap_or(-1);
        if !is_occupied(class) {
            return Err(Error::Invalid(format!("slot {from_slot} is empty")));
        }
        if from_slot == to_slot {
            return Ok(());
        }
        self.checkpoint(None);
        let positions = self.chain_positions();
        let chain = self.chain_mut()?;
        let mut slot_entries: Vec<Value> = positions.iter().map(|p| chain[*p].clone()).collect();
        let moved = slot_entries.remove(from_slot);
        slot_entries.insert(to_slot, moved);
        for (i, pos) in positions.iter().enumerate() {
            chain[*pos] = slot_entries[i].clone();
        }
        self.remap_slots_after_move(from_slot, to_slot, n)
    }

    fn remap_slots_after_move(&mut self, from_slot: usize, to_slot: usize, n: usize) -> Result<()> {
        let mut order: Vec<usize> = (0..n).collect();
        let moved = order.remove(from_slot);
        order.insert(to_slot, moved);
        let old_to_new: BTreeMap<usize, usize> = order
            .iter()
            .enumerate()
            .map(|(new, old)| (*old, new))
            .collect();

        if let Some(groups) = self
            .body
            .get_mut(BODY_FOOTSWITCH)
            .and_then(|fs| fs.get_mut(FS_GROUPS))
            .and_then(Value::array_mut)
        {
            for group in groups.iter_mut() {
                let Some(entries) = group.array_mut() else {
                    continue;
                };
                for entry in entries {
                    let Some(target) = entry.get_mut(FS_TARGET) else {
                        continue;
                    };
                    let Some(block) = target.get_mut(FST_BLOCK) else {
                        continue;
                    };
                    if let Some(old) = block.as_i64().and_then(|b| usize::try_from(b - 1).ok()) {
                        if let Some(new) = old_to_new.get(&old) {
                            *block = Value::Int((new + 1) as i64);
                        }
                    }
                }
            }
        }

        if let Some(snaps) = self
            .body
            .get_mut(BODY_SNAPSHOTS)
            .and_then(|s| s.get_mut(SNAPS_LIST))
            .and_then(Value::array_mut)
        {
            for snap in snaps.iter_mut() {
                let Some(enables) = snap.get_mut(SNAP_ENABLES).and_then(Value::array_mut) else {
                    continue;
                };
                if enables.len() < 1 + n {
                    continue;
                }
                let blocks: Vec<Value> = enables[1..1 + n].to_vec();
                for (new, old) in order.iter().enumerate() {
                    enables[1 + new] = blocks[*old].clone();
                }
            }
        }
        Ok(())
    }

    pub fn io_payload(&self, io: Io) -> Result<&Value> {
        self.chain()?
            .iter()
            .find(|e| entry_class(e) == Some(io.class()))
            .and_then(|e| e.get(ENTRY_PAYLOAD))
            .ok_or_else(|| Error::Invalid(format!("no {} entry in the chain", io.name())))
    }

    fn io_payload_mut(&mut self, io: Io) -> Result<&mut Value> {
        self.chain_mut()?
            .iter_mut()
            .find(|e| entry_class(e) == Some(io.class()))
            .and_then(|e| e.get_mut(ENTRY_PAYLOAD))
            .ok_or_else(|| Error::Invalid(format!("no {} entry in the chain", io.name())))
    }

    pub fn io_values(&self, io: Io) -> Result<Vec<Value>> {
        self.io_payload(io)?
            .get(IO_PARAMS)
            .and_then(|n| n.get(PARAMS_VALUES))
            .map(|v| v.array().to_vec())
            .ok_or_else(|| Error::Invalid("I/O params missing".into()))
    }

    pub fn set_io_param(&mut self, io: Io, idx: usize, value: &Value) -> Result<()> {
        self.checkpoint(Some((
            1,
            match io {
                Io::Input => 0,
                Io::Output => 1,
            },
            idx as i64,
        )));
        let payload = self.io_payload_mut(io)?;
        let node = payload
            .get_mut(IO_PARAMS)
            .ok_or_else(|| Error::Invalid("I/O params missing".into()))?;
        let values = values_mut(node)?;
        let old = values
            .get(idx)
            .ok_or_else(|| Error::Invalid(format!("param {idx} out of range")))?
            .clone();
        values[idx] = coerce(&old, value);
        Ok(())
    }

    pub fn io_block_index(&self, io: Io) -> Result<i64> {
        self.chain()?
            .iter()
            .position(|e| entry_class(e) == Some(io.class()))
            .map(|i| i as i64)
            .ok_or_else(|| Error::Invalid(format!("no {} entry in the chain", io.name())))
    }

    pub fn swap_model(&mut self, slot: usize, model_name: &str) -> Result<()> {
        let info = catalog::catalog()
            .info(model_name)
            .ok_or_else(|| Error::UnknownModelName(model_name.to_string()))?;
        let (Some(wire_id), Some(order), Some(category)) =
            (info.wire_id, info.param_order.as_ref(), info.wire_category)
        else {
            return Err(Error::IncompleteModel(model_name.to_string()));
        };
        if !catalog::swap_allowed(
            self.slot_category(slot),
            self.model_name(slot).as_deref(),
            model_name,
        ) {
            return Err(Error::IncompatibleModel(model_name.to_string()));
        }
        self.checkpoint(None);
        if catalog::display_category(model_name) == Some("Looper") {
            self.write_looper(slot, info)?;
            return Ok(());
        }
        let mut values: Vec<Value> = order
            .iter()
            .map(|p| catalog::default_value(info, p))
            .collect();
        let n_extras = order.iter().filter(|p| p.starts_with('@')).count();
        let payload = Value::Map(vec![
            (Value::Int(BLK_CATEGORY), Value::Int(category)),
            (Value::Int(BLK_ENABLED), Value::Bool(true)),
            (
                Value::Int(BLK_PARAMS),
                Value::Map(vec![
                    (Value::Int(PARAMS_TOTAL), Value::Int(values.len() as i64)),
                    (
                        Value::Int(PARAMS_SNAPSHOTTABLE),
                        Value::Int((values.len() - n_extras) as i64),
                    ),
                    (
                        Value::Int(PARAMS_VALUES),
                        Value::Array(std::mem::take(&mut values)),
                    ),
                ]),
            ),
            (
                Value::Int(BLK_MODEL),
                Value::Map(vec![
                    (Value::Int(MODEL_NO_SNAPSHOT_BYPASS), Value::Bool(false)),
                    (Value::Int(MODEL_ID), Value::Int(wire_id)),
                    (Value::Int(MODEL_UNKNOWN_26), Value::Int(-1)),
                ]),
            ),
            (
                Value::Int(BLK_PARAMS_AUX),
                Value::Map(vec![
                    (Value::Int(PARAMS_TOTAL), Value::Int(0)),
                    (Value::Int(PARAMS_SNAPSHOTTABLE), Value::Int(0)),
                    (Value::Int(PARAMS_VALUES), Value::Array(Vec::new())),
                ]),
            ),
        ]);
        let entry = self.slot_entry_mut(slot)?;
        entry.set(ENTRY_CLASS, Value::Int(CLASS_BLOCK));
        entry.set(ENTRY_PAYLOAD, payload);
        Ok(())
    }

    fn write_looper(&mut self, slot: usize, info: &catalog::ModelInfo) -> Result<()> {
        let order = info.param_order.as_ref().expect("checked by caller");
        let values: Vec<Value> = order
            .iter()
            .take(LOOPER_STORED_PARAMS)
            .map(|p| catalog::default_value(info, p))
            .collect();
        let payload = Value::Map(vec![
            (
                Value::Int(LOOPER_MODEL_ID),
                Value::Int(info.wire_id.unwrap_or(-1)),
            ),
            (
                Value::Int(BLK_CATEGORY),
                Value::Int(info.wire_category.unwrap_or(0)),
            ),
            (Value::Int(BLK_ENABLED), Value::Bool(true)),
            (
                Value::Int(IO_PARAMS),
                Value::Map(vec![
                    (Value::Int(PARAMS_TOTAL), Value::Int(values.len() as i64)),
                    (
                        Value::Int(PARAMS_SNAPSHOTTABLE),
                        Value::Int(values.len() as i64),
                    ),
                    (Value::Int(PARAMS_VALUES), Value::Array(values)),
                ]),
            ),
        ]);
        let entry = self.slot_entry_mut(slot)?;
        entry.set(ENTRY_CLASS, Value::Int(CLASS_LOOPER));
        entry.set(ENTRY_PAYLOAD, payload);
        Ok(())
    }

    /// Rename one of the four snapshots in the stored l6-helix body.
    pub fn rename_snapshot(&mut self, index: usize, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("snapshot name cannot be empty".into()));
        }
        let exists = self
            .body
            .get(BODY_SNAPSHOTS)
            .and_then(|snaps| snaps.get(SNAPS_LIST))
            .map(Value::array)
            .is_some_and(|list| index < list.len());
        if !exists {
            return Err(Error::Invalid(format!("no snapshot {index}")));
        }
        self.checkpoint(None);
        let snapshot = self
            .body
            .get_mut(BODY_SNAPSHOTS)
            .and_then(|snaps| snaps.get_mut(SNAPS_LIST))
            .and_then(Value::array_mut)
            .and_then(|list| list.get_mut(index))
            .ok_or_else(|| Error::Invalid(format!("no snapshot {index}")))?;
        snapshot.set(SNAP_NAME, Value::Str(name.as_bytes().to_vec()));
        Ok(())
    }

    pub fn clear_slot(&mut self, slot: usize) -> Result<()> {
        self.checkpoint(None);
        let targets = self.controller_targets();
        let nums: Vec<i64> = targets
            .iter()
            .filter(|(_, s)| **s == slot as i64)
            .map(|(n, _)| *n)
            .collect();
        let entry = self.slot_entry_mut(slot)?;
        entry.set(ENTRY_CLASS, Value::Int(CLASS_EMPTY));
        entry.set(ENTRY_PAYLOAD, Value::Nil);
        if !nums.is_empty() {
            self.remove_controllers(&nums);
        }
        if let Some(groups) = self
            .body
            .get_mut(BODY_FOOTSWITCH)
            .and_then(|fs| fs.get_mut(FS_GROUPS))
            .and_then(Value::array_mut)
        {
            for group in groups.iter_mut() {
                let Some(entries) = group.array_mut() else {
                    continue;
                };
                entries.retain(|e| {
                    e.get(FS_TARGET)
                        .and_then(|t| t.get(FST_BLOCK))
                        .and_then(Value::as_i64)
                        != Some(slot as i64 + 1)
                });
                if entries.is_empty() && !group.is_nil() {
                    *group = Value::Nil;
                }
            }
        }
        Ok(())
    }

    fn remove_controllers(&mut self, nums: &[i64]) {
        if let Some(list) = self
            .body
            .get_mut(BODY_CONTROLLER)
            .and_then(Value::array_mut)
        {
            for n in nums {
                if let Some(entry) = usize::try_from(*n).ok().and_then(|i| list.get_mut(i)) {
                    *entry = Value::Nil;
                }
            }
        }
    }

    // --- footswitch / controllers (read-only view used by the UI and .pgp) ---

    fn controller_targets(&self) -> BTreeMap<i64, i64> {
        let mut out = BTreeMap::new();
        let Ok(preset) = self.preset() else {
            return out;
        };
        for (slot, block) in preset.chain.iter().enumerate() {
            let Some(block) = block else { continue };
            let Some(info) = catalog::catalog().by_wire(block.model_id) else {
                continue;
            };
            if info.name.starts_with("HD2_Wah") {
                out.entry(1).or_insert(slot as i64);
            } else if info.name.starts_with("HD2_Vol") {
                out.entry(2).or_insert(slot as i64);
            }
        }
        out
    }

    fn controllers_in_order(&self) -> Vec<(usize, usize, i64)> {
        let targets = self.controller_targets();
        let mut out = Vec::new();
        let Some(entries) = self.body.get(BODY_CONTROLLER).map(Value::array) else {
            return out;
        };
        for group in entries {
            for ctl in group.array() {
                let Some(def) = ctl.get(CTL_DEF) else {
                    continue;
                };
                let Some(num) = def.get(CTLD_NUM).and_then(Value::as_i64) else {
                    continue;
                };
                let Some(slot) = targets.get(&num) else {
                    continue;
                };
                let param = def.get(CTLD_PARAM).and_then(Value::as_i64).unwrap_or(0);
                out.push((*slot as usize, param as usize, num));
            }
        }
        out
    }

    pub fn bypass_assignments(&self) -> BTreeMap<usize, String> {
        let mut out = BTreeMap::new();
        let Some(groups) = self
            .body
            .get(BODY_FOOTSWITCH)
            .and_then(|fs| fs.get(FS_GROUPS))
            .map(Value::array)
        else {
            return out;
        };
        for (gi, group) in groups.iter().enumerate() {
            for entry in group.array() {
                if let Some(block) = entry
                    .get(FS_TARGET)
                    .and_then(|t| t.get(FST_BLOCK))
                    .and_then(Value::as_i64)
                {
                    let slot = (block - 1).max(0) as usize;
                    if let Some(label) = BYPASS_TARGETS.get(gi) {
                        out.insert(slot, (*label).to_string());
                    }
                }
            }
        }
        out
    }

    pub fn footswitch_label_for(&self, target_slot: usize) -> Option<String> {
        self.fs_target(target_slot)
            .and_then(|t| t.get(FST_LABEL))
            .map(l6helix::text_value)
            .filter(|s| !s.is_empty())
    }

    pub fn footswitch_color_index_for(&self, target_slot: usize) -> i64 {
        self.fs_entry_ref(target_slot)
            .and_then(|e| e.get(FS_COLOR_INDEX))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    fn fs_entry_ref(&self, slot: usize) -> Option<&Value> {
        self.body
            .get(BODY_FOOTSWITCH)?
            .get(FS_GROUPS)?
            .array()
            .iter()
            .find_map(|group| {
                group.array().iter().find(|e| {
                    e.get(FS_TARGET)
                        .and_then(|t| t.get(FST_BLOCK))
                        .and_then(Value::as_i64)
                        == Some(slot as i64 + 1)
                })
            })
    }

    fn fs_target(&self, target_slot: usize) -> Option<&Value> {
        let groups = self.body.get(BODY_FOOTSWITCH)?.get(FS_GROUPS)?.array();
        groups.iter().find_map(|group| {
            group.array().iter().find_map(|e| {
                let target = e.get(FS_TARGET)?;
                (target.get(FST_BLOCK)?.as_i64()? == target_slot as i64 + 1).then_some(target)
            })
        })
    }

    pub fn controller_assignment(&self, slot: usize, param_idx: usize) -> Option<Value> {
        self.controllers_in_order()
            .into_iter()
            .find(|(s, p, _)| *s == slot && *p == param_idx)
            .map(|(_, _, num)| Value::Int(num))
    }

    pub fn controller_min_max(&self, slot: usize, param_idx: usize) -> Option<(f64, f64)> {
        let (_, _, num) = self
            .controllers_in_order()
            .into_iter()
            .find(|(s, p, _)| *s == slot && *p == param_idx)?;
        let def = self.controller_def(num)?;
        Some((
            def.get(CTLD_MIN).and_then(Value::as_f64).unwrap_or(0.0),
            def.get(CTLD_MAX).and_then(Value::as_f64).unwrap_or(1.0),
        ))
    }

    /// Slot of the block whose bypass is assigned to `target` ("FS1".."EXP Toe").
    fn bypass_blocks_on(&self, target: &str) -> Vec<usize> {
        let Some(gi) = BYPASS_TARGETS.iter().position(|t| *t == target) else {
            return Vec::new();
        };
        self.body
            .get(BODY_FOOTSWITCH)
            .and_then(|fs| fs.get(FS_GROUPS))
            .and_then(|g| g.array().get(gi))
            .map(|group| {
                group
                    .array()
                    .iter()
                    .filter_map(|e| e.get(FS_TARGET)?.get(FST_BLOCK)?.as_i64())
                    .filter_map(|b| usize::try_from(b - 1).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn fs_entry_mut(&mut self, slot: usize) -> Option<&mut Value> {
        self.body
            .get_mut(BODY_FOOTSWITCH)?
            .get_mut(FS_GROUPS)?
            .array_mut()?
            .iter_mut()
            .find_map(|group| {
                group.array_mut()?.iter_mut().find(|e| {
                    e.get(FS_TARGET)
                        .and_then(|t| t.get(FST_BLOCK))
                        .and_then(Value::as_i64)
                        == Some(slot as i64 + 1)
                })
            })
    }

    fn model_display(&self, slot: usize) -> String {
        self.model_name(slot)
            .and_then(|name| {
                catalog::catalog()
                    .info(&name)
                    .and_then(|i| i.display_name.clone())
            })
            .unwrap_or_else(|| format!("Block {}", slot + 1))
    }

    fn ensure_fs_groups(&mut self) -> Result<&mut Vec<Value>> {
        let fs = self.body.get_or_insert_map(BODY_FOOTSWITCH)?;
        if fs.get(FS_GROUPS).is_none() {
            fs.set(
                FS_GROUPS,
                Value::Array(vec![Value::Nil; FS_GROUP_EXP_TOE + 1]),
            );
        }
        let groups = fs
            .get_mut(FS_GROUPS)
            .and_then(Value::array_mut)
            .ok_or_else(|| Error::Invalid("footswitch groups is not an array".into()))?;
        while groups.len() <= FS_GROUP_EXP_TOE {
            groups.push(Value::Nil);
        }
        Ok(groups)
    }

    fn detach_fs_entry(groups: &mut [Value], slot: usize) -> Option<Value> {
        let mut found = None;
        for group in groups.iter_mut() {
            let Some(entries) = group.array_mut() else {
                continue;
            };
            entries.retain(|e| {
                let is_target = e
                    .get(FS_TARGET)
                    .and_then(|t| t.get(FST_BLOCK))
                    .and_then(Value::as_i64)
                    == Some(slot as i64 + 1);
                if is_target {
                    found = Some(e.clone());
                }
                !is_target
            });
        }
        for group in groups.iter_mut() {
            if group.array().is_empty() && !group.is_nil() {
                *group = Value::Nil;
            }
        }
        found
    }

    fn new_fs_entry(&self, slot: usize) -> Value {
        let enabled = self
            .slot_entry(slot)
            .ok()
            .and_then(|e| e.get(ENTRY_PAYLOAD))
            .and_then(|p| p.get(BLK_ENABLED))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Value::Map(vec![
            (Value::Int(FS_ORDER), Value::Int(0)),
            (
                Value::Int(FS_TARGET),
                Value::Map(vec![
                    (Value::Int(0), Value::Int(1)),
                    (
                        Value::Int(FST_LABEL),
                        Value::Str(format!("{}\0", self.model_display(slot)).into_bytes()),
                    ),
                    (Value::Int(FST_LEDCOLOR), Value::Int(0)),
                    (Value::Int(FST_ENABLED), Value::Bool(enabled)),
                    (Value::Int(FST_BLOCK), Value::Int(slot as i64 + 1)),
                ]),
            ),
            (Value::Int(FS_MOMENTARY), Value::Bool(false)),
            (Value::Int(13), Value::Bool(false)),
            (Value::Int(14), Value::Str(b"\0".to_vec())),
            (Value::Int(FS_COLOR_CUSTOM), Value::Bool(false)),
            (Value::Int(FS_COLOR_INDEX), Value::Int(0)),
        ])
    }

    /// Assign (or move) a block's bypass to a footswitch/toe switch.
    pub fn set_bypass_assign(&mut self, slot: usize, target: &str) -> Result<()> {
        let gi = BYPASS_TARGETS
            .iter()
            .position(|t| *t == target)
            .ok_or_else(|| Error::Invalid(format!("unknown bypass target: {target}")))?;
        if !is_occupied(
            self.slot_entry(slot)
                .ok()
                .and_then(entry_class)
                .unwrap_or(-1),
        ) {
            return Err(Error::Invalid(format!("slot {slot} is empty")));
        }
        self.checkpoint(None);
        let mut entry = {
            let groups = self.ensure_fs_groups()?;
            Self::detach_fs_entry(groups, slot)
        }
        .unwrap_or_else(|| self.new_fs_entry(slot));
        let groups = self.ensure_fs_groups()?;
        let order = groups[gi]
            .array()
            .iter()
            .filter_map(|e| e.get(FS_ORDER).and_then(Value::as_i64))
            .max()
            .map_or(0, |m| m + 1);
        entry.set(FS_ORDER, Value::Int(order));
        if let Some(t) = entry.get_mut(FS_TARGET) {
            t.set(FST_BLOCK, Value::Int(slot as i64 + 1));
        }
        match &mut groups[gi] {
            Value::Array(items) => items.push(entry),
            group => *group = Value::Array(vec![entry]),
        }
        Ok(())
    }

    pub fn clear_bypass_assign(&mut self, slot: usize) -> Result<()> {
        self.checkpoint(None);
        let groups = self.ensure_fs_groups()?;
        Self::detach_fs_entry(groups, slot);
        Ok(())
    }

    pub fn set_fs_label_for(&mut self, target: &str, text: &str) -> Result<()> {
        let slots = self.bypass_blocks_on(target);
        if slots.is_empty() {
            return Err(Error::Invalid(format!(
                "footswitch {target} has no assignments"
            )));
        }
        self.checkpoint(None);
        for slot in slots {
            if let Some(e) = self.fs_entry_mut(slot) {
                if let Some(t) = e.get_mut(FS_TARGET) {
                    t.set(FST_LABEL, Value::Str(format!("{text}\0").into_bytes()));
                }
            }
        }
        Ok(())
    }

    pub fn reset_fs_label_for(&mut self, target: &str) -> Result<()> {
        let slots = self.bypass_blocks_on(target);
        if slots.is_empty() {
            return Ok(());
        }
        self.checkpoint(None);
        for slot in slots {
            let label = format!("{}\0", self.model_display(slot));
            if let Some(e) = self.fs_entry_mut(slot) {
                if let Some(t) = e.get_mut(FS_TARGET) {
                    t.set(FST_LABEL, Value::Str(label.into_bytes()));
                }
            }
        }
        Ok(())
    }

    pub fn set_fs_color_index_for(&mut self, target: &str, index: i64) -> Result<()> {
        if !(0..FS_COLOR_NAMES.len() as i64).contains(&index) {
            return Err(Error::Invalid(format!("color index out of range: {index}")));
        }
        let slots = self.bypass_blocks_on(target);
        if slots.is_empty() {
            return Err(Error::Invalid(format!(
                "footswitch {target} has no assignments"
            )));
        }
        self.checkpoint(None);
        for slot in slots {
            if let Some(e) = self.fs_entry_mut(slot) {
                e.set(FS_COLOR_INDEX, Value::Int(index));
                e.set(FS_COLOR_CUSTOM, Value::Bool(index != 0));
            }
        }
        Ok(())
    }

    pub fn footswitch_label_for_target(&self, target: &str) -> Option<String> {
        let labels: std::collections::BTreeSet<String> = self
            .bypass_blocks_on(target)
            .into_iter()
            .filter_map(|slot| self.footswitch_label_for(slot))
            .collect();
        match labels.len() {
            0 => None,
            1 => labels.into_iter().next(),
            _ => Some("Multiple".into()),
        }
    }

    fn controller_def_mut(&mut self, num: i64) -> Option<&mut Value> {
        let list = self.body.get_mut(BODY_CONTROLLER)?.array_mut()?;
        for group in list.iter_mut() {
            let Some(ctls) = group.array_mut() else {
                continue;
            };
            for ctl in ctls {
                let Some(def) = ctl.get_mut(CTL_DEF) else {
                    continue;
                };
                if def.get(CTLD_NUM).and_then(Value::as_i64) == Some(num) {
                    return Some(def);
                }
            }
        }
        None
    }

    pub fn set_controller_min_max(
        &mut self,
        slot: usize,
        param_idx: usize,
        lo: f64,
        hi: f64,
    ) -> Result<()> {
        let num = self
            .controllers_in_order()
            .into_iter()
            .find(|(s, p, _)| *s == slot && *p == param_idx)
            .map(|(_, _, num)| num)
            .ok_or_else(|| {
                Error::Invalid(format!("slot {slot} param {param_idx} has no controller"))
            })?;
        self.checkpoint(Some((2, slot as i64, param_idx as i64)));
        let def = self
            .controller_def_mut(num)
            .ok_or_else(|| Error::Invalid("controller definition disappeared".into()))?;
        def.set(CTLD_MIN, Value::F32(lo as f32));
        def.set(CTLD_MAX, Value::F32(hi as f32));
        Ok(())
    }

    pub fn clear_controller_assign(&mut self, slot: usize, param_idx: usize) -> Result<()> {
        let num = self
            .controllers_in_order()
            .into_iter()
            .find(|(s, p, _)| *s == slot && *p == param_idx)
            .map(|(_, _, num)| num)
            .ok_or_else(|| {
                Error::Invalid(format!("slot {slot} param {param_idx} has no controller"))
            })?;
        self.checkpoint(None);
        self.remove_controllers(&[num]);
        self.reset_snapshot_controller(num);
        Ok(())
    }

    fn reset_snapshot_controller(&mut self, num: i64) {
        if let Some(snaps) = self
            .body
            .get_mut(BODY_SNAPSHOTS)
            .and_then(|s| s.get_mut(SNAPS_LIST))
            .and_then(Value::array_mut)
        {
            for snap in snaps.iter_mut() {
                let Some(entries) = snap.get_mut(SNAP_CTL_VALUES).and_then(Value::array_mut) else {
                    continue;
                };
                for entry in entries.iter_mut() {
                    let Some(values) = entry.array_mut() else {
                        continue;
                    };
                    if values.len() >= 2 && values[1].as_i64() == Some(num - 1) {
                        values[0] = Value::Bool(false);
                        values[1] = Value::Int(SNAP_CTL_NONE);
                        values[2] = Value::Nil;
                    }
                }
            }
        }
    }

    // --- .pgp export ---

    pub fn to_pgp(&self, name: &str) -> Result<Json> {
        let meta = self.body.get(BODY_META).cloned().unwrap_or(Value::Nil);
        let mut tone = Map::new();
        tone.insert(
            "controller".into(),
            json!({ "dsp0": self.pgp_controllers() }),
        );
        tone.insert("dsp0".into(), self.pgp_dsp0()?);
        tone.insert("dsp1".into(), json!({}));
        tone.insert(
            "footswitch".into(),
            json!({ "dsp0": self.pgp_footswitch() }),
        );
        tone.insert("global".into(), self.pgp_global());
        if let Json::Object(snaps) = self.pgp_snapshots() {
            for (k, v) in snaps {
                tone.insert(k, v);
            }
        }
        let modified = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Ok(json!({
            "data": {
                "device": DEVICE_ID,
                "device_version": meta.get(35).and_then(Value::as_i64),
                "meta": {
                    "application": APP_NAME,
                    "appversion": APP_VERSION,
                    "build_sha": meta.get(37).map(l6helix::text_value).unwrap_or_default(),
                    "modifieddate": modified,
                    "name": name,
                },
                "tone": Json::Object(tone),
            },
            "meta": { "original": 0, "pbn": 0, "premium": 0 },
            "schema": PGP_SCHEMA,
            "version": PGP_VERSION,
        }))
    }

    fn pgp_dsp0(&self) -> Result<Json> {
        let mut out = Map::new();
        let mut slot = 0usize;
        for entry in self.chain()? {
            let class = entry_class(entry).unwrap_or(-1);
            let payload = entry.get(ENTRY_PAYLOAD).unwrap_or(&Value::Nil);
            match class {
                CLASS_INPUT => {
                    let values = payload
                        .get(IO_PARAMS)
                        .and_then(|n| n.get(PARAMS_VALUES))
                        .map(Value::array)
                        .unwrap_or(&[]);
                    let mut b = Map::new();
                    b.insert(
                        "@input".into(),
                        payload
                            .get(IO_INPUT_SETTING)
                            .and_then(Value::as_i64)
                            .map_or(Json::Null, |v| json!(v)),
                    );
                    b.insert("@model".into(), json!(INPUT_MODEL));
                    for (name, v) in INPUT_PARAM_NAMES.iter().zip(values) {
                        b.insert((*name).into(), value_to_json(v));
                    }
                    out.insert("input".into(), Json::Object(b));
                }
                CLASS_OUTPUT => {
                    let values = payload
                        .get(IO_PARAMS)
                        .and_then(|n| n.get(PARAMS_VALUES))
                        .map(Value::array)
                        .unwrap_or(&[]);
                    let mut b = Map::new();
                    b.insert("@model".into(), json!(OUTPUT_MODEL));
                    b.insert(
                        "@output".into(),
                        payload
                            .get(IO_OUTPUT_SETTING)
                            .and_then(Value::as_i64)
                            .map_or(Json::Null, |v| json!(v)),
                    );
                    for (name, v) in OUTPUT_PARAM_NAMES.iter().zip(values) {
                        b.insert((*name).into(), value_to_json(v));
                    }
                    out.insert("output".into(), Json::Object(b));
                }
                CLASS_EMPTY => {
                    out.insert(format!("block{slot}"), json!({ "@position": slot }));
                    slot += 1;
                }
                CLASS_BLOCK => {
                    out.insert(format!("block{slot}"), self.pgp_block(payload, slot)?);
                    slot += 1;
                }
                CLASS_LOOPER => {
                    return Err(Error::Invalid(format!(
                        "slot {slot}: .pgp export of the looper is not supported yet"
                    )));
                }
                _ => {}
            }
        }
        Ok(Json::Object(out))
    }

    fn pgp_block(&self, payload: &Value, position: usize) -> Result<Json> {
        let model_id = payload
            .get(BLK_MODEL)
            .and_then(|m| m.get(MODEL_ID))
            .and_then(Value::as_i64)
            .ok_or_else(|| Error::Invalid("block without model id".into()))?;
        let info = catalog::catalog().by_wire(model_id).ok_or_else(|| {
            Error::Invalid(format!(
                "block in slot {position}: model {model_id} outside the catalog"
            ))
        })?;
        let order = info
            .param_order
            .as_ref()
            .ok_or_else(|| Error::Invalid(format!("{}: no parameter order", info.name)))?;
        let values = payload
            .get(BLK_PARAMS)
            .and_then(|n| n.get(PARAMS_VALUES))
            .map(Value::array)
            .unwrap_or(&[]);
        let mut names = order.clone();
        // Firmware 2.50 drifted from the catalog: CabMicIr dropped the
        // trailing IrData param, and some models gained/lost trailing wires.
        // Keep exports usable; raw blobs preserve exact values.
        if values.len() + 1 == names.len() && names.last().map(String::as_str) == Some("IrData") {
            names.pop();
        }
        if values.len() > names.len() {
            for index in names.len()..values.len() {
                names.push(format!("Param{}", index + 1));
            }
        } else if values.len() < names.len() {
            names.truncate(values.len());
        }
        if values.len() != names.len() {
            return Err(Error::Invalid(format!(
                "{}: {} values vs {} names",
                info.name,
                values.len(),
                names.len()
            )));
        }
        let mut block = Map::new();
        block.insert(
            "@enabled".into(),
            payload
                .get(BLK_ENABLED)
                .and_then(Value::as_bool)
                .map_or(Json::Bool(false), Json::Bool),
        );
        block.insert("@model".into(), json!(info.name));
        if payload.get(BLK_CATEGORY).and_then(Value::as_i64) == Some(CATEGORY_AMP) {
            block.insert("@bypassvolume".into(), json!(1.0));
        }
        block.insert(
            "@no_snapshot_bypass".into(),
            Json::Bool(
                payload
                    .get(BLK_MODEL)
                    .and_then(|m| m.get(MODEL_NO_SNAPSHOT_BYPASS))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        );
        block.insert("@position".into(), json!(position));
        block.insert(
            "@type".into(),
            info.model_type.map_or(Json::Null, |t| json!(t)),
        );
        for (name, value) in names.iter().zip(values) {
            block.insert(name.clone(), value_to_json(value));
        }
        Ok(Json::Object(block))
    }

    fn pgp_controllers(&self) -> Json {
        let mut out = Map::new();
        for (slot, param_idx, num) in self.controllers_in_order() {
            let names = self.param_names(slot);
            let pname = names
                .get(param_idx)
                .cloned()
                .unwrap_or_else(|| format!("P{param_idx}"));
            let Some(def) = self.controller_def(num) else {
                continue;
            };
            let entry = json!({
                "@controller": num,
                "@max": def.get(CTLD_MAX).map(value_to_json).unwrap_or(Json::Null),
                "@min": def.get(CTLD_MIN).map(value_to_json).unwrap_or(Json::Null),
            });
            let key = format!("block{slot}");
            out.entry(key)
                .or_insert_with(|| Json::Object(Map::new()))
                .as_object_mut()
                .expect("object")
                .insert(pname, entry);
        }
        Json::Object(out)
    }

    fn controller_def(&self, num: i64) -> Option<&Value> {
        self.body
            .get(BODY_CONTROLLER)?
            .array()
            .iter()
            .flat_map(Value::array)
            .find_map(|ctl| {
                let def = ctl.get(CTL_DEF)?;
                (def.get(CTLD_NUM)?.as_i64()? == num).then_some(def)
            })
    }

    fn param_names(&self, slot: usize) -> Vec<String> {
        self.model_id(slot)
            .and_then(|id| catalog::catalog().by_wire(id))
            .and_then(|m| m.param_order.clone())
            .unwrap_or_default()
    }

    fn pgp_footswitch(&self) -> Json {
        let mut out = Map::new();
        let Some(groups) = self
            .body
            .get(BODY_FOOTSWITCH)
            .and_then(|fs| fs.get(FS_GROUPS))
            .map(Value::array)
        else {
            return Json::Object(out);
        };
        for (gi, group) in groups.iter().enumerate() {
            for entry in group.array() {
                let Some(target) = entry.get(FS_TARGET) else {
                    continue;
                };
                let Some(block) = target.get(FST_BLOCK).and_then(Value::as_i64) else {
                    continue;
                };
                let mut item = Map::new();
                item.insert(
                    "@fs_enabled".into(),
                    target
                        .get(FST_ENABLED)
                        .and_then(Value::as_bool)
                        .map_or(Json::Bool(false), Json::Bool),
                );
                item.insert("@fs_index".into(), json!(gi + 1));
                item.insert(
                    "@fs_label".into(),
                    json!(
                        target
                            .get(FST_LABEL)
                            .map(l6helix::text_value)
                            .unwrap_or_default()
                    ),
                );
                item.insert(
                    "@fs_ledcolor".into(),
                    json!(
                        target
                            .get(FST_LEDCOLOR)
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                    ),
                );
                item.insert(
                    "@fs_momentary".into(),
                    Json::Bool(
                        entry
                            .get(FS_MOMENTARY)
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    ),
                );
                if entry.get(FS_ORDER).and_then(Value::as_i64) == Some(0) {
                    item.insert("@fs_primary".into(), Json::Bool(true));
                }
                out.insert(format!("block{}", block - 1), Json::Object(item));
            }
        }
        Json::Object(out)
    }

    fn pgp_global(&self) -> Json {
        let glob = self.body.get(BODY_GLOBAL).cloned().unwrap_or(Value::Nil);
        let snaps = self.body.get(BODY_SNAPSHOTS).cloned().unwrap_or(Value::Nil);
        json!({
            "@current_snapshot": snaps.get(SNAPS_CURRENT).and_then(Value::as_u64).unwrap_or(0),
            "@cursor_group": "block0",
            "@model": "@global_params",
            "@pedalstate": snaps.get(SNAPS_PEDALSTATE).and_then(Value::as_u64).unwrap_or(0),
            "@tempo": glob.get(GLOBAL_TEMPO).map(value_to_json).unwrap_or(Json::Null),
        })
    }

    fn pgp_snapshots(&self) -> Json {
        let snaps = self.body.get(BODY_SNAPSHOTS).cloned().unwrap_or(Value::Nil);
        let controllers = self.controllers_in_order();
        let mut out = Map::new();
        for (i, snap) in snaps
            .get(SNAPS_LIST)
            .map(Value::array)
            .unwrap_or(&[])
            .iter()
            .enumerate()
        {
            let enables = snap.get(SNAP_ENABLES).map(Value::array).unwrap_or(&[]);
            let mut by_num: BTreeMap<i64, &Value> = BTreeMap::new();
            for entry in snap.get(SNAP_CTL_VALUES).map(Value::array).unwrap_or(&[]) {
                let a = entry.array();
                if a.len() >= 3 && !a[2].is_nil() {
                    if let Some(num) = a[1].as_i64() {
                        by_num.insert(num, entry);
                    }
                }
            }
            let mut ctl_out = Map::new();
            for (slot, param_idx, num) in &controllers {
                let Some(entry) = by_num.get(&(num - 1)) else {
                    continue;
                };
                let names = self.param_names(*slot);
                let pname = names
                    .get(*param_idx)
                    .cloned()
                    .unwrap_or_else(|| format!("P{param_idx}"));
                let ctl = json!({
                    "@fs_enabled": entry.array().first().and_then(Value::as_bool).unwrap_or(false),
                    "@value": entry.array().get(2).map(value_to_json).unwrap_or(Json::Null),
                });
                ctl_out
                    .entry(format!("block{slot}"))
                    .or_insert_with(|| Json::Object(Map::new()))
                    .as_object_mut()
                    .expect("object")
                    .insert(pname, ctl);
            }
            let mut blocks = Map::new();
            for j in 0..10 {
                if let Some(pair) = enables.get(j + 1) {
                    let enabled = pair
                        .array()
                        .get(1)
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    blocks.insert(format!("block{j}"), Json::Bool(enabled));
                }
            }
            out.insert(
                format!("snapshot{i}"),
                json!({
                    "@ledcolor": snap.get(SNAP_LEDCOLOR).and_then(Value::as_i64).unwrap_or(0),
                    "@name": snap.get(SNAP_NAME).map(l6helix::text_value).unwrap_or_default(),
                    "@pedalstate": snap.get(11).and_then(Value::as_i64).unwrap_or(0),
                    "@tempo": snap.get(SNAP_TEMPO).map(value_to_json).unwrap_or(Json::Null),
                    "@valid": snap.get(SNAP_VALID).and_then(Value::as_bool).unwrap_or(false),
                    "blocks": { "dsp0": Json::Object(blocks) },
                    "controllers": { "dsp0": Json::Object(ctl_out) },
                }),
            );
        }
        Json::Object(out)
    }

    // --- .pgp import ---

    pub fn from_pgp(pgp: &Json) -> Result<(Self, Vec<String>)> {
        let tone = pgp
            .get("data")
            .and_then(|d| d.get("tone"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let dsp0 = tone.get("dsp0").cloned().unwrap_or_else(|| json!({}));
        let footswitch = tone
            .get("footswitch")
            .and_then(|f| f.get("dsp0"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let controllers = tone
            .get("controller")
            .and_then(|f| f.get("dsp0"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut warnings = Vec::new();
        let mut body = Value::Map(Vec::new());
        body.set(0, pgp_to_dsp0(&dsp0, &mut warnings)?);
        body.set(1, Value::Map(Vec::new()));
        body.set(2, Value::Map(Vec::new()));
        body.set(3, pgp_to_footswitch(&footswitch));
        body.set(4, pgp_to_controllers(&controllers, &dsp0));
        body.set(
            5,
            Value::Map(vec![(
                Value::Int(GLOBAL_TEMPO),
                tone.get("global")
                    .and_then(|g| g.get("@tempo"))
                    .and_then(Json::as_f64)
                    .map_or(Value::F32(120.0), |t| Value::F32(t as f32)),
            )]),
        );
        body.set(
            7,
            pgp_to_meta(pgp.get("data").cloned().unwrap_or(Json::Null)),
        );
        body.set(10, pgp_to_snapshots(&tone));
        Ok((Self::from_body(body), warnings))
    }

    /// Import a `.pgp` while borrowing the structural keys that the `.pgp`
    /// format does not carry (keys 1, 2, 6, 12, extra snapshot state and
    /// globals) from a real POD Go body. Use this for pedal writes/restores.
    pub fn from_pgp_with_template(
        pgp: &Json,
        template_body: &Value,
    ) -> Result<(Self, Vec<String>)> {
        let (built, warnings) = Self::from_pgp(pgp)?;
        let mut body = template_body.clone();
        for key in [0, 3, 4, 7] {
            if let Some(value) = built.body.get(key) {
                body.set(key, value.clone());
            }
        }
        let mut globals = template_body
            .get(5)
            .cloned()
            .unwrap_or_else(|| Value::Map(Vec::new()));
        if let Some(tempo) = built.body.get(5).and_then(|g| g.get(16)) {
            globals.set(16, tempo.clone());
        }
        body.set(5, globals);
        let mut snapshots = template_body
            .get(10)
            .cloned()
            .unwrap_or_else(|| Value::Map(Vec::new()));
        if let Some(built_snaps) = built.body.get(10) {
            for key in [6, 8] {
                if let Some(value) = built_snaps.get(key) {
                    snapshots.set(key, value.clone());
                }
            }
            let template_ctl = template_body
                .get(10)
                .and_then(|s| s.get(10))
                .map(Value::array)
                .and_then(|list| list.first())
                .and_then(|snap| snap.get(1))
                .cloned();
            let mut list = built_snaps
                .get(10)
                .map(Value::array)
                .unwrap_or(&[])
                .to_vec();
            if let Some(ctl) = template_ctl {
                for snap in &mut list {
                    if let Value::Map(entries) = snap {
                        if !entries.iter().any(|(key, _)| key.as_i64() == Some(1)) {
                            entries.push((Value::Int(1), ctl.clone()));
                        }
                    }
                }
            }
            snapshots.set(10, Value::Array(list));
        }
        body.set(10, snapshots);
        Ok((Self::from_body(body), warnings))
    }

    pub fn io_param_meta(io: Io) -> Vec<(&'static str, &'static str, catalog::ParamSpec)> {
        // Ranges come from the official io.models resource; labels mirror the
        // Python implementation's IO_PARAM_META.
        match io {
            Io::Input => vec![
                (
                    "noiseGate",
                    "Input Gate",
                    catalog::ParamSpec {
                        min: None,
                        max: None,
                        is_bool: true,
                        value_type: Some(2),
                        display_type: Some("off_on".into()),
                    },
                ),
                (
                    "threshold",
                    "Threshold",
                    catalog::ParamSpec {
                        min: Some(-96.0),
                        max: Some(0.0),
                        is_bool: false,
                        value_type: Some(1),
                        display_type: Some("volume".into()),
                    },
                ),
                (
                    "decay",
                    "Decay",
                    catalog::ParamSpec {
                        min: Some(0.01),
                        max: Some(1.0),
                        is_bool: false,
                        value_type: Some(1),
                        display_type: Some("time_ms".into()),
                    },
                ),
            ],
            Io::Output => vec![
                (
                    "pan",
                    "Pan",
                    catalog::ParamSpec {
                        min: Some(0.0),
                        max: Some(1.0),
                        is_bool: false,
                        value_type: Some(1),
                        display_type: Some("pan".into()),
                    },
                ),
                (
                    "gain",
                    "Level",
                    catalog::ParamSpec {
                        min: Some(-120.0),
                        max: Some(20.0),
                        is_bool: false,
                        value_type: Some(1),
                        display_type: Some("volume".into()),
                    },
                ),
            ],
        }
    }
}

fn value_to_json(value: &Value) -> Json {
    match value {
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(n) => json!(n),
        Value::UInt(n) => json!(n),
        Value::F32(x) => json!(*x),
        Value::F64(x) => json!(*x),
        Value::Str(b) | Value::Bin(b) => json!(String::from_utf8_lossy(b)),
        Value::Nil => Json::Null,
        Value::Array(a) => Json::Array(a.iter().map(value_to_json).collect()),
        Value::Map(_) => Json::Null,
        Value::Ext(_, _) => Json::Null,
    }
}

fn json_to_value(value: &Json) -> Value {
    if let Some(b) = value.as_bool() {
        Value::Bool(b)
    } else if let Some(n) = value.as_i64() {
        Value::Int(n)
    } else if let Some(n) = value.as_f64() {
        Value::F32(n as f32)
    } else if let Some(s) = value.as_str() {
        Value::Str(s.as_bytes().to_vec())
    } else {
        Value::F32(0.0)
    }
}

fn pgp_to_dsp0(dsp0: &Json, warnings: &mut Vec<String>) -> Result<Value> {
    let mut entries = Vec::new();
    if let Some(input) = dsp0.get("input") {
        entries.push(pgp_to_input(input));
    }
    let mut blocks: Vec<(&String, &Json)> = dsp0
        .as_object()
        .map(|o| o.iter().filter(|(k, _)| k.starts_with("block")).collect())
        .unwrap_or_default();
    blocks.sort_by(|a, b| a.0.cmp(b.0));
    for (_, value) in blocks {
        let Some(model) = value.get("@model").and_then(Json::as_str) else {
            entries.push(Value::Map(vec![
                (Value::Int(ENTRY_CLASS), Value::Int(CLASS_EMPTY)),
                (Value::Int(ENTRY_PAYLOAD), Value::Nil),
            ]));
            continue;
        };
        match catalog::catalog().info(model) {
            Some(info)
                if info.wire_id.is_some()
                    && info.param_order.is_some()
                    && info.wire_category.is_some() =>
            {
                entries.push(pgp_to_block(value, info));
            }
            _ => {
                warnings.push(model.to_string());
                entries.push(Value::Map(vec![
                    (Value::Int(ENTRY_CLASS), Value::Int(CLASS_EMPTY)),
                    (Value::Int(ENTRY_PAYLOAD), Value::Nil),
                ]));
            }
        }
    }
    if let Some(output) = dsp0.get("output") {
        entries.push(pgp_to_output(output));
    }
    Ok(Value::Map(vec![
        (Value::Int(21), Value::UInt(0)),
        (Value::Int(DSP_CHAIN), Value::Array(entries)),
    ]))
}

fn pgp_to_input(value: &Json) -> Value {
    Value::Map(vec![
        (Value::Int(ENTRY_CLASS), Value::Int(CLASS_INPUT)),
        (
            Value::Int(ENTRY_PAYLOAD),
            Value::Map(vec![
                (
                    Value::Int(IO_INPUT_SETTING),
                    Value::Int(value.get("@input").and_then(Json::as_i64).unwrap_or(0)),
                ),
                (
                    Value::Int(IO_PARAMS),
                    Value::Map(vec![
                        (Value::Int(PARAMS_TOTAL), Value::Int(3)),
                        (Value::Int(PARAMS_SNAPSHOTTABLE), Value::Int(3)),
                        (
                            Value::Int(PARAMS_VALUES),
                            Value::Array(vec![
                                Value::Bool(
                                    value
                                        .get("noiseGate")
                                        .and_then(Json::as_bool)
                                        .unwrap_or(false),
                                ),
                                Value::F32(
                                    value
                                        .get("threshold")
                                        .and_then(Json::as_f64)
                                        .unwrap_or(-96.0)
                                        as f32,
                                ),
                                Value::F32(
                                    value.get("decay").and_then(Json::as_f64).unwrap_or(0.1) as f32,
                                ),
                            ]),
                        ),
                    ]),
                ),
            ]),
        ),
    ])
}

fn pgp_to_output(value: &Json) -> Value {
    Value::Map(vec![
        (Value::Int(ENTRY_CLASS), Value::Int(CLASS_OUTPUT)),
        (
            Value::Int(ENTRY_PAYLOAD),
            Value::Map(vec![
                (
                    Value::Int(IO_OUTPUT_SETTING),
                    Value::Int(value.get("@output").and_then(Json::as_i64).unwrap_or(0)),
                ),
                (
                    Value::Int(IO_PARAMS),
                    Value::Map(vec![
                        (Value::Int(PARAMS_TOTAL), Value::Int(2)),
                        (Value::Int(PARAMS_SNAPSHOTTABLE), Value::Int(2)),
                        (
                            Value::Int(PARAMS_VALUES),
                            Value::Array(vec![
                                Value::F32(
                                    value.get("pan").and_then(Json::as_f64).unwrap_or(0.5) as f32
                                ),
                                Value::F32(
                                    value.get("gain").and_then(Json::as_f64).unwrap_or(0.0) as f32
                                ),
                            ]),
                        ),
                    ]),
                ),
            ]),
        ),
    ])
}

fn pgp_to_block(value: &Json, info: &catalog::ModelInfo) -> Value {
    let order = info.param_order.as_ref().expect("checked by caller");
    let mut values: Vec<Value> = Vec::new();
    for name in order {
        if let Some(raw) = value.get(name) {
            values.push(json_to_value(raw));
        } else if name == "IrData" {
            // Firmware 2.50 dropped CabMicIr's trailing IrData wire value.
            continue;
        } else {
            values.push(catalog::default_value(info, name));
        }
    }
    let mut extras: Vec<(usize, &String)> = value
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter(|(key, _)| !key.starts_with('@') && !order.iter().any(|name| name == *key))
                .map(|(key, _)| {
                    let index = key
                        .strip_prefix("Param")
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0);
                    (index, key)
                })
                .collect()
        })
        .unwrap_or_default();
    extras.sort_by_key(|(index, _)| *index);
    for (_, key) in extras {
        if let Some(raw) = value.get(key) {
            values.push(json_to_value(raw));
        }
    }
    let n_extras = order.iter().filter(|p| p.starts_with('@')).count();
    let enabled = value
        .get("@enabled")
        .and_then(Json::as_bool)
        .unwrap_or(true);
    Value::Map(vec![
        (Value::Int(ENTRY_CLASS), Value::Int(CLASS_BLOCK)),
        (
            Value::Int(ENTRY_PAYLOAD),
            Value::Map(vec![
                (
                    Value::Int(BLK_CATEGORY),
                    Value::Int(info.wire_category.unwrap_or(0)),
                ),
                (Value::Int(BLK_ENABLED), Value::Bool(enabled)),
                (
                    Value::Int(BLK_PARAMS),
                    Value::Map(vec![
                        (Value::Int(PARAMS_TOTAL), Value::Int(values.len() as i64)),
                        (
                            Value::Int(PARAMS_SNAPSHOTTABLE),
                            Value::Int((values.len() - n_extras) as i64),
                        ),
                        (Value::Int(PARAMS_VALUES), Value::Array(values)),
                    ]),
                ),
                (
                    Value::Int(BLK_PARAMS_AUX),
                    Value::Map(vec![
                        (Value::Int(PARAMS_TOTAL), Value::Int(0)),
                        (Value::Int(PARAMS_SNAPSHOTTABLE), Value::Int(0)),
                        (Value::Int(PARAMS_VALUES), Value::Array(Vec::new())),
                    ]),
                ),
                (
                    Value::Int(BLK_MODEL),
                    Value::Map(vec![
                        (
                            Value::Int(MODEL_NO_SNAPSHOT_BYPASS),
                            Value::Bool(
                                value
                                    .get("@no_snapshot_bypass")
                                    .and_then(Json::as_bool)
                                    .unwrap_or(false),
                            ),
                        ),
                        (Value::Int(MODEL_ID), Value::Int(info.wire_id.unwrap_or(-1))),
                        (Value::Int(MODEL_UNKNOWN_26), Value::Int(-1)),
                    ]),
                ),
            ]),
        ),
    ])
}

fn block_key_to_slot(key: &str) -> usize {
    key.trim_start_matches("block").parse().unwrap_or(0)
}

fn pgp_to_footswitch(tone_fs: &Json) -> Value {
    let mut groups: Vec<Value> = vec![Value::Nil; 9];
    if let Some(obj) = tone_fs.as_object() {
        for (key, entry) in obj {
            let slot = block_key_to_slot(key);
            let gi = entry.get("@fs_index").and_then(Json::as_i64).unwrap_or(1) - 1;
            if gi < 0 || gi as usize >= groups.len() {
                continue;
            }
            let new_entry = Value::Map(vec![
                (
                    Value::Int(FS_ORDER),
                    Value::Int(
                        if entry
                            .get("@fs_primary")
                            .and_then(Json::as_bool)
                            .unwrap_or(false)
                        {
                            0
                        } else {
                            999
                        },
                    ),
                ),
                (
                    Value::Int(FS_TARGET),
                    Value::Map(vec![
                        (Value::Int(0), Value::Int(1)),
                        (
                            Value::Int(FST_LABEL),
                            Value::Str(
                                format!(
                                    "{}\0",
                                    entry.get("@fs_label").and_then(Json::as_str).unwrap_or("")
                                )
                                .into_bytes(),
                            ),
                        ),
                        (
                            Value::Int(FST_LEDCOLOR),
                            Value::Int(
                                entry
                                    .get("@fs_ledcolor")
                                    .and_then(Json::as_i64)
                                    .unwrap_or(0),
                            ),
                        ),
                        (
                            Value::Int(FST_ENABLED),
                            Value::Bool(
                                entry
                                    .get("@fs_enabled")
                                    .and_then(Json::as_bool)
                                    .unwrap_or(true),
                            ),
                        ),
                        (Value::Int(FST_BLOCK), Value::Int(slot as i64 + 1)),
                    ]),
                ),
                (
                    Value::Int(FS_MOMENTARY),
                    Value::Bool(
                        entry
                            .get("@fs_momentary")
                            .and_then(Json::as_bool)
                            .unwrap_or(false),
                    ),
                ),
                (Value::Int(13), Value::Bool(false)),
                (Value::Int(14), Value::Str(b"\0".to_vec())),
                (Value::Int(FS_COLOR_CUSTOM), Value::Bool(false)),
                (Value::Int(FS_COLOR_INDEX), Value::Int(0)),
            ]);
            let group = &mut groups[gi as usize];
            match group {
                Value::Array(a) => a.push(new_entry),
                _ => *group = Value::Array(vec![new_entry]),
            }
        }
    }
    for group in groups.iter_mut() {
        let Some(entries) = group.array_mut() else {
            continue;
        };
        entries.sort_by_key(|e| e.get(FS_ORDER).and_then(Value::as_i64).unwrap_or(999));
        for (i, entry) in entries.iter_mut().enumerate() {
            entry.set(FS_ORDER, Value::Int(i as i64));
        }
    }
    Value::Map(vec![
        (Value::Int(7), Value::Int(2)),
        (Value::Int(FS_GROUPS), Value::Array(groups)),
    ])
}

fn pgp_to_controllers(tone_ctl: &Json, dsp0: &Json) -> Value {
    let mut out: Vec<Value> = vec![Value::Nil; 12];
    if let Some(obj) = tone_ctl.as_object() {
        for (key, params) in obj {
            let slot = block_key_to_slot(key);
            let Some(params) = params.as_object() else {
                continue;
            };
            for (pname, info) in params {
                let num = info.get("@controller").and_then(Json::as_i64).unwrap_or(0);
                if num <= 0 {
                    continue;
                }
                let param_idx = param_name_to_idx(key, pname, dsp0);
                while out.len() <= num as usize {
                    out.push(Value::Nil);
                }
                let def = Value::Map(vec![
                    (Value::Int(CTLD_NUM), Value::Int(num)),
                    (Value::Int(1), Value::Int(4)),
                    (
                        Value::Int(CTLD_MIN),
                        json_to_value(info.get("@min").unwrap_or(&Json::from(0.0))),
                    ),
                    (
                        Value::Int(CTLD_MAX),
                        json_to_value(info.get("@max").unwrap_or(&Json::from(1.0))),
                    ),
                    (Value::Int(CTLD_PARAM), Value::Int(param_idx as i64)),
                    (Value::Int(5), Value::Int(slot as i64 + 1)),
                    (
                        Value::Int(6),
                        Value::Map(vec![
                            (Value::Int(28), Value::Int(0)),
                            (Value::Int(29), Value::Int(0)),
                            (Value::Int(41), Value::Bool(false)),
                        ]),
                    ),
                    (Value::Int(7), Value::Int(0)),
                ]);
                let entry = Value::Map(vec![
                    (Value::Int(0), Value::Int(num - 1)),
                    (Value::Int(CTL_DEF), def),
                ]);
                let idx = num as usize;
                match &mut out[idx] {
                    Value::Array(a) => a.push(entry),
                    _ => out[idx] = Value::Array(vec![entry]),
                }
            }
        }
    }
    Value::Array(out)
}

fn param_name_to_idx(block_key: &str, pname: &str, dsp0: &Json) -> usize {
    let model = dsp0
        .get(block_key)
        .and_then(|b| b.get("@model"))
        .and_then(Json::as_str)
        .unwrap_or("");
    catalog::catalog()
        .info(model)
        .and_then(|i| i.param_order.as_ref())
        .and_then(|order| order.iter().position(|p| p == pname))
        .unwrap_or(0)
}

fn pgp_to_meta(data: Json) -> Value {
    let dev_ver = data
        .get("device_version")
        .and_then(Json::as_i64)
        .map_or(Value::Nil, Value::Int);
    let sha = data
        .get("meta")
        .and_then(|m| m.get("build_sha"))
        .and_then(Json::as_str)
        .unwrap_or("");
    Value::Map(vec![
        (Value::Int(35), dev_ver),
        (Value::Int(36), Value::Str(b"P34\0".to_vec())),
        (
            Value::Int(37),
            Value::Str(if sha.is_empty() {
                Vec::new()
            } else {
                format!("{sha}\0").into_bytes()
            }),
        ),
    ])
}

fn pgp_to_snapshots(tone: &Json) -> Value {
    let mut ctl_map: BTreeMap<(String, String), i64> = BTreeMap::new();
    if let Some(obj) = tone
        .get("controller")
        .and_then(|c| c.get("dsp0"))
        .and_then(Json::as_object)
    {
        for (bk, params) in obj {
            if let Some(params) = params.as_object() {
                for (pname, info) in params {
                    if let Some(num) = info.get("@controller").and_then(Json::as_i64) {
                        ctl_map.insert((bk.clone(), pname.clone()), num);
                    }
                }
            }
        }
    }
    let global_info = tone.get("global").cloned().unwrap_or_else(|| json!({}));
    let current_snapshot = global_info
        .get("@current_snapshot")
        .and_then(Json::as_i64)
        .unwrap_or(0);
    let pedalstate = global_info
        .get("@pedalstate")
        .and_then(Json::as_i64)
        .unwrap_or(0);

    let mut snap_list = Vec::new();
    for i in 0..4 {
        let snap_data = tone
            .get(format!("snapshot{i}"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let blocks = snap_data
            .get("blocks")
            .and_then(|b| b.get("dsp0"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let snap_controllers = snap_data
            .get("controllers")
            .and_then(|b| b.get("dsp0"))
            .cloned()
            .unwrap_or_else(|| json!({}));

        let mut enables = vec![Value::Array(vec![Value::Bool(false), Value::Bool(true)])];
        for j in 0..10 {
            let enabled = blocks
                .get(format!("block{j}"))
                .and_then(Json::as_bool)
                .unwrap_or(true);
            enables.push(Value::Array(vec![Value::Bool(false), Value::Bool(enabled)]));
        }
        enables.push(Value::Array(vec![Value::Bool(false), Value::Bool(true)]));

        let mut ctl_values = Vec::new();
        for ctl_num in 1..=64 {
            let mut found = false;
            for ((bk, pname), n) in &ctl_map {
                if *n != ctl_num {
                    continue;
                }
                if let Some(sc) = snap_controllers.get(bk).and_then(|b| b.get(pname)) {
                    ctl_values.push(Value::Array(vec![
                        Value::Bool(
                            sc.get("@fs_enabled")
                                .and_then(Json::as_bool)
                                .unwrap_or(false),
                        ),
                        Value::Int(ctl_num - 1),
                        sc.get("@value").map(json_to_value).unwrap_or(Value::Nil),
                    ]));
                    found = true;
                    break;
                }
            }
            if !found {
                ctl_values.push(Value::Array(vec![
                    Value::Bool(false),
                    Value::Int(SNAP_CTL_NONE),
                    Value::Nil,
                ]));
            }
        }

        let default_name = format!("SNAPSHOT {}", i + 1);
        let name = format!(
            "{}\0",
            snap_data
                .get("@name")
                .and_then(Json::as_str)
                .unwrap_or(&default_name)
        );
        snap_list.push(Value::Map(vec![
            (
                Value::Int(SNAP_VALID),
                Value::Bool(
                    snap_data
                        .get("@valid")
                        .and_then(Json::as_bool)
                        .unwrap_or(false),
                ),
            ),
            (Value::Int(SNAP_CTL_VALUES), Value::Array(ctl_values)),
            (Value::Int(SNAP_ENABLES), Value::Array(enables)),
            (Value::Int(SNAP_NAME), Value::Str(name.into_bytes())),
            (
                Value::Int(SNAP_TEMPO),
                Value::F32(
                    snap_data
                        .get("@tempo")
                        .and_then(Json::as_f64)
                        .unwrap_or(120.0) as f32,
                ),
            ),
            (
                Value::Int(11),
                Value::Int(
                    snap_data
                        .get("@pedalstate")
                        .and_then(Json::as_i64)
                        .unwrap_or(0),
                ),
            ),
            (
                Value::Int(SNAP_LEDCOLOR),
                Value::Int(
                    snap_data
                        .get("@ledcolor")
                        .and_then(Json::as_i64)
                        .unwrap_or(0),
                ),
            ),
        ]));
    }
    Value::Map(vec![
        (Value::Int(SNAPS_CURRENT), Value::Int(current_snapshot)),
        (Value::Int(SNAPS_PEDALSTATE), Value::Int(pedalstate)),
        (Value::Int(SNAPS_LIST), Value::Array(snap_list)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypass_assignment_roundtrip() {
        let message = include_bytes!("../../../../tests/fixtures/spec02_knob.bin");
        let blob = crate::l6helix::extract_blob(message).expect("fixture");
        let preset = crate::l6helix::parse_blob(&blob).expect("decode");
        let mut editor = PresetEditor::new(preset);
        let slot = (0..editor.chain_positions().len())
            .find(|s| editor.model_id(*s).is_some())
            .expect("a non-empty slot");
        editor.set_bypass_assign(slot, "FS3").unwrap();
        assert_eq!(editor.bypass_assignments().get(&slot).unwrap(), "FS3");
        editor.set_fs_label_for("FS3", "Lead").unwrap();
        assert_eq!(editor.footswitch_label_for(slot).as_deref(), Some("Lead"));
        editor.set_fs_color_index_for("FS3", 2).unwrap();
        assert_eq!(editor.footswitch_color_index_for(slot), 2);
        editor.clear_bypass_assign(slot).unwrap();
        assert!(!editor.bypass_assignments().contains_key(&slot));
    }

    #[test]
    fn cab_mic_ir_omits_trailing_irdata_in_firmware_250() {
        let message = include_bytes!("../../../../tests/fixtures/spec02_knob.bin");
        let blob = crate::l6helix::extract_blob(message).expect("fixture");
        let preset = crate::l6helix::parse_blob(&blob).expect("decode");
        let mut editor = PresetEditor::new(preset);
        let slot = (0..editor.chain_positions().len())
            .find(|slot| editor.model_id(*slot).is_some())
            .expect("a block");
        let entry = editor.slot_entry_mut(slot).unwrap();
        entry
            .get_mut(ENTRY_PAYLOAD)
            .unwrap()
            .get_mut(BLK_MODEL)
            .unwrap()
            .set(MODEL_ID, Value::Int(548));
        entry_params_node_mut(entry)
            .unwrap()
            .set(PARAMS_VALUES, Value::Array(vec![Value::F32(0.5); 7]));
        let pgp = editor.to_pgp("CabMicIr").unwrap();
        let block = pgp["data"]["tone"]["dsp0"]
            .as_object()
            .unwrap()
            .values()
            .find_map(|block| {
                let block = block.as_object()?;
                (block.get("@model").and_then(Json::as_str) == Some("HD2_CabMicIr_1x12USDeluxe"))
                    .then_some(block)
            })
            .expect("mutated block is exported");
        assert_eq!(block["@model"], "HD2_CabMicIr_1x12USDeluxe");
        let params: Vec<&String> = block.keys().filter(|key| !key.starts_with('@')).collect();
        assert_eq!(params.len(), 7);
        assert!(!block.contains_key("IrData"));
    }

    #[test]
    fn pgp_with_template_keeps_structural_body_keys() {
        let message = include_bytes!("../../../../tests/fixtures/spec02_knob.bin");
        let raw = crate::l6helix::extract_blob(message).expect("fixture");
        let template = crate::l6helix::parse_blob(&raw).expect("decode").body;
        let pgp: Json = serde_json::from_str(
            &std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../tests/fixtures/spec02_a.pgp"
            ))
            .unwrap(),
        )
        .unwrap();
        let (editor, warnings) = PresetEditor::from_pgp_with_template(&pgp, &template).unwrap();
        assert!(warnings.is_empty());
        let body = editor.to_blob().unwrap();
        let decoded = crate::l6helix::parse_blob(&body).unwrap().body;
        for key in [1, 2, 6, 12] {
            assert_eq!(
                decoded.get(key).is_some(),
                template.get(key).is_some(),
                "template structural key {key} survives"
            );
        }
        assert!(decoded.get(2).and_then(|m| m.get(0)).is_some());
        assert!(decoded.get(2).and_then(|m| m.get(1)).is_some());
        assert_eq!(
            decoded.get(12).map(Value::array).map(<[Value]>::len),
            template.get(12).map(Value::array).map(<[Value]>::len)
        );
        let snap = decoded
            .get(10)
            .and_then(|s| s.get(10))
            .map(Value::array)
            .and_then(|list| list.first())
            .expect("snapshot");
        assert!(snap.get(1).is_some(), "snapshot key 1 is present");
    }

    #[test]
    fn snapshot_rename_roundtrip() {
        let message = include_bytes!("../../../../tests/fixtures/spec02_knob.bin");
        let blob = crate::l6helix::extract_blob(message).expect("fixture");
        let preset = crate::l6helix::parse_blob(&blob).expect("decode");
        let mut editor = PresetEditor::new(preset);
        editor.rename_snapshot(1, "Chorus").unwrap();
        assert_eq!(editor.preset().unwrap().snapshots[1].name, "Chorus");
        editor.undo();
        assert_ne!(editor.preset().unwrap().snapshots[1].name, "Chorus");
        assert!(editor.rename_snapshot(0, "   ").is_err());
    }

    #[test]
    fn edit_and_pgp_roundtrip() {
        let message = include_bytes!("../../../../tests/fixtures/spec02_knob.bin");
        let blob = crate::l6helix::extract_blob(message).expect("fixture is an object-22 response");
        let preset = crate::l6helix::parse_blob(&blob).expect("fixture decodes");
        assert!(!preset.chain.is_empty());
        let mut editor = PresetEditor::new(preset);
        let slot = editor
            .chain_positions()
            .iter()
            .enumerate()
            .find_map(|(slot, _)| editor.model_id(slot).map(|_| slot));
        let Some(slot) = slot else { return };
        editor.set_bypass(slot, false).unwrap();
        let pgp = editor.to_pgp("Test").unwrap();
        let (imported, warnings) = PresetEditor::from_pgp(&pgp).unwrap();
        assert!(warnings.is_empty());
        let blob = imported.to_blob().unwrap();
        let reparsed = crate::l6helix::parse_blob(&blob).unwrap();
        assert!(!reparsed.chain.is_empty());
    }
}
