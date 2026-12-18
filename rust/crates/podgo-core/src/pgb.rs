//! POD Go Edit `.pgb` backup container (AF6L).
//!
//! Layout derived from official backups:
//! - 24-byte header: magic `AF6L`, version 1, footer offset, count.
//! - Payloads laid out consecutively, each either raw (`IDGP`, optional
//!   `CSED`, `MNLS`) or zlib-compressed (everything else).
//! - Footer: `count` fixed 36-byte records: 4-byte tag + eight u32 fields:
//!   `[offset, 0, stored_len, 0, compressed(1)/raw(0), raw_len, 0, 0]`.
//!
//! Four-char tags are stored little-endian in the file: `IDGP` is `PGDI`,
//! `BOLG` is `GLOB`, `SDMU` is `UMDS`, setlists are `LS00`, `LS01` and IR
//! slots are `I000`..`I07F`. We keep the exact on-disk bytes.

use crate::error::{Error, Result};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::io::{Read, Write};

pub const MAGIC: &[u8; 4] = b"AF6L";
pub const VERSION: u32 = 1;
const HEADER_LEN: usize = 24;
const RECORD_LEN: usize = 36;
const MAX_RAW_LEN: usize = 64 * 1024 * 1024;

pub const TAG_IDGP: [u8; 4] = *b"IDGP";
pub const TAG_CSED: [u8; 4] = *b"CSED";
pub const TAG_MNLS: [u8; 4] = *b"MNLS";
pub const TAG_BOLG: [u8; 4] = *b"BOLG";
pub const TAG_SDMU: [u8; 4] = *b"SDMU";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgbRecord {
    pub tag: [u8; 4],
    /// Uncompressed payload.
    pub data: Vec<u8>,
    pub compressed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgbFile {
    pub records: Vec<PgbRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idgp {
    pub device: u32,
    pub device_version: u32,
    pub build: u32,
    pub reserved: u32,
    pub timestamp: u64,
}

impl Idgp {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() != 24 {
            return Err(Error::Invalid(format!(
                "IDGP payload must be 24 bytes, got {}",
                data.len()
            )));
        }
        let u32_at = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(data[at..at + 8].try_into().unwrap());
        Ok(Self {
            device: u32_at(0),
            device_version: u32_at(4),
            build: u32_at(8),
            reserved: u32_at(12),
            timestamp: u64_at(16),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgbSummary {
    pub idgp: Idgp,
    pub comment: Option<String>,
    pub setlist_names: Vec<String>,
    pub setlists: Vec<PgbSetlistSummary>,
    pub ir_slots: Vec<u8>,
    /// Entries in the `SDMU` model metadata archive (`data.umds`).
    pub model_data_entries: Option<usize>,
    pub globals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgbSetlistSummary {
    pub index: u8,
    pub name: String,
    pub presets: usize,
    pub nonempty: usize,
}

impl PgbFile {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_LEN || &bytes[..4] != MAGIC {
            return Err(Error::Invalid(".pgb: bad AF6L magic".into()));
        }
        let version = u32_at(bytes, 4)?;
        if version != VERSION {
            return Err(Error::Invalid(format!(
                ".pgb: unsupported version {version}"
            )));
        }
        let footer_start = u32_at(bytes, 8)? as usize;
        let count = u32_at(bytes, 16)? as usize;
        let footer_len = count
            .checked_mul(RECORD_LEN)
            .ok_or_else(|| Error::Invalid(".pgb: footer count overflow".into()))?;
        let footer_end = footer_start
            .checked_add(footer_len)
            .ok_or_else(|| Error::Invalid(".pgb: footer offset overflow".into()))?;
        if footer_start < HEADER_LEN || footer_end > bytes.len() {
            return Err(Error::Invalid(format!(
                ".pgb: footer {footer_start}..{footer_end} outside file {}",
                bytes.len()
            )));
        }

        let mut records = Vec::with_capacity(count);
        for index in 0..count {
            let base = footer_start + index * RECORD_LEN;
            let rec = &bytes[base..base + RECORD_LEN];
            let tag: [u8; 4] = rec[..4].try_into().unwrap();
            let field = |slot: usize| -> usize {
                u32::from_le_bytes(rec[4 + slot * 4..8 + slot * 4].try_into().unwrap()) as usize
            };
            let offset = field(0);
            let stored_len = field(2);
            let mode = field(4);
            let raw_len = field(5);
            if raw_len > MAX_RAW_LEN || stored_len > MAX_RAW_LEN {
                return Err(Error::Invalid(format!(
                    ".pgb record {} ({:?}): length out of range",
                    index, tag
                )));
            }
            let end = offset
                .checked_add(stored_len)
                .ok_or_else(|| Error::Invalid(".pgb: record offset overflow".into()))?;
            if offset < HEADER_LEN || end > footer_start || end > bytes.len() {
                return Err(Error::Invalid(format!(
                    ".pgb record {} ({:?}): data {offset}..{end} outside payload area",
                    index, tag
                )));
            }
            let stored = &bytes[offset..end];
            let (data, compressed) = match mode {
                0 => {
                    if stored_len != raw_len {
                        return Err(Error::Invalid(format!(
                            ".pgb record {} ({:?}): raw length mismatch",
                            index, tag
                        )));
                    }
                    (stored.to_vec(), false)
                }
                1 => {
                    let decoded = zlib_decode(stored, raw_len)?;
                    (decoded, true)
                }
                other => {
                    return Err(Error::Invalid(format!(
                        ".pgb record {} ({:?}): unsupported compression mode {other}",
                        index, tag
                    )));
                }
            };
            records.push(PgbRecord {
                tag,
                data,
                compressed,
            });
        }
        Ok(Self { records })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut stored_parts: Vec<(usize, usize, Vec<u8>)> = Vec::with_capacity(self.records.len());
        let mut offset = HEADER_LEN;
        for record in &self.records {
            let stored = if record.compressed {
                zlib_encode(&record.data)?
            } else {
                record.data.clone()
            };
            let len = stored.len();
            if len > u32::MAX as usize || record.data.len() > u32::MAX as usize {
                return Err(Error::Invalid(".pgb: record too large".into()));
            }
            if offset
                .checked_add(len)
                .is_none_or(|end| end > u32::MAX as usize)
            {
                return Err(Error::Invalid(
                    ".pgb: file too large for u32 offsets".into(),
                ));
            }
            stored_parts.push((offset, len, stored));
            offset += len;
        }
        let footer_start = offset;
        let footer_len = self
            .records
            .len()
            .checked_mul(RECORD_LEN)
            .ok_or_else(|| Error::Invalid(".pgb: too many records".into()))?;
        if footer_start.checked_add(footer_len).is_none() {
            return Err(Error::Invalid(".pgb: file too large".into()));
        }

        let mut out = Vec::with_capacity(footer_start + footer_len);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(footer_start as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(self.records.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for (_, _, stored) in &stored_parts {
            out.extend_from_slice(stored);
        }
        for (record, (record_offset, stored_len, _)) in self.records.iter().zip(&stored_parts) {
            out.extend_from_slice(&record.tag);
            let fields = [
                *record_offset as u32,
                0,
                *stored_len as u32,
                0,
                u32::from(record.compressed),
                record.data.len() as u32,
                0,
                0,
            ];
            for field in fields {
                out.extend_from_slice(&field.to_le_bytes());
            }
        }
        Ok(out)
    }

    pub fn find(&self, tag: &[u8; 4]) -> Option<&PgbRecord> {
        self.records.iter().find(|record| &record.tag == tag)
    }

    /// Raw RIFF/WAV payloads of the IR slots stored in the backup.
    pub fn ir_files(&self) -> Vec<(u8, &[u8])> {
        self.records
            .iter()
            .filter_map(|record| {
                decode_ir_tag(&record.tag).map(|slot| (slot, record.data.as_slice()))
            })
            .collect()
    }

    pub fn raw_records(&self, tag: &[u8; 4]) -> impl Iterator<Item = &PgbRecord> {
        self.records.iter().filter(move |record| &record.tag == tag)
    }

    pub fn validate(&self) -> Result<()> {
        self.summary().map(|_| ())
    }

    pub fn summary(&self) -> Result<PgbSummary> {
        let idgp = self
            .find(&TAG_IDGP)
            .ok_or_else(|| Error::Invalid(".pgb: missing IDGP metadata".into()))?;
        let idgp = Idgp::parse(&idgp.data)?;
        let comment = self
            .find(&TAG_CSED)
            .map(|record| String::from_utf8_lossy(&record.data).into_owned());
        let names_record = self
            .find(&TAG_MNLS)
            .ok_or_else(|| Error::Invalid(".pgb: missing MNLS setlist names".into()))?;
        let setlist_names = split_nul_names(&names_record.data);
        if setlist_names.is_empty() {
            return Err(Error::Invalid(".pgb: empty setlist names".into()));
        }

        let globals_record = self
            .find(&TAG_BOLG)
            .ok_or_else(|| Error::Invalid(".pgb: missing BOLG globals".into()))?;
        let globals_doc: Json = serde_json::from_slice(&globals_record.data)
            .map_err(|e| Error::Invalid(format!(".pgb: globals JSON: {e}")))?;
        let globals = globals_doc
            .as_object()
            .ok_or_else(|| Error::Invalid(".pgb: globals is not an object".into()))?
            .keys()
            .cloned()
            .collect();

        let mut ir_slots = Vec::new();
        let mut setlists = Vec::new();
        let mut seen_setlists = BTreeMap::new();
        let mut model_data_entries = None;
        for record in &self.records {
            if let Some(slot) = decode_ir_tag(&record.tag) {
                if !record.data.starts_with(b"RIFF") {
                    return Err(Error::Invalid(format!(
                        ".pgb: IR slot {slot} is not a RIFF/WAV payload"
                    )));
                }
                ir_slots.push(slot);
            } else if record.tag == TAG_SDMU {
                let doc: Json = serde_json::from_slice(&record.data)
                    .map_err(|e| Error::Invalid(format!(".pgb: model metadata JSON: {e}")))?;
                model_data_entries = Some(
                    doc.pointer("/data/umds")
                        .and_then(Json::as_array)
                        .map(Vec::len)
                        .unwrap_or(0),
                );
            } else if let Some(index) = decode_setlist_tag(&record.tag) {
                if seen_setlists.insert(index, true).is_some() {
                    return Err(Error::Invalid(format!(
                        ".pgb: duplicate setlist index {index}"
                    )));
                }
                let doc: Json = serde_json::from_slice(&record.data)
                    .map_err(|e| Error::Invalid(format!(".pgb: setlist {index} JSON: {e}")))?;
                if doc.get("schema").and_then(Json::as_str) != Some("L6Setlist") {
                    return Err(Error::Invalid(format!(
                        ".pgb: setlist {index} is not L6Setlist"
                    )));
                }
                let name = doc
                    .pointer("/data/meta/name")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string();
                let presets = doc
                    .pointer("/data/presets")
                    .and_then(Json::as_array)
                    .ok_or_else(|| {
                        Error::Invalid(format!(".pgb: setlist {index} has no presets array"))
                    })?;
                let nonempty = presets.iter().filter(|preset| !preset.is_null()).count();
                setlists.push(PgbSetlistSummary {
                    index,
                    name,
                    presets: presets.len(),
                    nonempty,
                });
            }
        }
        setlists.sort_by_key(|setlist| setlist.index);
        ir_slots.sort_unstable();
        Ok(PgbSummary {
            idgp,
            comment,
            setlist_names,
            setlists,
            ir_slots,
            model_data_entries,
            globals,
        })
    }

    /// Wrap one preset from a setlist as a POD Go Edit `.pgp` document.
    pub fn preset_to_pgp(&self, setlist: u8, slot: usize) -> Result<Json> {
        let record = self
            .find(&encode_setlist_tag(setlist))
            .ok_or_else(|| Error::Invalid(format!(".pgb: setlist {setlist} not present")))?;
        let doc: Json = serde_json::from_slice(&record.data)
            .map_err(|e| Error::Invalid(format!(".pgb: setlist {setlist} JSON: {e}")))?;
        let preset = doc
            .pointer("/data/presets")
            .and_then(Json::as_array)
            .and_then(|presets| presets.get(slot))
            .ok_or_else(|| {
                Error::Invalid(format!(".pgb: setlist {setlist} slot {slot} not found"))
            })?;
        if preset.is_null() {
            return Err(Error::Invalid(format!(
                ".pgb: setlist {setlist} slot {slot} is empty"
            )));
        }
        let mut data = preset.clone();
        let data_obj = data
            .as_object_mut()
            .ok_or_else(|| Error::Invalid(".pgb: preset body is not an object".into()))?;
        let meta = data_obj
            .entry("meta")
            .or_insert_with(|| Json::Object(Default::default()))
            .as_object_mut()
            .ok_or_else(|| Error::Invalid(".pgb: preset meta is not an object".into()))?;
        meta.entry("application")
            .or_insert_with(|| Json::String("POD Go Edit".into()));
        if let Some(top_meta) = doc.get("meta").and_then(Json::as_object) {
            if let Some(appversion) = top_meta.get("appversion") {
                meta.entry("appversion")
                    .or_insert_with(|| appversion.clone());
            }
            if let Some(modifieddate) = top_meta.get("modifieddate") {
                meta.entry("modifieddate")
                    .or_insert_with(|| modifieddate.clone());
            }
        }
        Ok(serde_json::json!({
            "data": data,
            "meta": {"original": 0, "pbn": 0, "premium": 0},
            "schema": "L6Preset",
            "version": 6,
        }))
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    let end = at
        .checked_add(4)
        .ok_or_else(|| Error::Invalid(".pgb: offset overflow".into()))?;
    let slice = bytes
        .get(at..end)
        .ok_or_else(|| Error::Invalid(".pgb: truncated header".into()))?;
    Ok(u32::from_le_bytes(slice.try_into().unwrap()))
}

fn zlib_decode(stored: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let mut decoder = ZlibDecoder::new(stored);
    let mut out = Vec::with_capacity(expected_len.min(MAX_RAW_LEN));
    let mut limited = (&mut decoder).take(expected_len as u64 + 1);
    limited
        .read_to_end(&mut out)
        .map_err(|e| Error::Invalid(format!(".pgb: zlib decode: {e}")))?;
    if out.len() != expected_len {
        return Err(Error::Invalid(format!(
            ".pgb: zlib length mismatch (expected {expected_len}, got {})",
            out.len()
        )));
    }
    Ok(out)
}

fn zlib_encode(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(data)
        .map_err(|e| Error::Invalid(format!(".pgb: zlib encode: {e}")))?;
    encoder
        .finish()
        .map_err(|e| Error::Invalid(format!(".pgb: zlib finish: {e}")))
}

fn split_nul_names(data: &[u8]) -> Vec<String> {
    data.split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_digit(nibble: u8) -> u8 {
    b"0123456789ABCDEF"[(nibble & 0xF) as usize]
}

/// IR slot tag: 4CC `I0%02X` stored little-endian (`I000` -> bytes `000I`).
pub fn encode_ir_tag(slot: u8) -> [u8; 4] {
    [hex_digit(slot & 0xF), hex_digit(slot >> 4), b'0', b'I']
}

pub fn decode_ir_tag(tag: &[u8; 4]) -> Option<u8> {
    if tag[2] != b'0' || tag[3] != b'I' {
        return None;
    }
    let low = hex_nibble(tag[0])?;
    let high = hex_nibble(tag[1])?;
    Some((high << 4) | low)
}

/// Setlist tag: 4CC `LS%02X` stored little-endian (`LS00` -> bytes `00LS`).
pub fn encode_setlist_tag(index: u8) -> [u8; 4] {
    [hex_digit(index & 0xF), hex_digit(index >> 4), b'L', b'S']
}

pub fn decode_setlist_tag(tag: &[u8; 4]) -> Option<u8> {
    if tag[2] != b'L' || tag[3] != b'S' {
        return None;
    }
    let low = hex_nibble(tag[0])?;
    let high = hex_nibble(tag[1])?;
    Some((high << 4) | low)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn minimal_record(tag: [u8; 4], data: Vec<u8>, compressed: bool) -> PgbRecord {
        PgbRecord {
            tag,
            data,
            compressed,
        }
    }

    fn minimal_backup() -> PgbFile {
        let idgp = Idgp {
            device: 0x0021_0007,
            device_version: 0x0250_0000,
            build: 0x6e98_4472,
            reserved: 0,
            timestamp: 1_763_727_939,
        };
        let mut idgp_bytes = Vec::new();
        for value in [idgp.device, idgp.device_version, idgp.build, idgp.reserved] {
            idgp_bytes.extend_from_slice(&value.to_le_bytes());
        }
        idgp_bytes.extend_from_slice(&idgp.timestamp.to_le_bytes());

        let setlist = |name: &str, preset_count: usize| -> Vec<u8> {
            let presets: Vec<Json> = (0..preset_count)
                .map(|i| {
                    if i == 0 {
                        json!({"meta": {"name": "P"}})
                    } else {
                        Json::Null
                    }
                })
                .collect();
            serde_json::to_vec(&json!({
                "schema": "L6Setlist",
                "version": 1,
                "meta": {"name": name},
                "data": {"meta": {"name": name}, "presets": presets}
            }))
            .unwrap()
        };

        PgbFile {
            records: vec![
                minimal_record(TAG_IDGP, idgp_bytes, false),
                minimal_record(TAG_CSED, b"unit test".to_vec(), false),
                minimal_record(TAG_MNLS, b"Factory\0User\0".to_vec(), false),
                minimal_record(
                    TAG_BOLG,
                    br#"{"DSP":{},"EQ":{},"System":{},"Tuner":{}}"#.to_vec(),
                    true,
                ),
                minimal_record(encode_ir_tag(0), b"RIFF....WAVEdata".to_vec(), true),
                minimal_record(encode_ir_tag(0x12), b"RIFF....WAVEdata2".to_vec(), true),
                minimal_record(
                    TAG_SDMU,
                    br#"{"device":2162695,"data":{"umds":[{},{}]}}"#.to_vec(),
                    true,
                ),
                minimal_record(encode_setlist_tag(0), setlist("Factory", 4), true),
                minimal_record(encode_setlist_tag(1), setlist("User", 4), true),
            ],
        }
    }

    #[test]
    fn tag_roundtrips() {
        for slot in [0u8, 1, 0x0F, 0x10, 0x25, 0x7F] {
            let tag = encode_ir_tag(slot);
            assert_eq!(decode_ir_tag(&tag), Some(slot));
        }
        assert_eq!(encode_ir_tag(0), *b"000I");
        assert_eq!(encode_ir_tag(0x1F), *b"F10I");
        assert_eq!(encode_setlist_tag(0), *b"00LS");
        assert_eq!(encode_setlist_tag(1), *b"10LS");
        assert_eq!(decode_setlist_tag(b"10LS"), Some(1));
        assert_eq!(decode_ir_tag(b"IDGP"), None);
    }

    #[test]
    fn encode_decode_roundtrip_and_summary() {
        let backup = minimal_backup();
        let bytes = backup.encode().expect("encode");
        assert!(bytes.starts_with(MAGIC));
        let decoded = PgbFile::decode(&bytes).expect("decode");
        assert_eq!(decoded, backup);
        let summary = decoded.summary().expect("summary");
        assert_eq!(summary.idgp, Idgp::parse(&backup.records[0].data).unwrap());
        assert_eq!(summary.comment.as_deref(), Some("unit test"));
        assert_eq!(summary.setlist_names, vec!["Factory", "User"]);
        assert_eq!(summary.setlists.len(), 2);
        assert_eq!(summary.setlists[0].nonempty, 1);
        assert_eq!(summary.ir_slots, vec![0, 0x12]);
        assert_eq!(summary.model_data_entries, Some(2));
        assert_eq!(summary.globals, vec!["DSP", "EQ", "System", "Tuner"]);
    }

    #[test]
    fn compressed_records_actually_compress() {
        let backup = minimal_backup();
        let bytes = backup.encode().unwrap();
        let decoded = PgbFile::decode(&bytes).unwrap();
        let setlist = decoded.find(&encode_setlist_tag(0)).unwrap();
        assert!(setlist.compressed);
        let footer_start = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        assert_eq!(
            bytes.len() - footer_start,
            RECORD_LEN * backup.records.len()
        );
    }

    #[test]
    fn exports_preset_as_pgp_document() {
        let backup = minimal_backup();
        let pgp = backup.preset_to_pgp(0, 0).expect("preset 0");
        assert_eq!(pgp["schema"], "L6Preset");
        assert_eq!(pgp["version"], 6);
        assert_eq!(pgp["data"]["meta"]["name"], "P");
        assert_eq!(pgp["data"]["meta"]["application"], "POD Go Edit");
        assert!(backup.preset_to_pgp(0, 1).is_err(), "empty slot");
        assert!(backup.preset_to_pgp(7, 0).is_err(), "missing setlist");
    }

    #[test]
    fn rejects_bad_input() {
        assert!(PgbFile::decode(b"nope").is_err());
        let mut bytes = minimal_backup().encode().unwrap();
        bytes[0] = b'X';
        assert!(PgbFile::decode(&bytes).is_err());
        let truncated = &minimal_backup().encode().unwrap()[..40];
        assert!(PgbFile::decode(truncated).is_err());
    }
}
