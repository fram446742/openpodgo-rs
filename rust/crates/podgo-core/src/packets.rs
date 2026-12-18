//! Wire templates for the Helix/HX-family vendor protocol.
//!
//! Ported from `src/openpodgo/packets.py`. Multibyte integers are
//! little-endian. Only the fields known to vary (seq, cursor, setlist,
//! payload) are parameterized.

use crate::error::{Error, Result};
use crate::value::{Value, encode};

pub const VENDOR_ID: u16 = 0x0E41;

/// Known product ids of the family (the POD Go autodetects on the vendor
/// interface, this table only improves the display name).
pub fn product_name(pid: u16) -> &'static str {
    match pid {
        0x4247 => "POD Go",
        0x4246 => "HX Stomp",
        0x4253 => "HX Stomp XL",
        0x5055 => "HX Stomp (alt)",
        _ => "Line 6 / POD Go (unknown)",
    }
}

pub const SRC: u16 = 0x1001;
pub const DST: u16 = 0x03EF;

pub const HANDSHAKE: &[u8] = &[
    0x0c, 0x00, 0x00, 0x28, 0x01, 0x10, 0xef, 0x03, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01, 0x00, 0x21,
    0x00, 0x10, 0x00, 0x00,
];
pub const SESSION_OPEN_1: &[u8] = &[
    0x11, 0x00, 0x00, 0x18, 0x01, 0x10, 0xef, 0x03, 0x00, 0x02, 0x00, 0x04, 0x00, 0x10, 0x00, 0x00,
    0x01, 0x00, 0x02, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
];
pub const SESSION_CHUNK_1: &[u8] = &[
    0x08, 0x00, 0x00, 0x18, 0x01, 0x10, 0xef, 0x03, 0x00, 0x03, 0x00, 0x08, 0x09, 0x10, 0x00, 0x00,
];
pub const SESSION_OPEN_2: &[u8] = &[
    0x1a, 0x00, 0x00, 0x18, 0x01, 0x10, 0xef, 0x03, 0x00, 0x04, 0x00, 0x04, 0x09, 0x10, 0x00, 0x00,
    0x01, 0x00, 0x02, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x83, 0x66, 0xcd, 0x03, 0xe8, 0x64, 0xcc, 0xfe,
    0x65, 0x80, 0x00, 0x00,
];
pub const SESSION_CHUNK_2: &[u8] = &[
    0x08, 0x00, 0x00, 0x18, 0x01, 0x10, 0xef, 0x03, 0x00, 0x05, 0x00, 0x08, 0x1a, 0x10, 0x00, 0x00,
];

pub const HANDSHAKE_SEQUENCE: [&[u8]; 5] = [
    HANDSHAKE,
    SESSION_OPEN_1,
    SESSION_CHUNK_1,
    SESSION_OPEN_2,
    SESSION_CHUNK_2,
];
pub const FIRST_APP_SEQ: u8 = 0x06;

pub const OPEN_PRESETS: &[u8] = &[
    0x19, 0x00, 0x00, 0x18, 0x01, 0x10, 0xef, 0x03, 0x00, 0x06, 0x00, 0x04, 0x1a, 0x10, 0x00, 0x00,
    0x01, 0x00, 0x02, 0x00, 0x09, 0x00, 0x00, 0x00, 0x83, 0x66, 0xcd, 0x03, 0xe9, 0x64, 0x00, 0x65,
    0xc0, 0x00, 0x00, 0x00,
];
pub const OPEN_STREAM: &[u8] = &[
    0x1d, 0x00, 0x00, 0x18, 0x01, 0x10, 0xef, 0x03, 0x00, 0x07, 0x00, 0x0c, 0x38, 0x10, 0x00, 0x00,
    0x01, 0x00, 0x02, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x83, 0x66, 0xcd, 0x03, 0xea, 0x64, 0x01, 0x65,
    0x82, 0x6b, 0x00, 0x65, 0x02, 0x00, 0x00, 0x00,
];
pub const OPEN_STREAM_SETLIST_BYTE: usize = 34;

pub fn build_open_stream(setlist: u8) -> Vec<u8> {
    let mut pkt = OPEN_STREAM.to_vec();
    pkt[OPEN_STREAM_SETLIST_BYTE] = setlist;
    pkt
}

pub const CHUNK_FIRST_SEQ: u8 = 0x08;
pub const CHUNK_FIRST_OFFSET: u32 = 0x0000_1000;
pub const CHUNK_OFFSET_STEP: u32 = 0x0100;
pub const CHUNK_WINDOW: usize = CHUNK_OFFSET_STEP as usize;
pub const PRESET_COUNT: usize = 128;
pub const MAX_CHUNKS: usize = 64;
pub const RESPONSE_HEADER_LEN: usize = 16;
pub const FIRST_DATA_HEADER_LEN: usize = 24;
pub const PRESET_NAME_KEY: u16 = 109;

