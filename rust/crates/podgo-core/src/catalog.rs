//! Model catalog: on-wire id -> name, parameter order, ranges and defaults.
//!
//! Embedded from the official POD Go Edit resources, the same JSON the
//! Python implementation ships, so a Rust-only install needs no external
//! files.

use crate::error::{Error, Result};
use crate::value::Value;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

const MODELS_JSON: &str = include_str!("../data/models.json");

/// Boolean parameters carry `min`/`max` as booleans in the vendor resource.
fn opt_f64<'de, D>(deserializer: D) -> std::result::Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.map(|v| {
        v.as_f64()
            .or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
            .unwrap_or(0.0)
    }))
}

#[derive(Debug, Clone, Deserialize)]
pub struct ParamSpec {
    #[serde(default, deserialize_with = "opt_f64")]
    pub min: Option<f64>,
    #[serde(default, deserialize_with = "opt_f64")]
    pub max: Option<f64>,
    #[serde(rename = "bool")]
    pub is_bool: bool,
    pub value_type: Option<i64>,
    pub display_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelInfo {
    pub name: String,
    #[serde(rename = "type")]
    pub model_type: Option<i64>,
    pub category: Option<String>,
    pub subcategory: Option<String>,
    pub display_name: Option<String>,
    pub wire_id: Option<i64>,
    pub wire_category: Option<i64>,
    pub param_order: Option<Vec<String>>,
    pub defaults: BTreeMap<String, serde_json::Value>,
    pub params: BTreeMap<String, ParamSpec>,
}

#[derive(Deserialize)]
struct Doc {
    models: BTreeMap<String, RawModel>,
}

#[derive(Deserialize)]
struct RawModel {
    #[serde(rename = "type")]
    model_type: Option<i64>,
    category: Option<String>,
    subcategory: Option<String>,
    display_name: Option<String>,
    wire_id: Option<i64>,
    wire_category: Option<i64>,
    param_order: Option<Vec<String>>,
    defaults: BTreeMap<String, serde_json::Value>,
    params: BTreeMap<String, ParamSpec>,
}

pub struct Catalog {
    by_name: BTreeMap<String, ModelInfo>,
    by_wire: BTreeMap<i64, String>,
}

static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| Catalog::load().expect("embedded models.json is valid"));

pub fn catalog() -> &'static Catalog {
    &CATALOG
}

impl Catalog {
    fn load() -> Result<Self> {
        let doc: Doc = serde_json::from_str(MODELS_JSON)
            .map_err(|e| Error::Invalid(format!("models.json: {e}")))?;
        let mut by_name = BTreeMap::new();
        let mut by_wire = BTreeMap::new();
        for (name, raw) in doc.models {
            let info = ModelInfo {
                name: name.clone(),
                model_type: raw.model_type,
                category: raw.category,
                subcategory: raw.subcategory,
                display_name: raw.display_name,
                wire_id: raw.wire_id,
                wire_category: raw.wire_category,
                param_order: raw.param_order,
                defaults: raw.defaults,
                params: raw.params,
            };
            if let (Some(wire), Some(order)) = (info.wire_id, &info.param_order) {
                if !order.is_empty() {
                    by_wire.entry(wire).or_insert(name.clone());
                }
            }
            by_name.insert(name, info);
        }
        Ok(Self { by_name, by_wire })
    }

    pub fn info(&self, name: &str) -> Option<&ModelInfo> {
        self.by_name.get(name)
    }

    pub fn by_wire(&self, wire_id: i64) -> Option<&ModelInfo> {
        self.by_wire
            .get(&wire_id)
            .and_then(|name| self.by_name.get(name))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.by_name.keys().map(String::as_str)
    }

    pub fn models(&self) -> impl Iterator<Item = &ModelInfo> {
        self.by_name.values()
    }
}

const NON_BLOCK_CATEGORIES: [&str; 4] = ["None", "Input", "Output", ""];

const PREFIX_CATEGORIES: &[(&str, &str)] = &[
    ("P34_", ""),
    ("HD2_Amp", "Amp"),
    ("HD2_Preamp", "Amp"),
    ("HD2_Cab", "Cab"),
    ("HD2_Dist", "Dist"),
    ("HD2_DM", "Dist"),
    ("HD2_Compressor", "Dyn"),
    ("HD2_EQ", "EQ"),
    ("HD2_Delay", "Delay"),
    ("HD2_DL", "Delay"),
    ("HD2_Reverb", "Reverb"),
    ("VIC_", "Reverb"),
    ("HD2_Chorus", "Mod"),
    ("HD2_Flanger", "Mod"),
    ("HD2_Phaser", "Mod"),
    ("HD2_Rotary", "Mod"),
    ("HD2_Tremolo", "Mod"),
    ("HD2_Ring", "Mod"),
    ("HD2_MM", "Mod"),
    ("HD2_Filter", "Filter"),
    ("HD2_FM", "Filter"),
    ("HD2_Pitch", "Pitch"),
    ("HD2_Synth", "Pitch"),
    ("HD2_Wah", "Wah"),
    ("HD2_Vol", "Vol"),
    ("HD2_FXLoop", "Send/Return"),
];

