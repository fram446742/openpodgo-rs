//! HX / Helix family driver.
//!
//! The wire codec and session live in the vendored `hx-proto` / `hx-usb`
//! crates (MIT, from TonePush). This module adds the POD Go-style high-level
//! API used by the CLI and the GUI, and projects `hx_proto::Preset` into the
//! shared [`PresetView`].

use crate::error::{Error, Result};
use crate::hx_catalog::{self, HxCatalog, HxModel};
use crate::preset::{ActiveState, PresetEntry};
use crate::view::{
    BlockView, ChainItem, ChainSection, Family, PairedModelView, ParamKind, ParamValue, ParamView,
    PresetView, SnapshotView,
};
use hx_proto::msgpack::Value as HxValue;
use hx_proto::rpc;
use hx_proto::{ChannelId, Preset};

fn hx_err(error: hx_usb::Error) -> Error {
    Error::Hx(error.to_string())
}

pub struct HxDevice {
    session: hx_usb::Session,
    name: String,
    product_id: u16,
    current_snapshot: usize,
}

impl HxDevice {
    /// Open the first supported HX-family device.
    pub fn open_first() -> Result<Self> {
        let found = hx_usb::list().map_err(hx_err)?;
        let found = found
            .into_iter()
            .next()
            .ok_or_else(|| Error::Hx("no supported HX device found".into()))?;
        Self::from_found(found)
    }

    /// Open a supported HX device by USB product id.
    pub fn open_pid(pid: u16) -> Result<Self> {
        let found = hx_usb::list()
            .map_err(hx_err)?
            .into_iter()
            .find(|found| found.profile.product_id == pid)
            .ok_or_else(|| Error::Hx(format!("no HX device with product id {pid:#06x}")))?;
        Self::from_found(found)
    }

