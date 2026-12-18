//! l6-helix container: magic + offset table + one MessagePack body.
//!
//! Ported from `src/openpodgo/l6helix.py`. The body map is preserved
//! verbatim; editing mutates it and re-derives this view, so unknown keys
//! survive a round-trip.

use crate::error::{Error, Result};
use crate::value::{Value, decode, decode_all, encode, text, write_value};

pub const MAGIC: &[u8] = b"l6-helix\0";
pub const KEY_STATUS: i64 = 103;
pub const KEY_RESULT: i64 = 104;
pub const KEY_ERROR_CODE: i64 = 111;

pub const BODY_DSP0: i64 = 0;
pub const BODY_FOOTSWITCH: i64 = 3;
pub const BODY_CONTROLLER: i64 = 4;
pub const BODY_GLOBAL: i64 = 5;
pub const BODY_META: i64 = 7;
pub const BODY_SNAPSHOTS: i64 = 10;
pub const DSP_CHAIN: i64 = 22;
pub const GLOBAL_TEMPO: i64 = 16;
pub const META_PRODUCT: i64 = 36;
pub const META_FIRMWARE: i64 = 37;

pub const ENTRY_CLASS: i64 = 19;
pub const ENTRY_PAYLOAD: i64 = 20;
pub const CLASS_INPUT: i64 = 0;
pub const CLASS_OUTPUT: i64 = 1;
pub const CLASS_BLOCK: i64 = 6;
pub const CLASS_LOOPER: i64 = 7;
pub const CLASS_EMPTY: i64 = 8;

pub const LOOPER_MODEL_ID: i64 = 8;
pub const BLK_CATEGORY: i64 = 9;
pub const BLK_ENABLED: i64 = 10;
pub const BLK_PARAMS: i64 = 11;
pub const BLK_MODEL: i64 = 24;
pub const MODEL_NO_SNAPSHOT_BYPASS: i64 = 23;
pub const MODEL_ID: i64 = 25;
pub const MODEL_UNKNOWN_26: i64 = 26;
pub const PARAMS_TOTAL: i64 = 2;
pub const PARAMS_SNAPSHOTTABLE: i64 = 3;
pub const PARAMS_VALUES: i64 = 4;
pub const IO_PARAMS: i64 = 7;
pub const IO_INPUT_SETTING: i64 = 5;
pub const IO_OUTPUT_SETTING: i64 = 6;

pub const SNAP_VALID: i64 = 0;
pub const SNAP_ENABLES: i64 = 3;
pub const SNAP_NAME: i64 = 4;
pub const SNAP_TEMPO: i64 = 5;
pub const SNAPS_CURRENT: i64 = 6;
pub const SNAPS_LIST: i64 = 10;

const BLOB_TABLE_KEYS: [i64; 9] = [0, 1, 3, 4, 2, 5, 6, 7, 10];
const BLOB_TABLE_LEN: usize = BLOB_TABLE_KEYS.len() + 3;

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub model_id: i64,
    pub category: i64,
    pub enabled: bool,
    pub params: Vec<Value>,
    pub no_snapshot_bypass: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub name: String,
    pub valid: bool,
    pub tempo: f64,
    /// `[input, 10 blocks, output]`
    pub enables: Vec<bool>,
}

#[derive(Debug, Clone)]
pub struct Preset {
    pub chain: Vec<Option<Block>>,
    pub input_params: Vec<Value>,
    pub output_params: Vec<Value>,
    pub tempo: Option<f64>,
    pub current_snapshot: usize,
    pub snapshots: Vec<Snapshot>,
    pub product: String,
    pub firmware: String,
    pub body: Value,
}

pub fn unpack_message(buf: &[u8]) -> Result<Value> {
    let (value, _) = decode(buf)?;
    if !matches!(value, Value::Map(_)) {
        return Err(Error::Protocol("message is not a map".into()));
    }
    Ok(value)
}

pub fn extract_result(buf: &[u8]) -> Result<Value> {
    let msg = unpack_message(buf)?;
    let status = msg.get(KEY_STATUS).and_then(Value::as_i64).unwrap_or(0);
    if status != 0 {
        let code = msg
            .get(KEY_RESULT)
            .and_then(|v| v.get(KEY_ERROR_CODE))
            .and_then(Value::as_i64);
        return Err(Error::DeviceStatus { status, code });
    }
    Ok(msg.get(KEY_RESULT).cloned().unwrap_or(Value::Nil))
}

pub fn extract_blob(buf: &[u8]) -> Result<Vec<u8>> {
    match extract_result(buf)? {
        Value::Str(b) | Value::Bin(b) => Ok(b),
        other => Err(Error::Protocol(format!("result is not a blob: {other:?}"))),
    }
}

/// Validate the magic and return `(offsets, body_bytes)`.
pub fn split_container(blob: &[u8]) -> Result<(Vec<u32>, Vec<u8>)> {
    let (magic, used) = decode(blob)?;
    if magic.as_bytes() != Some(MAGIC) {
        return Err(Error::Protocol(format!(
            "not an l6-helix container: {magic:?}"
        )));
    }
    let (table, table_used) = decode(&blob[used..])?;
    let table = table
        .as_bytes()
        .ok_or_else(|| Error::Protocol("invalid offset table".into()))?;
    if table.len() % 4 != 0 {
        return Err(Error::Protocol("invalid offset table".into()));
    }
    let offsets = table
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    Ok((offsets, blob[used + table_used..].to_vec()))
}