pub fn display_category(name: &str) -> Option<&'static str> {
    if let Some(cat) = catalog().info(name).and_then(|i| i.category.as_deref()) {
        if !NON_BLOCK_CATEGORIES.contains(&cat) {
            return Some(category_static(cat));
        }
    }
    for (prefix, cat) in PREFIX_CATEGORIES {
        if name.starts_with(prefix) {
            return if cat.is_empty() { None } else { Some(cat) };
        }
    }
    Some("Other")
}

fn category_static(cat: &str) -> &'static str {
    match cat {
        "Amp" => "Amp",
        "Cab" => "Cab",
        "Dist" => "Dist",
        "Dyn" => "Dyn",
        "EQ" => "EQ",
        "Mod" => "Mod",
        "Delay" => "Delay",
        "Reverb" => "Reverb",
        "Pitch" => "Pitch",
        "Filter" => "Filter",
        "Wah" => "Wah",
        "Vol" => "Vol",
        "Send/Return" => "Send/Return",
        "Looper" => "Looper",
        _ => "Other",
    }
}

pub fn eq_kind(model_name: &str) -> Option<&'static str> {
    if display_category(model_name) != Some("EQ") {
        return None;
    }
    Some(if model_name.contains("_STATIC_") {
        "preset"
    } else {
        "effects"
    })
}

const EFFECT_GROUP: [&str; 9] = [
    "Dist", "Dyn", "EQ", "Mod", "Delay", "Reverb", "Pitch", "Filter", "Looper",
];
const PRESET_EQ_GROUP: [&str; 1] = ["EQ"];
const LOCKED_CATEGORIES: [&str; 5] = ["Amp", "Cab", "Vol", "Wah", "Send/Return"];

/// Categories a block can be swapped to (POD Go Edit's block groups).
pub fn swap_group(category: Option<&str>, model_name: Option<&str>) -> Vec<&'static str> {
    let kind = model_name.and_then(eq_kind);
    if kind == Some("preset") {
        return PRESET_EQ_GROUP.to_vec();
    }
    if kind == Some("effects") {
        return EFFECT_GROUP.to_vec();
    }
    if let Some(cat) = category {
        if let Some(locked) = LOCKED_CATEGORIES.iter().find(|c| **c == cat) {
            return vec![*locked];
        }
    }
    EFFECT_GROUP.to_vec()
}

pub fn swap_allowed(
    category: Option<&str>,
    current_model: Option<&str>,
    target_model: &str,
) -> bool {
    let target = display_category(target_model).unwrap_or("Other");
    if !swap_group(category, current_model).contains(&target) {
        return false;
    }
    if target == "EQ" {
        let slot = if current_model.and_then(eq_kind) == Some("preset") {
            "preset"
        } else {
            "effects"
        };
        return eq_kind(target_model) == Some(slot);
    }
    true
}

/// Convert a catalog default (JSON number/bool) into its wire value.
pub fn default_value(info: &ModelInfo, name: &str) -> Value {
    let Some(v) = info.defaults.get(name) else {
        return Value::F32(0.0);
    };
    if let Some(b) = v.as_bool() {
        Value::Bool(b)
    } else if let Some(n) = v.as_i64() {
        Value::Int(n)
    } else if let Some(n) = v.as_f64() {
        Value::F32(n as f32)
    } else {
        Value::F32(0.0)
    }
}

pub fn named_params(model_id: i64, values: &[Value]) -> Option<Vec<(String, Value)>> {
    let info = catalog().by_wire(model_id)?;
    let order = info.param_order.as_ref()?;
    if order.len() != values.len() {
        return None;
    }
    Some(order.iter().cloned().zip(values.iter().cloned()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_models_and_wire_ids() {
        let c = catalog();
        assert!(c.names().count() > 500);
        let info = c.by_wire(3).expect("amp id 3");
        assert_eq!(info.name, "HD2_AmpGCougar800");
        assert_eq!(info.param_order.as_ref().unwrap()[0], "Drive");
    }

    #[test]
    fn display_categories_and_swap_groups() {
        assert_eq!(display_category("HD2_AmpGCougar800"), Some("Amp"));
        assert_eq!(display_category("HD2_Cab4x10Rhino"), Some("Cab"));
        assert_eq!(
            swap_group(Some("Amp"), Some("HD2_AmpGCougar800")),
            vec!["Amp"]
        );
        assert!(swap_allowed(
            Some("Amp"),
            Some("HD2_AmpGCougar800"),
            "HD2_AmpMandarin80"
        ));
        assert!(!swap_allowed(
            Some("Amp"),
            Some("HD2_AmpGCougar800"),
            "HD2_DistTriangleFuzzMono"
        ));
    }
}
