//! HX / Helix model catalog: model id -> name, category and parameters.
//!
//! The table is derived from `openhx` (MIT), which in turn took model ids and
//! names from `helix_usb` (MIT). It is embedded as JSON so an offline Linux
//! install needs no HX Edit resources.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

const MODELS_JSON: &str = include_str!("../data/hx_models.json");

#[derive(Debug, Clone, Deserialize)]
pub struct HxParam {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub display: String,
    /// `float`, `int` or `bool`.
    pub kind: String,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HxModel {
    pub id: u32,
    pub category: String,
    pub name: String,
    pub symbolic_id: String,
    pub params: Vec<HxParam>,
}

#[derive(Deserialize)]
struct Doc {
    models: Vec<HxModel>,
}

pub struct HxCatalog {
    by_id: BTreeMap<u32, HxModel>,
}

static CATALOG: LazyLock<HxCatalog> =
    LazyLock::new(|| HxCatalog::load().expect("embedded hx_models.json is valid"));

pub fn catalog() -> &'static HxCatalog {
    &CATALOG
}

impl HxCatalog {
    fn load() -> Result<Self, String> {
        let doc: Doc = serde_json::from_str(MODELS_JSON).map_err(|e| e.to_string())?;
        let by_id = doc.models.into_iter().map(|m| (m.id, m)).collect();
        Ok(Self { by_id })
    }

    pub fn model(&self, id: u32) -> Option<&HxModel> {
        self.by_id.get(&id)
    }

    pub fn models(&self) -> impl Iterator<Item = &HxModel> {
        self.by_id.values()
    }

    pub fn models_in(&self, category: &str) -> Vec<&HxModel> {
        let mut found: Vec<&HxModel> = self
            .by_id
            .values()
            .filter(|model| model.category == category)
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        found
    }

    pub fn display_name(&self, id: u32) -> String {
        self.model(id)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("Model {id}"))
    }
}

pub fn category_label(category: &str) -> &'static str {
    match category {
        "Amp" => "Amp",
        "AmpCab" => "Amp+Cab",
        "Cab" => "Cab",
        "Distortion" => "Distortion",
        "Dynamic" => "Dynamic",
        "Eq" => "EQ",
        "Filter" => "Filter",
        "ImpulseResponse" => "Impulse Response",
        "Modulation" => "Modulation",
        "Delay" => "Delay",
        "Reverb" => "Reverb",
        "PitchSynth" => "Pitch/Synth",
        "Preamp" => "Preamp",
        "SendReturn" => "Send/Return",
        "VolumePan" => "Volume/Pan",
        "Wah" => "Wah",
        _ => "Other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_all_models() {
        assert_eq!(catalog().models().count(), 555);
        let model = catalog().model(0).expect("model 0");
        assert!(model.name.contains("Cali 400"));
        assert_eq!(category_label(&model.category), "Amp");
    }

    #[test]
    fn categories_are_non_empty_and_sorted() {
        let amps = catalog().models_in("Amp");
        assert!(amps.len() > 50);
        assert!(amps.windows(2).all(|w| w[0].name <= w[1].name));
        assert_eq!(category_label("Eq"), "EQ");
    }
}