    fn from_found(found: hx_usb::Found) -> Result<Self> {
        let name = found.profile.name.to_string();
        let product_id = found.profile.product_id;
        let session = found.open().map_err(hx_err)?;
        Ok(Self {
            session,
            name,
            product_id,
            current_snapshot: 0,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn product_id(&self) -> u16 {
        self.product_id
    }

    pub fn profile(&self) -> &hx_proto::DeviceProfile {
        &self.session.profile
    }

    pub fn list_setlists(&mut self) -> Result<Vec<String>> {
        self.session.setlists().map_err(hx_err)
    }

    pub fn list_presets(&mut self, setlist: usize) -> Result<Vec<PresetEntry>> {
        let names = self.session.presets(setlist as i64).map_err(hx_err)?;
        Ok(names
            .into_iter()
            .enumerate()
            .map(|(slot, name)| PresetEntry {
                index: slot as u16,
                slot,
                name,
            })
            .collect())
    }

    pub fn active_state(&mut self) -> Result<ActiveState> {
        let (setlist, slot, name) = self.session.preset_info().map_err(hx_err)?;
        Ok(ActiveState {
            setlist,
            slot,
            name,
        })
    }

    pub fn active_preset(&mut self) -> Result<Preset> {
        self.session.read_preset().map_err(hx_err)
    }

    pub fn view(&mut self) -> Result<PresetView> {
        let preset = self.active_preset()?;
        Ok(hx_view(&preset, &self.name, self.current_snapshot))
    }

    pub fn change_preset(&mut self, setlist: i64, slot: i64) -> Result<bool> {
        self.session.select_preset(setlist, slot).map_err(hx_err)?;
        Ok(true)
    }

    pub fn set_snapshot(&mut self, index: i64) -> Result<bool> {
        self.session.select_snapshot(index).map_err(hx_err)?;
        self.current_snapshot = index.max(0) as usize;
        Ok(true)
    }

    pub fn save_preset(&mut self, setlist: i64, slot: i64, name: &str) -> Result<bool> {
        self.session
            .save_preset(setlist, slot, name)
            .map_err(hx_err)?;
        Ok(true)
    }

    /// Send one parameter. `model_slot` selects the primary model (0) or the
    /// paired cab (1) of an Amp+Cab block.
    pub fn set_param(
        &mut self,
        block: i64,
        model_slot: i64,
        index: i64,
        value: ParamValue,
    ) -> Result<bool> {
        let wire = match value {
            ParamValue::Float(x) => HxValue::F32(x),
            ParamValue::Int(n) => HxValue::Int(n),
            ParamValue::Bool(b) => HxValue::Bool(b),
        };
        let args = hx_proto::msgmap! {
            rpc::key::BLOCK => HxValue::Int(block),
            rpc::key::COMMIT => HxValue::Bool(true),
            rpc::key::PATH => HxValue::Int(model_slot),
            rpc::key::PARAM_INDEX => HxValue::Int(index),
            rpc::key::VALUE => wire,
        };
        self.session
            .request(ChannelId::DATA, rpc::op::SET_PARAM, args)
            .map_err(hx_err)?;
        Ok(true)
    }

    pub fn set_enabled(&mut self, block: i64, enabled: bool) -> Result<bool> {
        self.session.set_enabled(block, enabled).map_err(hx_err)?;
        Ok(true)
    }

    pub fn set_model(&mut self, block: i64, model: u32) -> Result<bool> {
        self.session.set_model(block, model).map_err(hx_err)?;
        Ok(true)
    }

    pub fn set_model_pair(&mut self, block: i64, amp: u32, cab: u32) -> Result<bool> {
        self.session
            .set_model_pair(block, amp, cab)
            .map_err(hx_err)?;
        Ok(true)
    }

    pub fn clear_block(&mut self, block: i64) -> Result<bool> {
        self.session.clear_block(block).map_err(hx_err)?;
        Ok(true)
    }

    /// Reorder a block inside its lane, then commit the document.
    pub fn move_block(&mut self, from: usize, to: usize) -> Result<bool> {
        if from == to {
            return Ok(true);
        }
        let mut preset = self.active_preset()?;
        if !preset.move_slot(from, to) {
            return Err(Error::Invalid(format!(
                "cannot move slot {from} to {to} in this HX preset"
            )));
        }
        self.session.write_preset(&preset).map_err(hx_err)?;
        Ok(true)
    }

    /// Write the current edit buffer to a preset slot (not the active slot).
    pub fn save_to(&mut self, setlist: i64, slot: i64, name: &str) -> Result<bool> {
        self.session
            .save_preset(setlist, slot, name)
            .map_err(hx_err)?;
        Ok(true)
    }

    pub fn rename_preset(&mut self, setlist: i64, index: i64, name: &str) -> Result<()> {
        self.session
            .rename_preset(setlist, index, name)
            .map_err(hx_err)
    }

    pub fn rename_snapshot(&mut self, index: usize, name: &str) -> Result<()> {
        self.session.rename_snapshot(index, name).map_err(hx_err)
    }

    pub fn set_tempo(&mut self, bpm: f32) -> Result<()> {
        self.session.set_tempo(bpm).map_err(hx_err)
    }

    pub fn switches(&mut self) -> Result<Vec<hx_usb::Switch>> {
        self.session.switches().map_err(hx_err)
    }

    pub fn set_switch_label(&mut self, switch: u8, label: Option<&str>) -> Result<()> {
        self.session.set_switch_label(switch, label).map_err(hx_err)
    }

    pub fn set_switch_colour(&mut self, switch: u8, colour: Option<i64>) -> Result<()> {
        self.session
            .set_switch_colour(switch, colour)
            .map_err(hx_err)
    }

    pub fn set_switch_momentary(&mut self, switch: u8, momentary: bool) -> Result<()> {
        self.session
            .set_switch_momentary(switch, momentary)
            .map_err(hx_err)
    }

    pub fn irs(&mut self) -> Result<Vec<(i64, String)>> {
        self.session.irs().map_err(hx_err)
    }

    pub fn read_ir(&mut self, slot: i64) -> Result<Option<(String, Vec<f32>)>> {
        self.session.read_ir(slot).map_err(hx_err)
    }

    pub fn upload_ir(&mut self, slot: i64, name: &str, samples: &[f32]) -> Result<()> {
        self.session.upload_ir(slot, name, samples).map_err(hx_err)
    }

    pub fn clear_ir(&mut self, slot: i64) -> Result<()> {
        self.session.clear_ir(slot).map_err(hx_err)
    }

    pub fn rename_ir(&mut self, slot: i64, name: &str) -> Result<()> {
        self.session.rename_ir(slot, name).map_err(hx_err)
    }

    /// Resample and truncate IR samples to the device's 48 kHz mono store.
    pub fn prepare_ir(samples: &[f32], sample_rate: u32) -> Result<Vec<f32>> {
        hx_usb::ir::prepare(samples, sample_rate).map_err(hx_err)
    }

    pub fn backup_capture(&mut self, dir: &std::path::Path) -> Result<hx_usb::backup::Manifest> {
        let captured = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        hx_usb::backup::capture(&mut self.session, dir, captured, |_| {}).map_err(hx_err)
    }

    pub fn backup_open(dir: &std::path::Path) -> Result<hx_usb::backup::Manifest> {
        hx_usb::backup::open(dir).map_err(hx_err)
    }

    pub fn backup_restore(&mut self, dir: &std::path::Path) -> Result<()> {
        hx_usb::backup::restore(
            dir,
            &mut self.session,
            hx_usb::backup::Parts::default(),
            |_| {},
        )
        .map_err(hx_err)
    }
}

fn hx_param_kind(param: &hx_catalog::HxParam) -> ParamKind {
    match param.kind.as_str() {
        "bool" => ParamKind::Bool,
        "int" => ParamKind::Int {
            min: param.min.map(|v| v.round() as i64).unwrap_or(0),
            max: param.max.map(|v| v.round() as i64).unwrap_or(0),
        },
        _ => ParamKind::Float {
            min: param.min.unwrap_or(0.0) as f32,
            max: param.max.unwrap_or(1.0) as f32,
        },
    }
}

fn hx_param_value(kind: ParamKind, raw: f32) -> ParamValue {
    match kind {
        ParamKind::Bool => ParamValue::Bool(raw != 0.0),
        ParamKind::Int { .. } => ParamValue::Int(raw.round() as i64),
        ParamKind::Float { .. } => ParamValue::Float(raw),
    }
}

fn hx_params(model: Option<&HxModel>, values: &[f32], model_slot: i64) -> Vec<ParamView> {
    values
        .iter()
        .enumerate()
        .map(|(index, raw)| {
            if let Some(param) = model.and_then(|m| m.params.get(index)) {
                let kind = hx_param_kind(param);
                ParamView {
                    index,
                    model_slot,
                    name: param.name.clone(),
                    value: hx_param_value(kind, *raw),
                    kind,
                    labels: None,
                }
            } else {
                ParamView {
                    index,
                    model_slot,
                    name: format!("Param {}", index + 1),
                    value: ParamValue::Float(*raw),
                    kind: ParamKind::Float {
                        min: -1.0,
                        max: 1.0,
                    },
                    labels: None,
                }
            }
        })
        .collect()
}

fn hx_block(pos: usize, slot: &hx_proto::preset::Slot) -> Option<BlockView> {
    let model_id = slot.model?;
    let info = hx_catalog::catalog().model(model_id);
    let model_name = info
        .map(|m| m.name.clone())
        .unwrap_or_else(|| format!("Model {model_id}"));
    let (category, category_key) = info
        .map(|m| {
            (
                hx_catalog::category_label(&m.category).to_string(),
                m.category.clone(),
            )
        })
        .unwrap_or_else(|| ("Other".into(), "Other".into()));
    let paired = slot.paired.map(|cab_id| {
        let cab = hx_catalog::catalog().model(cab_id);
        PairedModelView {
            model_id: i64::from(cab_id),
            name: cab
                .map(|m| m.name.clone())
                .unwrap_or_else(|| format!("Model {cab_id}")),
            params: hx_params(cab, &slot.paired_values, 1),
        }
    });
    Some(BlockView {
        slot: pos,
        wire: pos as i64,
        model_id: i64::from(model_id),
        model_name,
        category,
        category_key,
        enabled: slot.enabled,
        params: hx_params(info, &slot.values, 0),
        paired,
    })
}

fn items_for(preset: &Preset, positions: &[usize]) -> Vec<ChainItem> {
    positions
        .iter()
        .filter_map(|position| {
            let slot = preset.slots.get(*position)?;
            if matches!(
                slot.kind,
                hx_proto::preset::Kind::Block | hx_proto::preset::Kind::Looper
            ) {
                hx_block(*position, slot).map(ChainItem::Block)
            } else {
                None
            }
        })
        .collect()
}

fn push_section(
    sections: &mut Vec<ChainSection>,
    path: usize,
    branch: Option<usize>,
    label: String,
    items: Vec<ChainItem>,
) {
    if !items.is_empty() {
        sections.push(ChainSection {
            path,
            branch,
            label,
            items,
        });
    }
}

/// Project an HX preset document into the shared view.
pub fn hx_view(preset: &Preset, device_name: &str, current_snapshot: usize) -> PresetView {
    let layout = preset.layout();
    let mut sections = Vec::new();
    for (path_index, path) in layout.paths.iter().enumerate() {
        let path_no = path_index + 1;
        if path.lanes.is_empty() {
            push_section(
                &mut sections,
                path_index,
                None,
                format!("Path {path_no}"),
                items_for(preset, &path.head),
            );
        } else {
            push_section(
                &mut sections,
                path_index,
                None,
                format!("Path {path_no} · before split"),
                items_for(preset, &path.head),
            );
            for lane in &path.lanes {
                let branch = match lane.branch {
                    0 => "upper branch",
                    1 => "lower branch",
                    _ => "branch",
                };
                push_section(
                    &mut sections,
                    path_index,
                    Some(lane.branch),
                    format!("Path {path_no} · {branch}"),
                    items_for(preset, &lane.blocks),
                );
            }
            push_section(
                &mut sections,
                path_index,
                None,
                format!("Path {path_no} · after merge"),
                items_for(preset, &path.tail),
            );
        }
    }
    if sections.is_empty() {
        let items: Vec<ChainItem> = preset
            .blocks()
            .filter_map(|(pos, slot)| hx_block(pos, slot).map(ChainItem::Block))
            .collect();
        push_section(&mut sections, 0, None, "Signal chain".into(), items);
    }
    PresetView {
        family: Family::Hx,
        product: device_name.to_string(),
        firmware: preset.firmware().unwrap_or_default(),
        tempo: preset.tempo(),
        current_snapshot,
        snapshots: preset
            .snapshot_details()
            .into_iter()
            .map(|s| SnapshotView {
                name: s.name,
                valid: s.valid,
                tempo: s.tempo,
            })
            .collect(),
        sections,
        input_params: Vec::new(),
        output_params: Vec::new(),
    }
}

/// Model picker entries for a block category.
pub fn models_in_category(category: &str) -> Vec<&'static HxModel> {
    let catalog: &'static HxCatalog = hx_catalog::catalog();
    catalog.models_in(category)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/tonepush/crates/hx-proto/tests/preset.bin"
    ));

    #[test]
    fn fixture_projects_into_view() {
        let preset = Preset::parse(FIXTURE).expect("HX fixture parses");
        let view = hx_view(&preset, "HX Stomp", 0);
        assert_eq!(view.family, Family::Hx);
        let blocks: Vec<_> = view.blocks().collect();
        assert!(!blocks.is_empty(), "fixture has at least one block");
        assert!(
            blocks
                .iter()
                .any(|b| !b.params.is_empty() || b.paired.is_some())
        );
        assert!(!view.snapshots.is_empty());
    }

    #[test]
    fn catalog_model_params_match_hx_kinds() {
        let model = hx_catalog::catalog().model(0).unwrap();
        let values = vec![0.5f32; model.params.len()];
        let params = hx_params(Some(model), &values, 0);
        assert_eq!(params.len(), model.params.len());
        assert!(
            params
                .iter()
                .any(|p| matches!(p.kind, ParamKind::Float { .. }))
        );
    }
}
