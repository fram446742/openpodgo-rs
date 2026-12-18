//! Device-neutral views shared by the CLI and the GUI.
//!
//! A [`PresetView`] is a snapshot of what the editor draws: chain sections,
//! blocks, parameter values/kinds and snapshots. Both the POD Go codec and the
//! HX document are projected into this shape, so the GUI has one renderer.

use crate::catalog::{self, ParamSpec};
use crate::controls;
use crate::editor::{Io, PresetEditor};
use crate::l6helix::Preset;
use crate::value::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    PodGo,
    Hx,
}

impl Family {
    pub fn label(self) -> &'static str {
        match self {
            Family::PodGo => "POD Go",
            Family::Hx => "HX / Helix",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamValue {
    Float(f32),
    Int(i64),
    Bool(bool),
}

impl ParamValue {
    pub fn from_value(value: &Value) -> Self {
        match value {
            Value::Bool(b) => ParamValue::Bool(*b),
            Value::Int(n) => ParamValue::Int(*n),
            Value::UInt(n) => ParamValue::Int(*n as i64),
            Value::F32(x) => ParamValue::Float(*x),
            Value::F64(x) => ParamValue::Float(*x as f32),
            _ => ParamValue::Float(0.0),
        }
    }

    pub fn to_value(self) -> Value {
        match self {
            ParamValue::Float(x) => Value::F32(x),
            ParamValue::Int(n) => Value::Int(n),
            ParamValue::Bool(b) => Value::Bool(b),
        }
    }

    pub fn as_f32(self) -> f32 {
        match self {
            ParamValue::Float(x) => x,
            ParamValue::Int(n) => n as f32,
            ParamValue::Bool(b) => {
                if b {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }

    pub fn as_f64(self) -> f64 {
        self.as_f32() as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamKind {
    Float { min: f32, max: f32 },
    Int { min: i64, max: i64 },
    Bool,
}

#[derive(Debug, Clone)]
pub struct ParamView {
    pub index: usize,
    /// The model within the block: 0 for the primary model (or the only
    /// model), 1 for the cab in an HX Amp+Cab block.
    pub model_slot: i64,
    pub name: String,
    pub value: ParamValue,
    pub kind: ParamKind,
    /// Labelled discrete choices (bool, selector) when the catalog defines
    /// them; `None` means render a checkbox/slider/drag control.
    pub labels: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct PairedModelView {
    pub model_id: i64,
    pub name: String,
    pub params: Vec<ParamView>,
}

#[derive(Debug, Clone)]
pub struct BlockView {
    /// Position used for moves and edits within this preset: POD Go chain
    /// slot (blocks only), HX flattened slot position.
    pub slot: usize,
    /// Raw index used by the POD Go write command.
    pub wire: i64,
    pub model_id: i64,
    pub model_name: String,
    pub category: String,
    pub category_key: String,
    pub enabled: bool,
    pub params: Vec<ParamView>,
    pub paired: Option<PairedModelView>,
}

#[derive(Debug, Clone)]
pub enum ChainItem {
    Block(BlockView),
    Empty { slot: usize },
}

#[derive(Debug, Clone)]
pub struct ChainSection {
    pub path: usize,
    pub branch: Option<usize>,
    pub label: String,
    pub items: Vec<ChainItem>,
}

#[derive(Debug, Clone)]
pub struct SnapshotView {
    pub name: String,
    pub valid: bool,
    pub tempo: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct PresetView {
    pub family: Family,
    pub product: String,
    pub firmware: String,
    pub tempo: Option<f32>,
    pub current_snapshot: usize,
    pub snapshots: Vec<SnapshotView>,
    pub sections: Vec<ChainSection>,
    pub input_params: Vec<ParamView>,
    pub output_params: Vec<ParamView>,
}

impl PresetView {
    pub fn find_block(&self, slot: usize) -> Option<&BlockView> {
        self.sections
            .iter()
            .flat_map(|section| section.items.iter())
            .find_map(|item| match item {
                ChainItem::Block(block) if block.slot == slot => Some(block),
                _ => None,
            })
    }

    pub fn find_block_mut(&mut self, slot: usize) -> Option<&mut BlockView> {
        self.sections
            .iter_mut()
            .flat_map(|section| section.items.iter_mut())
            .find_map(|item| match item {
                ChainItem::Block(block) if block.slot == slot => Some(block),
                _ => None,
            })
    }

    pub fn blocks(&self) -> impl Iterator<Item = &BlockView> {
        self.sections
            .iter()
            .flat_map(|section| section.items.iter())
            .filter_map(|item| match item {
                ChainItem::Block(block) => Some(block),
                ChainItem::Empty { .. } => None,
            })
    }

    /// The neighbouring block slot in the same row, for moving a block.
    pub fn neighbour(&self, slot: usize, delta: isize) -> Option<usize> {
        for section in &self.sections {
            let slots: Vec<usize> = section
                .items
                .iter()
                .filter_map(|item| match item {
                    ChainItem::Block(block) => Some(block.slot),
                    ChainItem::Empty { .. } => None,
                })
                .collect();
            if let Some(index) = slots.iter().position(|s| *s == slot) {
                let next = index.checked_add_signed(delta)?;
                return slots.get(next).copied();
            }
        }
        None
    }
}

fn spec_kind(spec: Option<&ParamSpec>, value: &Value) -> ParamKind {
    let is_bool = spec.is_some_and(|s| s.is_bool) || matches!(value, Value::Bool(_));
    if is_bool {
        return ParamKind::Bool;
    }
    let is_int = matches!(value, Value::Int(_) | Value::UInt(_))
        || spec.and_then(|s| s.value_type) == Some(0);
    if is_int {
        return ParamKind::Int {
            min: spec
                .and_then(|s| s.min)
                .map(|v| v.round() as i64)
                .unwrap_or(0),
            max: spec
                .and_then(|s| s.max)
                .map(|v| v.round() as i64)
                .unwrap_or(127),
        };
    }
    ParamKind::Float {
        min: spec.and_then(|s| s.min).unwrap_or(-1.0) as f32,
        max: spec.and_then(|s| s.max).unwrap_or(1.0) as f32,
    }
}

fn spec_value(spec: Option<&ParamSpec>, value: &Value) -> ParamValue {
    match spec_kind(spec, value) {
        ParamKind::Bool => ParamValue::Bool(value.as_bool().unwrap_or(false)),
        ParamKind::Int { .. } => ParamValue::Int(value.as_i64().unwrap_or(0)),
        ParamKind::Float { .. } => ParamValue::Float(value.as_f64().unwrap_or(0.0) as f32),
    }
}

fn spec_labels(spec: Option<&ParamSpec>, kind: ParamKind) -> Option<Vec<String>> {
    let control = spec
        .and_then(|s| s.display_type.as_deref())
        .and_then(controls::control_spec);
    match kind {
        ParamKind::Bool => {
            let labels = control
                .and_then(|c| c.labels.as_ref())
                .filter(|labels| labels.len() == 2);
            Some(
                labels
                    .cloned()
                    .unwrap_or_else(|| vec!["Off".into(), "On".into()]),
            )
        }
        ParamKind::Int { min, max } => {
            let control = control?;
            let is_discrete = spec.is_some_and(|s| s.value_type == Some(0)) || control.is_discrete;
            let labels = control.labels.as_ref()?;
            (is_discrete && max >= min && labels.len() as i64 == max - min + 1)
                .then(|| labels.clone())
        }
        ParamKind::Float { .. } => None,
    }
}

fn podgo_io_params(editor: &PresetEditor, io: Io) -> Vec<ParamView> {
    let Ok(values) = editor.io_values(io) else {
        return Vec::new();
    };
    PresetEditor::io_param_meta(io)
        .into_iter()
        .enumerate()
        .filter_map(|(index, (_, name, spec))| {
            let value = values.get(index)?;
            let kind = spec_kind(Some(&spec), value);
            Some(ParamView {
                index,
                model_slot: 0,
                name: name.to_string(),
                value: spec_value(Some(&spec), value),
                kind,
                labels: spec_labels(Some(&spec), kind),
            })
        })
        .collect()
}

fn podgo_block(slot: usize, wire: i64, block: &crate::l6helix::Block) -> BlockView {
    let info = catalog::catalog().by_wire(block.model_id);
    let (model_name, category, category_key) = match info {
        Some(info) => (
            info.display_name
                .clone()
                .unwrap_or_else(|| info.name.clone()),
            catalog::display_category(&info.name)
                .unwrap_or("Other")
                .to_string(),
            info.category.clone().unwrap_or_else(|| "Other".into()),
        ),
        None => (
            format!("Model {}", block.model_id),
            "Other".to_string(),
            "Other".to_string(),
        ),
    };
    let params = block
        .params
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let pname = info
                .and_then(|info| info.param_order.as_ref())
                .and_then(|order| order.get(index))
                .cloned()
                .unwrap_or_else(|| format!("Param {}", index + 1));
            let spec = info.and_then(|info| info.params.get(&pname));
            let kind = spec_kind(spec, value);
            ParamView {
                index,
                model_slot: 0,
                name: pname,
                value: spec_value(spec, value),
                kind,
                labels: spec_labels(spec, kind),
            }
        })
        .collect();
    BlockView {
        slot,
        wire,
        model_id: block.model_id,
        model_name,
        category,
        category_key,
        enabled: block.enabled,
        params,
        paired: None,
    }
}

/// Project a POD Go preset plus its in-memory editor into the shared view.
pub fn podgo_view(preset: &Preset, editor: &PresetEditor) -> PresetView {
    let mut items = Vec::with_capacity(preset.chain.len());
    for (slot, block) in preset.chain.iter().enumerate() {
        match block {
            None => items.push(ChainItem::Empty { slot }),
            Some(block) => {
                let wire = editor.block_index(slot).unwrap_or(-1);
                items.push(ChainItem::Block(podgo_block(slot, wire, block)));
            }
        }
    }
    PresetView {
        family: Family::PodGo,
        product: preset.product.clone(),
        firmware: preset.firmware.clone(),
        tempo: preset.tempo.map(|t| t as f32),
        current_snapshot: preset.current_snapshot,
        snapshots: preset
            .snapshots
            .iter()
            .map(|s| SnapshotView {
                name: s.name.clone(),
                valid: s.valid,
                tempo: Some(s.tempo as f32),
            })
            .collect(),
        sections: vec![ChainSection {
            path: 0,
            branch: None,
            label: "Signal chain".into(),
            items,
        }],
        input_params: podgo_io_params(editor, Io::Input),
        output_params: podgo_io_params(editor, Io::Output),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn param_value_conversion_roundtrips() {
        for value in [Value::F32(0.25), Value::Int(-2), Value::Bool(true)] {
            let view = ParamValue::from_value(&value);
            assert_eq!(view.to_value(), value);
        }
    }
}