pub fn build_chunk_request(seq: u8, offset: u32) -> Vec<u8> {
    let o = offset.to_le_bytes();
    vec![
        0x08, 0x00, 0x00, 0x18, 0x01, 0x10, 0xEF, 0x03, 0x00, seq, 0x00, 0x08, o[0], o[1], o[2],
        o[3],
    ]
}

pub fn next_seq(seq: u8) -> u8 {
    seq.wrapping_add(1)
}

pub fn build_vendor_open(template: &[u8], payload: &Value, seq: u8) -> Result<Vec<u8>> {
    let body = encode(payload);
    if 16 + body.len() > 0xFF {
        return Err(Error::Invalid(format!(
            "payload too long for byte 0: {} B",
            body.len()
        )));
    }
    let mut pkt = template[..16].to_vec();
    pkt[0] = (16 + body.len()) as u8;
    pkt[9] = seq;
    pkt.extend_from_slice(&[0x01, 0x00, 0x02, 0x00]);
    pkt.extend_from_slice(&(body.len() as u16).to_le_bytes());
    pkt.extend_from_slice(&[0x00, 0x00]);
    pkt.extend_from_slice(&body);
    while !pkt.len().is_multiple_of(4) {
        pkt.push(0);
    }
    Ok(pkt)
}

pub fn decode_open_body(payload: &[u8]) -> Option<Value> {
    if payload.len() < 24 {
        return None;
    }
    let sub = &payload[16..18];
    if sub != [0x01, 0x00] && sub != [0x00, 0x00] {
        return None;
    }
    let body_len = u16::from_le_bytes([payload[20], payload[21]]) as usize;
    let end = 24 + body_len;
    if payload.len() < end {
        return None;
    }
    crate::value::decode_all(&payload[24..end]).ok()
}

// --- write channel --------------------------------------------------------

pub const WRITE_SRC: u16 = 0x1080;
pub const WRITE_DST: u16 = 0x03ED;
pub const WRITE_SUBHEADER: &[u8] = &[0x01, 0x00, 0x06, 0x00];
pub const WRITE_DEFAULT_CURSOR: u32 = 0x0000_203F;
pub const WRITE_FRAME_MAX: usize = 512;
pub const WRITE_FRAMED_SUBHEADERS: [&[u8]; 2] =
    [&[0x00, 0x00, 0x06, 0x00], &[0x01, 0x00, 0x06, 0x00]];

pub fn build_vendor_write(payload: &Value, seq: u8, cmd: u8, cursor: u32) -> Result<Vec<u8>> {
    let body = encode(payload);
    if 16 + body.len() > 0xFF {
        return Err(Error::Invalid(format!(
            "payload too long: {} B",
            body.len()
        )));
    }
    let mut pkt = vec![0u8; 16];
    pkt[0] = (16 + body.len()) as u8;
    pkt[3] = 0x18;
    pkt[4..6].copy_from_slice(&WRITE_SRC.to_le_bytes());
    pkt[6..8].copy_from_slice(&WRITE_DST.to_le_bytes());
    pkt[9] = seq;
    pkt[11] = cmd;
    pkt[12..16].copy_from_slice(&cursor.to_le_bytes());
    pkt.extend_from_slice(WRITE_SUBHEADER);
    pkt.extend_from_slice(&(body.len() as u16).to_le_bytes());
    pkt.extend_from_slice(&[0x00, 0x00]);
    pkt.extend_from_slice(&body);
    while !pkt.len().is_multiple_of(4) {
        pkt.push(0);
    }
    Ok(pkt)
}

fn write_frame_header(seq: u8, cursor: u32, data_len: usize, cmd: u8) -> Vec<u8> {
    let mut pkt = vec![0u8; 16];
    pkt[0..2].copy_from_slice(&((8 + data_len) as u16).to_le_bytes());
    pkt[3] = 0x18;
    pkt[4..6].copy_from_slice(&WRITE_SRC.to_le_bytes());
    pkt[6..8].copy_from_slice(&WRITE_DST.to_le_bytes());
    pkt[9] = seq;
    pkt[11] = cmd;
    pkt[12..16].copy_from_slice(&cursor.to_le_bytes());
    pkt
}

pub fn build_vendor_write_chunked(
    payload: &Value,
    mut seq: u8,
    cursor: u32,
    cmd: u8,
) -> Vec<Vec<u8>> {
    let body = encode(payload);
    let total = body.len();
    let mut frames = Vec::new();
    let mut pos = 0;
    let mut first = true;
    while first || pos < total {
        let prefix_len = if first { WRITE_SUBHEADER.len() + 4 } else { 0 };
        let room = WRITE_FRAME_MAX - 16 - prefix_len;
        let end = (pos + room).min(total);
        let mut data = Vec::with_capacity(prefix_len + end - pos + 3);
        if first {
            data.extend_from_slice(WRITE_SUBHEADER);
            data.extend_from_slice(&(total as u32).to_le_bytes());
        }
        data.extend_from_slice(&body[pos..end]);
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let mut frame = write_frame_header(seq, cursor, data.len(), cmd);
        frame.extend_from_slice(&data);
        frames.push(frame);
        pos = end;
        seq = seq.wrapping_add(1);
        first = false;
    }
    frames
}

