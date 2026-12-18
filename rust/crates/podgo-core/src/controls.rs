//! Control metadata from the official POD Go Edit resources (`controls.json`).
//!
//! Mirrors the Python reference's `catalog.control_spec`: resolves aliases
//! and exposes discrete value labels (`format` only when it is a string
//! array). Non-string formats are range descriptors, not value labels.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

const CONTROLS_JSON: &str = include_str!("../data/controls.json");

#[derive(Debug, Clone, Default, Deserialize)]
struct RawControl {
    #[serde(rename = "isDiscrete", default)]
    is_discrete: bool,
    #[serde(default)]
    format: Option<serde_json::Value>,
    #[serde(default)]
    alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControlSpec {
    pub is_discrete: bool,
    pub labels: Option<Vec<String>>,
}

static CONTROLS: LazyLock<BTreeMap<String, ControlSpec>> = LazyLock::new(load);

fn resolve<'a>(raw: &'a BTreeMap<String, RawControl>, start: &str) -> Option<&'a RawControl> {
    let mut key = start;
    let mut seen = BTreeSet::new();
    loop {
        let entry = raw.get(key)?;
        match entry.alias.as_deref() {
            Some(alias) if !seen.contains(alias) => {
                seen.insert(alias);
                key = alias;
            }
            _ => return Some(entry),
        }
    }
}

fn labels_from(format: Option<&serde_json::Value>) -> Option<Vec<String>> {
    let values = format?.as_array()?;
    let labels: Option<Vec<String>> = values
        .iter()
        .map(|value| value.as_str().map(str::to_string))
        .collect();
    labels.filter(|labels| !labels.is_empty())
}

fn load() -> BTreeMap<String, ControlSpec> {
    let raw: BTreeMap<String, RawControl> =
        serde_json::from_str(CONTROLS_JSON).expect("embedded controls.json is valid");
    let mut out = BTreeMap::new();
    for key in raw.keys() {
        if let Some(entry) = resolve(&raw, key) {
            out.insert(
                key.clone(),
                ControlSpec {
                    is_discrete: entry.is_discrete,
                    labels: labels_from(entry.format.as_ref()),
                },
            );
        }
    }
    out
}

pub fn control_spec(display_type: &str) -> Option<&'static ControlSpec> {
    CONTROLS.get(display_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_string_labels_and_aliases() {
        let off_on = control_spec("off_on").expect("off_on");
        assert!(off_on.is_discrete);
        assert_eq!(
            off_on.labels.as_deref(),
            Some(&["Off".to_string(), "On".to_string()][..])
        );

        let cab = control_spec("cabMICir").expect("cabMICir");
        assert_eq!(cab.labels.as_ref().map(Vec::len), Some(12));

        let direct = control_spec("eq_high_cut").expect("eq_high_cut");
        let alias = control_spec("cab_high_cut").expect("cab_high_cut alias");
        assert_eq!(alias, direct);
        // `format` there is a list of range objects, not value labels.
        assert!(direct.labels.is_none());
    }

    #[test]
    fn unknown_display_type_is_none() {
        assert!(control_spec("does_not_exist").is_none());
    }
}
