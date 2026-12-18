//! Preset listing/streaming and active-preset reads.

use crate::error::{Error, Result};
use crate::l6helix::{self, Preset};
use crate::packets;
use crate::session::Session;
use crate::usb::Transport;
use crate::value::{Value, decode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetEntry {
    /// Stable preset id on the device.
    pub index: u16,
    pub name: String,
    /// Position in the stream = Program Change number (0-127).
    pub slot: usize,
}

#[derive(Debug, Clone)]
pub struct PresetStream {
    pub raw: Vec<u8>,
    pub chunks: usize,
    pub chunk_payloads: Vec<Vec<u8>>,
}

pub const OBJ_SLOT_CHECKSUMS: i64 = 14;
pub const OBJ_ACTIVE_PRESET: i64 = 22;
pub const OBJ_ACTIVE_STATE: i64 = 23;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveState {
    pub setlist: i64,
    pub slot: i64,
    pub name: String,
}

pub fn read_setlists(session: &mut Session, transport: &mut dyn Transport) -> Result<Vec<String>> {
    session.handshake(transport)?;
    let resp = transport.request(packets::OPEN_PRESETS, crate::usb::OP_TIMEOUT)?;
    Ok(parse_setlists(&resp))
}

pub fn parse_setlists(resp: &[u8]) -> Vec<String> {
    let Some(start) = resp.windows(2).position(|w| w == [0x83, 0x66]) else {
        return Vec::new();
    };
    let Ok((outer, _)) = decode(&resp[start..]) else {
        return Vec::new();
    };
    let Some(Value::Array(items)) = outer.get(104) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|el| {
            let Value::Map(entries) = el else { return None };
            entries.first().and_then(|(_, v)| v.as_str())
        })
        .collect()
}