pub fn build_blob(body: &Value) -> Result<Vec<u8>> {
    let body_packed = encode(body);
    let mut magic = vec![0xa0 | MAGIC.len() as u8];
    magic.extend_from_slice(MAGIC);
    let table_bytes = BLOB_TABLE_LEN * 4;
    let body_start = magic.len() + 3 + table_bytes;
    let blob_end = body_start + body_packed.len();

    let keypos = toplevel_key_offsets(body)?;
    let mut table = Vec::with_capacity(BLOB_TABLE_LEN);
    table.push(body_start as u32);
    for key in BLOB_TABLE_KEYS {
        table.push(match keypos.iter().find(|(k, _)| *k == key) {
            Some((_, pos)) => (body_start + pos) as u32,
            None => blob_end as u32,
        });
    }
    table.push(blob_end as u32);
    table.push(blob_end as u32);

    let mut raw_table = Vec::with_capacity(table_bytes);
    for v in table {
        raw_table.extend_from_slice(&v.to_le_bytes());
    }
    let mut out = magic;
    out.push(0xda);
    out.extend_from_slice(&(raw_table.len() as u16).to_be_bytes());
    out.extend_from_slice(&raw_table);
    out.extend_from_slice(&body_packed);
    Ok(out)
}

fn toplevel_key_offsets(body: &Value) -> Result<Vec<(i64, usize)>> {
    let entries = body.map();
    if entries.len() > 15 {
        return Err(Error::Invalid(
            "body with >15 keys: map header is not 1 byte".into(),
        ));
    }
    let mut pos = 1usize;
    let mut out = Vec::with_capacity(entries.len());
    for (key, value) in entries {
        let k = key
            .as_i64()
            .ok_or_else(|| Error::Protocol("non-integer body key".into()))?;
        out.push((k, pos));
        let mut buf = Vec::new();
        write_value(key, &mut buf);
        write_value(value, &mut buf);
        pos += buf.len();
    }
    Ok(out)
}

pub fn parse_blob(blob: &[u8]) -> Result<Preset> {
    let (_, body_bytes) = split_container(blob)?;
    parse_body(decode_all(&body_bytes)?)
}

fn required(value: &Value, key: i64) -> Result<&Value> {
    value
        .get(key)
        .ok_or_else(|| Error::Protocol(format!("missing body key {key}")))
}

fn values_of(node: &Value) -> Result<Vec<Value>> {
    let v = required(node, PARAMS_VALUES)?;
    if !matches!(v, Value::Array(_)) {
        return Err(Error::Protocol("params values is not an array".into()));
    }
    Ok(v.array().to_vec())
}

pub fn parse_body(body: Value) -> Result<Preset> {
    let dsp0 = required(&body, BODY_DSP0)?;
    let chain_entries = required(dsp0, DSP_CHAIN)?;
    let mut chain = Vec::new();
    let mut input_params = Vec::new();
    let mut output_params = Vec::new();

    for entry in chain_entries.array() {
        let cls = required(entry, ENTRY_CLASS)?.as_i64().unwrap_or(-1);
        let payload = entry.get(ENTRY_PAYLOAD);
        match cls {
            CLASS_INPUT => {
                let p = payload.ok_or_else(|| Error::Protocol("input without payload".into()))?;
                let node = required(p, IO_PARAMS)?;
                input_params = values_of(node)?;
            }
            CLASS_OUTPUT => {
                let p = payload.ok_or_else(|| Error::Protocol("output without payload".into()))?;
                let node = required(p, IO_PARAMS)?;
                output_params = values_of(node)?;
            }
            CLASS_EMPTY => chain.push(None),
            CLASS_BLOCK => {
                let p = payload.ok_or_else(|| Error::Protocol("block without payload".into()))?;
                let model = required(p, BLK_MODEL)?;
                chain.push(Some(Block {
                    model_id: required(model, MODEL_ID)?.as_i64().unwrap_or(-1),
                    category: required(p, BLK_CATEGORY)?.as_i64().unwrap_or(0),
                    enabled: required(p, BLK_ENABLED)?.as_bool().unwrap_or(false),
                    params: values_of(required(p, BLK_PARAMS)?)?,
                    no_snapshot_bypass: model
                        .get(MODEL_NO_SNAPSHOT_BYPASS)
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                }));
            }
            CLASS_LOOPER => {
                let p = payload.ok_or_else(|| Error::Protocol("looper without payload".into()))?;
                chain.push(Some(Block {
                    model_id: required(p, LOOPER_MODEL_ID)?.as_i64().unwrap_or(-1),
                    category: required(p, BLK_CATEGORY)?.as_i64().unwrap_or(0),
                    enabled: required(p, BLK_ENABLED)?.as_bool().unwrap_or(false),
                    params: values_of(required(p, IO_PARAMS)?)?,
                    no_snapshot_bypass: false,
                }));
            }
            other => {
                return Err(Error::Protocol(format!(
                    "chain entry with unknown class: {other}"
                )));
            }
        }
    }

    let snaps_node = body.get(BODY_SNAPSHOTS).cloned().unwrap_or(Value::Nil);
    let mut snapshots = Vec::new();
    if let Some(list) = snaps_node.get(SNAPS_LIST) {
        for snap in list.array() {
            let enables = required(snap, SNAP_ENABLES)?
                .array()
                .iter()
                .map(|pair| {
                    pair.array()
                        .get(1)
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                })
                .collect();
            snapshots.push(Snapshot {
                name: snap
                    .get(SNAP_NAME)
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                valid: snap
                    .get(SNAP_VALID)
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                tempo: snap.get(SNAP_TEMPO).and_then(Value::as_f64).unwrap_or(0.0),
                enables,
            });
        }
    }

    let meta = body.get(BODY_META).cloned().unwrap_or(Value::Nil);
    let glob = body.get(BODY_GLOBAL).cloned().unwrap_or(Value::Nil);
    Ok(Preset {
        chain,
        input_params,
        output_params,
        tempo: glob.get(GLOBAL_TEMPO).and_then(Value::as_f64),
        current_snapshot: snaps_node
            .get(SNAPS_CURRENT)
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        snapshots,
        product: meta
            .get(META_PRODUCT)
            .and_then(Value::as_str)
            .unwrap_or_default(),
        firmware: meta
            .get(META_FIRMWARE)
            .and_then(Value::as_str)
            .unwrap_or_default(),
        body,
    })
}

