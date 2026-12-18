//! Parity checks against the Python suite's fixtures.

use podgo_core::editor::PresetEditor;
use podgo_core::l6helix;

const OBJ22_KNOB: &[u8] = include_bytes!("../../../../tests/fixtures/spec02_knob.bin");
const OBJ22_PRESET2: &[u8] = include_bytes!("../../../../tests/fixtures/spec02_preset2.bin");
const OBJ22_BLOB: &[u8] = include_bytes!("../../../../tests/fixtures/spec02_obj22_blob.bin");
const PGP_A: &str = include_str!("../../../../tests/fixtures/spec02_a.pgp");
const PGP_PRESET2: &str = include_str!("../../../../tests/fixtures/spec02_preset2.pgp");

fn blob(message: &[u8]) -> Vec<u8> {
    l6helix::extract_blob(message).expect("object 22 response")
}

#[test]
fn decodes_both_real_active_presets() {
    for (message, expected_blocks) in [(OBJ22_KNOB, 1usize), (OBJ22_PRESET2, 1)] {
        let preset = l6helix::parse_blob(&blob(message)).expect("parses");
        let blocks = preset.chain.iter().flatten().count();
        assert!(blocks >= expected_blocks, "chain lost blocks");
        assert!(!preset.product.is_empty(), "product meta missing");
        assert!(
            preset.chain.iter().flatten().all(|b| b.model_id >= 0),
            "model ids must decode"
        );
    }
}

fn diff(a: &podgo_core::Value, b: &podgo_core::Value, path: &str) -> Option<String> {
    use podgo_core::Value;
    match (a, b) {
        (Value::Map(x), Value::Map(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: map len {} vs {}", x.len(), y.len()));
            }
            for ((ka, va), (kb, vb)) in x.iter().zip(y) {
                if ka != kb {
                    return Some(format!("{path}: key {ka:?} vs {kb:?}"));
                }
                if let Some(d) = diff(va, vb, &format!("{path}.{ka:?}")) {
                    return Some(d);
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: array len {} vs {}", x.len(), y.len()));
            }
            for (i, (va, vb)) in x.iter().zip(y).enumerate() {
                if let Some(d) = diff(va, vb, &format!("{path}[{i}]")) {
                    return Some(d);
                }
            }
            None
        }
        (Value::F32(x), Value::F32(y)) if x == y => None,
        (Value::F64(x), Value::F64(y)) if x == y => None,
        (Value::F64(x), Value::F32(y)) if *x as f32 == *y => None,
        (Value::F32(x), Value::F64(y)) if *x == *y as f32 => None,
        (x, y) if x.as_i64().is_some() && x.as_i64() == y.as_i64() => None,
        (x, y) if x == y => None,
        (x, y) => Some(format!("{path}: {x:?} vs {y:?}")),
    }
}

#[test]
fn raw_blob_decodes_and_rebuilds_semantically_equal() {
    let preset = l6helix::parse_blob(OBJ22_BLOB).expect("raw blob");
    let rebuilt = l6helix::build_blob(&preset.body).expect("rebuild");
    let (_, a) = l6helix::split_container(OBJ22_BLOB).unwrap();
    let (_, b) = l6helix::split_container(&rebuilt).unwrap();
    let va = podgo_core::value::decode_all(&a).unwrap();
    let vb = podgo_core::value::decode_all(&b).unwrap();
    if let Some(d) = diff(&va, &vb, "body") {
        panic!("rebuilt body differs: {d}");
    }
    assert!(l6helix::blobs_equal_normalized(OBJ22_BLOB, &rebuilt));
    let again = l6helix::parse_blob(&rebuilt).expect("reparse");
    assert_eq!(preset.chain.len(), again.chain.len());
    assert_eq!(preset.current_snapshot, again.current_snapshot);
}

#[test]
fn editor_pgp_roundtrip_preserves_models_and_params() {
    for message in [OBJ22_KNOB, OBJ22_PRESET2] {
        let preset = l6helix::parse_blob(&blob(message)).expect("parses");
        let before = preset.chain.clone();
        let editor = PresetEditor::new(preset);
        let pgp = editor.to_pgp("Parity").expect("export");
        let (imported, warnings) = PresetEditor::from_pgp(&pgp).expect("import");
        assert!(warnings.is_empty(), "fixture models are all in the catalog");
        let after = imported.preset().expect("decode imported").chain;
        assert_eq!(before.len(), after.len());
        for (a, b) in before.iter().zip(&after) {
            match (a, b) {
                (None, None) => {}
                (Some(a), Some(b)) => {
                    assert_eq!(a.model_id, b.model_id);
                    assert_eq!(a.category, b.category);
                    assert_eq!(a.enabled, b.enabled);
                    assert_eq!(a.params.len(), b.params.len());
                }
                _ => panic!("chain shape changed across .pgp round-trip"),
            }
        }
    }
}

#[test]
fn official_pgp_imports_and_exports() {
    for text in [PGP_A, PGP_PRESET2] {
        let pgp: serde_json::Value = serde_json::from_str(text).expect("json");
        let (editor, warnings) = PresetEditor::from_pgp(&pgp).expect("import");
        assert!(warnings.is_empty());
        let preset = editor.preset().expect("decode");
        assert!(!preset.chain.is_empty());
        let exported = editor.to_pgp("Parity").expect("export");
        let (again, warnings) = PresetEditor::from_pgp(&exported).expect("re-import");
        assert!(warnings.is_empty());
        assert_eq!(
            preset.chain.iter().flatten().count(),
            again
                .preset()
                .expect("decode")
                .chain
                .iter()
                .flatten()
                .count()
        );
    }
}
