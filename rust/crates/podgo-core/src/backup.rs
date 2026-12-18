//! Preset-only backup capture for POD Go.
//!
//! Reads every stored preset by recalling each slot, reading object 22 and
//! exporting a POD Go Edit `.pgp`. Nothing is saved to flash; the initial
//! active slot is recalled again at the end. Flash writes require separate
//! explicit permission and are not part of this module.

use crate::device::PodGo;
use crate::editor::PresetEditor;
use crate::error::{Error, Result};
use crate::l6helix;
use crate::midi::MidiOut;
use crate::preset::ActiveState;
use serde_json::{Value as Json, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct CaptureReport {
    pub directory: PathBuf,
    pub captured: usize,
    pub skipped: usize,
    pub failed: Vec<String>,
    pub initial: ActiveState,
    pub initial_restored: bool,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn safe_file_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    out = out.trim().trim_matches('.').to_string();
    if out.is_empty() {
        out = "preset".into();
    }
    out.chars().take(48).collect()
}

fn recall(midi: &mut MidiOut, setlist: usize, slot: usize) -> Result<()> {
    let setlist = u8::try_from(setlist)
        .map_err(|_| Error::Invalid(format!("setlist {setlist} cannot go over MIDI")))?;
    let slot = u8::try_from(slot)
        .map_err(|_| Error::Invalid(format!("slot {slot} cannot go over MIDI")))?;
    midi.recall(setlist, slot)?;
    std::thread::sleep(Duration::from_millis(250));
    Ok(())
}

fn wait_active(dev: &mut PodGo, setlist: i64, slot: i64) -> bool {
    for attempt in 0..5 {
        if let Ok(state) = dev.active_state() {
            if state.setlist == setlist && state.slot == slot {
                return true;
            }
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(120));
        }
    }
    false
}

/// Capture every stored preset of every setlist into `dir`.
///
/// This changes the active preset while walking slots (recall only, no
/// flash writes) and recalls the original active slot at the end. The active
/// edit buffer is exported first as `active-before.pgp` so unsaved edits are
/// not lost if the caller must re-import them.
pub fn capture_podgo_presets(
    dev: &mut PodGo,
    dir: &Path,
    mut progress: impl FnMut(usize, usize, &str),
) -> Result<CaptureReport> {
    if dir.join("manifest.json").exists() {
        return Err(Error::Invalid(format!(
            "{} already contains manifest.json",
            dir.display()
        )));
    }
    std::fs::create_dir_all(dir).map_err(Error::Io)?;
    let mut midi = MidiOut::new(None)?;

    let setlists = dev.list_setlists()?;
    let initial = dev.active_state()?;
    let active = dev.active_preset()?;
    let firmware = active.firmware.clone();
    let active_editor = PresetEditor::new(active);
    let active_blob = active_editor.to_blob()?;
    let active_pgp = active_editor.to_pgp(&initial.name)?;
    std::fs::write(
        dir.join("active-before.pgp"),
        serde_json::to_string_pretty(&active_pgp).map_err(|e| Error::Invalid(e.to_string()))?,
    )
    .map_err(Error::Io)?;
    std::fs::write(dir.join("active-before.blob"), active_blob).map_err(Error::Io)?;

    let mut per_setlist: Vec<Vec<String>> = Vec::new();
    let mut total = 0usize;
    for (index, _) in setlists.iter().enumerate() {
        let entries = dev.list_presets(index as u8)?;
        let mut names = vec![String::new(); 128];
        for entry in entries {
            if entry.slot < names.len() {
                names[entry.slot] = entry.name;
            }
        }
        total += names.iter().filter(|name| !name.is_empty()).count();
        per_setlist.push(names);
    }

    let mut captured = 0usize;
    let mut skipped = 0usize;
    let mut failed = Vec::new();
    for (setlist_index, names) in per_setlist.iter().enumerate() {
        let folder = if setlist_index == 0 {
            dir.join("presets")
        } else {
            dir.join(format!("presets-{setlist_index}"))
        };
        std::fs::create_dir_all(&folder).map_err(Error::Io)?;
        for (slot, name) in names.iter().enumerate() {
            if name.is_empty() {
                skipped += 1;
                continue;
            }
            let label = format!("setlist {setlist_index} slot {slot} {name:?}");
            if let Err(error) = recall(&mut midi, setlist_index, slot) {
                failed.push(format!("{label}: recall failed: {error}"));
                continue;
            }
            if !wait_active(dev, setlist_index as i64, slot as i64) {
                failed.push(format!("{label}: recall not confirmed"));
                continue;
            }
            let preset = match dev.active_preset() {
                Ok(preset) => preset,
                Err(error) => {
                    failed.push(format!("{label}: read failed: {error}"));
                    continue;
                }
            };
            let editor = PresetEditor::new(preset);
            let blob = match editor.to_blob() {
                Ok(blob) => blob,
                Err(error) => {
                    failed.push(format!("{label}: blob failed: {error}"));
                    continue;
                }
            };
            let pgp = match editor.to_pgp(name) {
                Ok(pgp) => pgp,
                Err(error) => {
                    failed.push(format!("{label}: export failed: {error}"));
                    continue;
                }
            };
            let base = format!("{slot:03}-{}", safe_file_name(name));
            if let Err(error) = std::fs::write(folder.join(format!("{base}.blob")), blob) {
                failed.push(format!("{label}: blob write failed: {error}"));
                continue;
            }
            let path = folder.join(format!("{base}.pgp"));
            let text = match serde_json::to_string_pretty(&pgp) {
                Ok(text) => text,
                Err(error) => {
                    failed.push(format!("{label}: JSON failed: {error}"));
                    continue;
                }
            };
            if let Err(error) = std::fs::write(&path, text) {
                failed.push(format!("{label}: write failed: {error}"));
                continue;
            }
            captured += 1;
            progress(captured, total, name);
        }
    }

    let mut initial_restored = false;
    if initial.setlist >= 0
        && initial.slot >= 0
        && recall(&mut midi, initial.setlist as usize, initial.slot as usize).is_ok()
        && wait_active(dev, initial.setlist, initial.slot)
    {
        initial_restored = true;
    } else {
        failed.push(format!(
            "could not restore initial preset {} (setlist {} slot {})",
            initial.name, initial.setlist, initial.slot
        ));
    }

    let first = per_setlist.first().cloned().unwrap_or_default();
    let more: Vec<Vec<String>> = per_setlist.iter().skip(1).cloned().collect();
    let manifest = json!({
        "version": 1,
        "kind": "podgo-pgp",
        "device": dev.info().product_name,
        "firmware": firmware,
        "captured": unix_now(),
        "setlists": setlists,
        "presets": first,
        "more_setlists": more,
        "irs": {},
        "globals": 0,
    });
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).map_err(|e| Error::Invalid(e.to_string()))?,
    )
    .map_err(Error::Io)?;

    Ok(CaptureReport {
        directory: dir.to_path_buf(),
        captured,
        skipped,
        failed,
        initial,
        initial_restored,
    })
}