pub fn stream_presets(
    session: &mut Session,
    transport: &mut dyn Transport,
    setlist: u8,
) -> Result<PresetStream> {
    session.handshake(transport)?;
    transport.request(packets::OPEN_PRESETS, crate::usb::OP_TIMEOUT)?;
    session.advance_seq();
    let ack = transport.request(&packets::build_open_stream(setlist), crate::usb::OP_TIMEOUT)?;
    session.advance_seq();

    let head = ack.get(packets::FIRST_DATA_HEADER_LEN..).unwrap_or(&[]);
    let mut buf = head.to_vec();
    let mut payloads = Vec::new();
    let base = packets::CHUNK_FIRST_OFFSET;
    let mut seq = packets::CHUNK_FIRST_SEQ;
    let mut offset = base;
    let mut chunks = 0;

    for _ in 0..packets::MAX_CHUNKS {
        let resp = transport.request(
            &packets::build_chunk_request(seq, offset),
            crate::usb::OP_TIMEOUT,
        )?;
        chunks += 1;
        let payload = resp.get(packets::RESPONSE_HEADER_LEN..).unwrap_or(&[]);
        if payload.is_empty() {
            break;
        }
        payloads.push(payload.to_vec());
        let pos = head.len() + (offset - base) as usize;
        let end = pos + payload.len();
        if end > buf.len() {
            buf.resize(end, 0);
        }
        buf[pos..end].copy_from_slice(payload);

        if scan_preset_entries(&buf).len() >= packets::PRESET_COUNT {
            break;
        }
        offset = offset
            .checked_add(packets::CHUNK_OFFSET_STEP)
            .ok_or_else(|| Error::Invalid("stream offset overflows u32".into()))?;
        seq = packets::next_seq(seq);
    }

    Ok(PresetStream {
        raw: buf,
        chunks,
        chunk_payloads: payloads,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

pub fn scan_preset_entries(raw: &[u8]) -> Vec<(u16, String)> {
    let marker = [0xcd, 0x00, packets::PRESET_NAME_KEY as u8];
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(j) = find_subslice(raw, &marker, i) {
        i = j + marker.len();
        let name = decode(&raw[j + 3..(j + 3 + 80).min(raw.len())])
            .ok()
            .and_then(|(v, _)| v.as_str());
        let Some(name) = name else { continue };
        if j >= 5 && raw[j - 5] == 0x81 && raw[j - 4] == 0xcd {
            let index = ((raw[j - 3] as u16) << 8) | raw[j - 2] as u16;
            out.push((index, name));
        }
    }
    out
}

pub fn parse_preset_list(raw: &[u8]) -> Result<Vec<PresetEntry>> {
    let entries = scan_preset_entries(raw);
    if entries.is_empty() {
        return Err(Error::Invalid(
            "no preset entries found in the stream".into(),
        ));
    }
    Ok(entries
        .into_iter()
        .enumerate()
        .map(|(slot, (index, name))| PresetEntry { index, name, slot })
        .collect())
}

pub fn read_object(
    session: &mut Session,
    transport: &mut dyn Transport,
    k100: i64,
    k101: Value,
) -> Result<Vec<u8>> {
    session.handshake(transport)?;
    transport.request(packets::OPEN_PRESETS, crate::usb::OP_TIMEOUT)?;
    let payload = Value::Map(vec![
        (Value::Int(102), Value::UInt(1002)),
        (Value::Int(100), Value::Int(k100)),
        (Value::Int(101), k101),
    ]);
    let pkt = packets::build_vendor_open(packets::OPEN_STREAM, &payload, 0x07)?;
    let resp = transport.request(&pkt, crate::usb::OP_TIMEOUT)?;
    let mut buf = resp
        .get(packets::FIRST_DATA_HEADER_LEN..)
        .unwrap_or(&[])
        .to_vec();
    let mut seq = packets::CHUNK_FIRST_SEQ;
    let mut offset = packets::CHUNK_FIRST_OFFSET;
    for _ in 0..packets::MAX_CHUNKS {
        let r = transport.request(
            &packets::build_chunk_request(seq, offset),
            crate::usb::OP_TIMEOUT,
        )?;
        let payload = r.get(packets::RESPONSE_HEADER_LEN..).unwrap_or(&[]);
        if payload.is_empty() {
            break;
        }
        buf.extend_from_slice(&payload[..payload.len().min(packets::CHUNK_WINDOW)]);
        offset = offset
            .checked_add(packets::CHUNK_OFFSET_STEP)
            .ok_or_else(|| Error::Invalid("stream offset overflows u32".into()))?;
        seq = packets::next_seq(seq);
    }
    Ok(buf)
}

pub fn read_active_preset(session: &mut Session, transport: &mut dyn Transport) -> Result<Preset> {
    let buf = read_object(
        session,
        transport,
        OBJ_ACTIVE_PRESET,
        Value::Map(vec![
            (Value::Int(107), Value::UInt(0)),
            (Value::Int(101), Value::UInt(2)),
        ]),
    )?;
    l6helix::parse_blob(&l6helix::extract_blob(&buf)?)
}

pub fn parse_slot_checksums(buf: &[u8]) -> Result<Vec<(i64, Option<i64>)>> {
    let result = l6helix::extract_result(buf)?;
    let mut out = Vec::new();
    for el in result.array() {
        let Value::Map(entries) = el else { continue };
        if entries.len() != 1 {
            continue;
        }
        let (slot, crc) = &entries[0];
        if let Some(slot) = slot.as_i64() {
            out.push((slot, crc.as_i64()));
        }
    }
    Ok(out)
}

pub fn read_slot_checksums(
    session: &mut Session,
    transport: &mut dyn Transport,
    setlist: i64,
) -> Result<Vec<(i64, Option<i64>)>> {
    let buf = read_object(
        session,
        transport,
        OBJ_SLOT_CHECKSUMS,
        Value::Map(vec![
            (Value::Int(107), Value::Int(setlist)),
            (Value::Int(101), Value::UInt(2)),
        ]),
    )?;
    parse_slot_checksums(&buf)
}

pub fn parse_active_state(result: &Value) -> ActiveState {
    ActiveState {
        setlist: result.get(107).and_then(Value::as_i64).unwrap_or(0),
        slot: result.get(108).and_then(Value::as_i64).unwrap_or(0),
        name: result.get(109).map(l6helix::text_value).unwrap_or_default(),
    }
}

pub fn read_active_state(
    session: &mut Session,
    transport: &mut dyn Transport,
) -> Result<ActiveState> {
    let buf = read_object(
        session,
        transport,
        OBJ_ACTIVE_STATE,
        Value::Map(vec![
            (Value::Int(107), Value::UInt(0)),
            (Value::Int(101), Value::UInt(2)),
        ]),
    )?;
    Ok(parse_active_state(&l6helix::extract_result(&buf)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_finds_entries_in_stream_order() {
        let mut raw = vec![0xdc, 0x00, 0x80];
        for (i, name) in [(5u16, "Foo"), (9, "Bar")] {
            raw.extend_from_slice(&[0x81, 0xcd, (i >> 8) as u8, i as u8, 0x83, 0xcd, 0x00, 0x6d]);
            raw.push(0xa0 | name.len() as u8);
            raw.extend_from_slice(name.as_bytes());
        }
        let entries = parse_preset_list(&raw).unwrap();
        assert_eq!(entries[0].index, 5);
        assert_eq!(entries[0].slot, 0);
        assert_eq!(entries[1].name, "Bar");
    }
}