pub fn build_write_chunk(seq: u8, cursor: u32) -> Vec<u8> {
    let o = cursor.to_le_bytes();
    vec![
        0x08,
        0x00,
        0x00,
        0x18,
        WRITE_SRC as u8,
        (WRITE_SRC >> 8) as u8,
        WRITE_DST as u8,
        (WRITE_DST >> 8) as u8,
        0x00,
        seq,
        0x00,
        0x08,
        o[0],
        o[1],
        o[2],
        o[3],
    ]
}

pub fn write_cursor_advance(resp: &[u8]) -> u32 {
    if resp.len() <= 16 {
        return 0;
    }
    let sub = &resp[16..20];
    if WRITE_FRAMED_SUBHEADERS.contains(&sub) {
        return 8 + u16::from_le_bytes([resp[20], resp[21]]) as u32;
    }
    (resp.len() - 16) as u32
}

// --- event channel --------------------------------------------------------

pub const EVENT_SRC: u16 = 0x1002;
pub const EVENT_DST: u16 = 0x03F0;
pub const EVENT_HANDSHAKE: &[u8] = &[
    0x0c, 0x00, 0x00, 0x28, 0x02, 0x10, 0xf0, 0x03, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01, 0x00, 0x21,
    0x00, 0x10, 0x00, 0x00,
];
pub const EVENT_OPEN: &[u8] = &[
    0x11, 0x00, 0x00, 0x18, 0x02, 0x10, 0xf0, 0x03, 0x00, 0x02, 0x00, 0x04, 0x00, 0x10, 0x00, 0x00,
    0x01, 0x00, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
];
pub const EVENT_CHUNK: &[u8] = &[
    0x08, 0x00, 0x00, 0x18, 0x02, 0x10, 0xf0, 0x03, 0x00, 0x03, 0x00, 0x08, 0x09, 0x10, 0x00, 0x00,
];

pub fn event_rest_cursor() -> u32 {
    u32::from_le_bytes([
        EVENT_CHUNK[12],
        EVENT_CHUNK[13],
        EVENT_CHUNK[14],
        EVENT_CHUNK[15],
    ])
}

pub fn build_event_poll(seq: u8, cursor: u32) -> Vec<u8> {
    let o = cursor.to_le_bytes();
    vec![
        0x08,
        0x00,
        0x00,
        0x18,
        EVENT_SRC as u8,
        (EVENT_SRC >> 8) as u8,
        EVENT_DST as u8,
        (EVENT_DST >> 8) as u8,
        0x00,
        seq,
        0x00,
        0x10,
        o[0],
        o[1],
        o[2],
        o[3],
    ]
}

pub fn build_event_ack(seq: u8, cursor: u32) -> Vec<u8> {
    let o = cursor.to_le_bytes();
    vec![
        0x08,
        0x00,
        0x00,
        0x18,
        EVENT_SRC as u8,
        (EVENT_SRC >> 8) as u8,
        EVENT_DST as u8,
        (EVENT_DST >> 8) as u8,
        0x00,
        seq,
        0x00,
        0x08,
        o[0],
        o[1],
        o[2],
        o[3],
    ]
}

pub fn event_cursor_advance(resp: &[u8]) -> u32 {
    if resp.len() <= 16 {
        0
    } else {
        8 + u16::from_le_bytes([resp[20], resp[21]]) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_request_matches_capture() {
        assert_eq!(
            build_chunk_request(0x08, 0x1000),
            vec![
                0x08, 0, 0, 0x18, 0x01, 0x10, 0xef, 0x03, 0, 0x08, 0, 0x08, 0, 0x10, 0, 0
            ]
        );
    }

    #[test]
    fn setlist_byte_is_parameterized() {
        assert_eq!(OPEN_STREAM[OPEN_STREAM_SETLIST_BYTE], 0x00);
        assert_eq!(build_open_stream(1)[OPEN_STREAM_SETLIST_BYTE], 0x01);
    }

    #[test]
    fn write_payload_encodes_as_f32() {
        let payload = Value::Map(vec![
            (Value::UInt(102), Value::UInt(1000)),
            (Value::UInt(119), Value::F32(0.5)),
        ]);
        let pkt = build_vendor_write(&payload, 6, 0x04, WRITE_DEFAULT_CURSOR).unwrap();
        // 0xca f32 marker inside the body.
        assert!(
            pkt.windows(5)
                .any(|w| w[0] == 0xca && w[1..5] == 0.5f32.to_bits().to_be_bytes())
        );
    }
}