/// Semantic equality of two blobs: same decoded body, f32 values compared
/// after a round-trip through f32, NUL padding on strings ignored.
pub fn blobs_equal_normalized(a: &[u8], b: &[u8]) -> bool {
    if a == b {
        return true;
    }
    let Ok((_, body_a)) = split_container(a) else {
        return false;
    };
    let Ok((_, body_b)) = split_container(b) else {
        return false;
    };
    match (decode_all(&body_a), decode_all(&body_b)) {
        (Ok(va), Ok(vb)) => normalize(&va) == normalize(&vb),
        _ => false,
    }
}

fn normalize(value: &Value) -> Value {
    match value {
        Value::Map(entries) => {
            let mut out: Vec<(Value, Value)> = entries
                .iter()
                .map(|(k, v)| (k.clone(), normalize(v)))
                .collect();
            out.sort_by_key(|(k, _)| format!("{k:?}"));
            Value::Map(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(normalize).collect()),
        Value::F32(x) => Value::F32(*x),
        Value::F64(x) => Value::F32(*x as f32),
        Value::Int(n) if *n >= 0 => Value::UInt(*n as u64),
        Value::Str(b) | Value::Bin(b) => {
            let mut end = b.len();
            while end > 0 && b[end - 1] == 0 {
                end -= 1;
            }
            Value::Str(b[..end].to_vec())
        }
        other => other.clone(),
    }
}

pub fn text_value(value: &Value) -> String {
    value.as_bytes().map(text).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_blob_roundtrips() {
        let mut body = Value::Map(Vec::new());
        body.set(
            BODY_DSP0,
            Value::Map(vec![
                (Value::Int(21), Value::UInt(0)),
                (
                    Value::Int(DSP_CHAIN),
                    Value::Array(vec![
                        Value::Map(vec![
                            (Value::Int(ENTRY_CLASS), Value::UInt(0)),
                            (
                                Value::Int(ENTRY_PAYLOAD),
                                Value::Map(vec![
                                    (Value::Int(IO_INPUT_SETTING), Value::UInt(1)),
                                    (
                                        Value::Int(IO_PARAMS),
                                        Value::Map(vec![
                                            (Value::Int(PARAMS_TOTAL), Value::UInt(3)),
                                            (Value::Int(PARAMS_SNAPSHOTTABLE), Value::UInt(3)),
                                            (
                                                Value::Int(PARAMS_VALUES),
                                                Value::Array(vec![
                                                    Value::Bool(true),
                                                    Value::F32(-60.0),
                                                    Value::F32(0.1),
                                                ]),
                                            ),
                                        ]),
                                    ),
                                ]),
                            ),
                        ]),
                        Value::Map(vec![
                            (Value::Int(ENTRY_CLASS), Value::UInt(8)),
                            (Value::Int(ENTRY_PAYLOAD), Value::Nil),
                        ]),
                    ]),
                ),
            ]),
        );
        body.set(
            BODY_GLOBAL,
            Value::Map(vec![(Value::Int(16), Value::F32(120.0))]),
        );
        let blob = build_blob(&body).unwrap();
        let preset = parse_blob(&blob).unwrap();
        assert_eq!(preset.chain.len(), 1);
        assert!(preset.chain[0].is_none());
        assert_eq!(preset.input_params.len(), 3);
        assert_eq!(preset.tempo, Some(120.0));
        assert!(blobs_equal_normalized(&blob, &blob));
    }
}