/// Restore captured POD Go presets from a `kind = podgo-pgp` bundle.
///
/// `selection` is `Some((setlist, slot))` for one preset or `None` for every
/// preset in the manifest. Every slot is recalled over MIDI first, its chain
/// is written with op 21 and then saved to flash with op 71; this is a flash
/// write and must only be run after explicit user approval.
pub fn restore_podgo_presets(
    dev: &mut PodGo,
    dir: &Path,
    selection: Option<(usize, usize)>,
    mut progress: impl FnMut(usize, usize, &str),
) -> Result<RestoreReport> {
    let manifest_text = std::fs::read_to_string(dir.join("manifest.json")).map_err(Error::Io)?;
    let manifest: Json = serde_json::from_str(&manifest_text)
        .map_err(|e| Error::Invalid(format!("manifest.json: {e}")))?;
    if manifest.get("kind").and_then(Json::as_str) != Some("podgo-pgp") {
        return Err(Error::Invalid("not a POD Go .pgp backup bundle".into()));
    }
    let setlist_names: Vec<String> = manifest
        .get("setlists")
        .and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Json::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut lists: Vec<Vec<String>> = Vec::new();
    let mut first = manifest
        .get("presets")
        .and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().unwrap_or_default().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    lists.push(std::mem::take(&mut first));
    if let Some(more) = manifest.get("more_setlists").and_then(Json::as_array) {
        for list in more {
            let names = list
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .map(|item| item.as_str().unwrap_or_default().to_string())
                        .collect()
                })
                .unwrap_or_default();
            lists.push(names);
        }
    }

    let initial = dev.active_state()?;
    let mut midi = MidiOut::new(None)?;
    let mut jobs: Vec<(usize, usize, String, PathBuf, Option<PathBuf>)> = Vec::new();
    for (setlist, names) in lists.iter().enumerate() {
        if let Some((wanted_setlist, _)) = selection {
            if wanted_setlist != setlist {
                continue;
            }
        }
        let folder = if setlist == 0 {
            dir.join("presets")
        } else {
            dir.join(format!("presets-{setlist}"))
        };
        for (slot, name) in names.iter().enumerate() {
            if let Some((_, wanted_slot)) = selection {
                if wanted_slot != slot {
                    continue;
                }
            }
            if name.is_empty() {
                continue;
            }
            let prefix = format!("{slot:03}-");
            let entries: Vec<PathBuf> = std::fs::read_dir(&folder)
                .map_err(Error::Io)?
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .collect();
            let pgp_path = entries
                .iter()
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".pgp"))
                })
                .cloned()
                .ok_or_else(|| {
                    Error::Invalid(format!(
                        "missing backup preset for setlist {setlist} slot {slot}: {folder:?}"
                    ))
                })?;
            let blob_path = entries
                .iter()
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".blob"))
                })
                .cloned();
            jobs.push((setlist, slot, name.clone(), pgp_path, blob_path));
        }
    }
    if jobs.is_empty() {
        return Err(Error::Invalid(format!(
            "no matching presets in {} (setlists: {:?})",
            dir.display(),
            setlist_names
        )));
    }

    let template_body = if jobs.iter().any(|job| job.4.is_none()) {
        let raw = dev.active_blob()?;
        Some(l6helix::parse_blob(&raw)?.body)
    } else {
        None
    };
    let total = jobs.len();
    let mut restored = 0usize;
    let mut failed = Vec::new();
    for (done, (setlist, slot, name, path, blob_path)) in jobs.into_iter().enumerate() {
        let label = format!("setlist {setlist} slot {slot} {name:?}");
        let result = (|| -> Result<()> {
            let blob = if let Some(blob_path) = &blob_path {
                let bytes = std::fs::read(blob_path).map_err(Error::Io)?;
                l6helix::parse_blob(&bytes)
                    .map_err(|error| Error::Invalid(format!("{}: {error}", blob_path.display())))?;
                bytes
            } else {
                let text = std::fs::read_to_string(&path).map_err(Error::Io)?;
                let pgp: Json = serde_json::from_str(&text)
                    .map_err(|e| Error::Invalid(format!("{}: {e}", path.display())))?;
                let template = template_body
                    .as_ref()
                    .ok_or_else(|| Error::Invalid("missing template body".into()))?;
                let (editor, warnings) = PresetEditor::from_pgp_with_template(&pgp, template)?;
                if !warnings.is_empty() {
                    return Err(Error::Invalid(format!(
                        "{}: unknown models: {}",
                        path.display(),
                        warnings.join(", ")
                    )));
                }
                editor.to_blob()?
            };
            recall(&mut midi, setlist, slot)?;
            if !wait_active(dev, setlist as i64, slot as i64) {
                return Err(Error::Invalid("recall not confirmed".into()));
            }
            if !dev.write_chain_blob(&blob, Some(0))? {
                return Err(Error::Invalid("chain write rejected".into()));
            }
            if !dev.save_preset(setlist as i64, slot as i64, &name)? {
                return Err(Error::Invalid("save rejected".into()));
            }
            std::thread::sleep(Duration::from_millis(250));
            Ok(())
        })();
        match result {
            Ok(()) => {
                restored += 1;
                progress(done + 1, total, &name);
            }
            Err(error) => failed.push(format!("{label}: {error}")),
        }
    }

    let mut initial_restored = false;
    if initial.setlist >= 0
        && initial.slot >= 0
        && recall(&mut midi, initial.setlist as usize, initial.slot as usize).is_ok()
        && wait_active(dev, initial.setlist, initial.slot)
    {
        initial_restored = true;
    }
    Ok(RestoreReport {
        restored,
        total,
        failed,
        initial,
        initial_restored,
    })
}

#[derive(Debug, Clone)]
pub struct RestoreReport {
    pub restored: usize,
    pub total: usize,
    pub failed: Vec<String>,
    pub initial: ActiveState,
    pub initial_restored: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_sanitized_and_bounded() {
        assert_eq!(safe_file_name("Def Lepp DRT WT"), "Def Lepp DRT WT");
        assert_eq!(safe_file_name("AC/DC: Live?"), "AC_DC_ Live_");
        assert_eq!(safe_file_name("   "), "preset");
        assert!(safe_file_name(&"x".repeat(100)).len() <= 48);
    }
}
