//! Minimal MessagePack value and codec.
//!
//! The pedal speaks the classic "raw" MessagePack dialect: strings are bytes,
//! and every float on the wire is an f32. `rmpv` decodes str32 payloads as
//! UTF-8 and re-encodes floats as f64, so this codec exists to keep both
//! properties exact (the l6-helix offset table depends on the encoded size).

use crate::error::{Error, Result};
use std::fmt;

#[derive(Clone, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    UInt(u64),
    Int(i64),
    F32(f32),
    F64(f64),
    Str(Vec<u8>),
    Bin(Vec<u8>),
    Array(Vec<Value>),
    Map(Vec<(Value, Value)>),
    Ext(i8, Vec<u8>),
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Str(s) => write!(f, "Str({:?})", String::from_utf8_lossy(s)),
            other => {
                // Reuse the derived-like shape without the noisy byte vectors.
                match other {
                    Value::Nil => write!(f, "Nil"),
                    Value::Bool(b) => write!(f, "Bool({b})"),
                    Value::UInt(n) => write!(f, "UInt({n})"),
                    Value::Int(n) => write!(f, "Int({n})"),
                    Value::F32(x) => write!(f, "F32({x})"),
                    Value::F64(x) => write!(f, "F64({x})"),
                    Value::Bin(b) => write!(f, "Bin({} bytes)", b.len()),
                    Value::Array(a) => write!(f, "Array({} items)", a.len()),
                    Value::Map(m) => write!(f, "Map({} entries)", m.len()),
                    Value::Ext(t, b) => write!(f, "Ext({t}, {} bytes)", b.len()),
                    Value::Str(_) => unreachable!(),
                }
            }
        }
    }
}

impl Value {
    pub fn string(s: &str) -> Self {
        Value::Str(s.as_bytes().to_vec())
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Str(b) | Value::Bin(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<String> {
        self.as_bytes().map(text)
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            Value::UInt(n) => i64::try_from(*n).ok(),
            Value::F32(x) => Some(*x as i64),
            Value::F64(x) => Some(*x as i64),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::UInt(n) => Some(*n),
            Value::Int(n) => u64::try_from(*n).ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::F32(x) => Some(*x as f64),
            Value::F64(x) => Some(*x),
            Value::Int(n) => Some(*n as f64),
            Value::UInt(n) => Some(*n as f64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Int(n) => Some(*n != 0),
            Value::UInt(n) => Some(*n != 0),
            _ => None,
        }
    }

    pub fn get(&self, key: i64) -> Option<&Value> {
        let Value::Map(entries) = self else {
            return None;
        };
        entries
            .iter()
            .find_map(|(k, v)| if key_eq(k, key) { Some(v) } else { None })
    }

    pub fn get_mut(&mut self, key: i64) -> Option<&mut Value> {
        let Value::Map(entries) = self else {
            return None;
        };
        entries
            .iter_mut()
            .find_map(|(k, v)| if key_eq(k, key) { Some(v) } else { None })
    }

    pub fn get_or_insert_map(&mut self, key: i64) -> Result<&mut Value> {
        if !matches!(self, Value::Map(_)) {
            *self = Value::Map(Vec::new());
        }
        let Value::Map(entries) = self else {
            unreachable!()
        };
        let pos = entries.iter().position(|(k, _)| key_eq(k, key));
        let pos = match pos {
            Some(p) => p,
            None => {
                entries.push((Value::Int(key), Value::Map(Vec::new())));
                entries.len() - 1
            }
        };
        Ok(&mut entries[pos].1)
    }

    pub fn set(&mut self, key: i64, value: Value) {
        if !matches!(self, Value::Map(_)) {
            *self = Value::Map(Vec::new());
        }
        let Value::Map(entries) = self else {
            unreachable!()
        };
        if let Some((_, v)) = entries.iter_mut().find(|(k, _)| key_eq(k, key)) {
            *v = value;
        } else {
            entries.push((Value::Int(key), value));
        }
    }

    pub fn array(&self) -> &[Value] {
        match self {
            Value::Array(a) => a,
            _ => &[],
        }
    }

    pub fn array_mut(&mut self) -> Option<&mut Vec<Value>> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn map(&self) -> &[(Value, Value)] {
        match self {
            Value::Map(m) => m,
            _ => &[],
        }
    }

    pub fn is_nil(&self) -> bool {
        matches!(self, Value::Nil)
    }
}

fn key_eq(key: &Value, wanted: i64) -> bool {
    match key {
        Value::Int(n) => *n == wanted,
        Value::UInt(n) => *n == wanted as u64,
        _ => false,
    }
}

/// Normalize a device string: bytes -> lossy UTF-8, trim NULs and spaces.
pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\0')
        .trim()
        .to_string()
}

// --- decode ---------------------------------------------------------------

pub fn decode(bytes: &[u8]) -> Result<(Value, usize)> {
    let mut d = Decoder { buf: bytes, pos: 0 };
    let v = d.value()?;
    Ok((v, d.pos))
}

pub fn decode_all(bytes: &[u8]) -> Result<Value> {
    let (v, used) = decode(bytes)?;
    if used != bytes.len() {
        return Err(Error::MsgPack(format!(
            "trailing {} bytes after value",
            bytes.len() - used
        )));
    }
    Ok(v)
}

struct Decoder<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| Error::MsgPack("length overflow".into()))?;
        if end > self.buf.len() {
            return Err(Error::MsgPack("truncated value".into()));
        }
        let out = &self.buf[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn be(&mut self, n: usize) -> Result<u64> {
        let b = self.take(n)?;
        let mut v = 0u64;
        for byte in b {
            v = (v << 8) | *byte as u64;
        }
        Ok(v)
    }

    fn bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        Ok(self.take(n)?.to_vec())
    }

    fn value(&mut self) -> Result<Value> {
        let b = self.u8()?;
        Ok(match b {
            0x00..=0x7f => Value::UInt(b as u64),
            0x80..=0x8f => self.map((b & 0x0f) as usize)?,
            0x90..=0x9f => self.array((b & 0x0f) as usize)?,
            0xa0..=0xbf => Value::Str(self.bytes((b & 0x1f) as usize)?),
            0xc0 => Value::Nil,
            0xc1 => return Err(Error::MsgPack("reserved type 0xc1".into())),
            0xc2 => Value::Bool(false),
            0xc3 => Value::Bool(true),
            0xc4 => {
                let n = self.u8()? as usize;
                Value::Bin(self.bytes(n)?)
            }
            0xc5 => {
                let n = self.be(2)? as usize;
                Value::Bin(self.bytes(n)?)
            }
            0xc6 => {
                let n = self.be(4)? as usize;
                Value::Bin(self.bytes(n)?)
            }
            0xc7 => {
                let n = self.u8()? as usize;
                let t = self.u8()? as i8;
                Value::Ext(t, self.bytes(n)?)
            }
            0xc8 => {
                let n = self.be(2)? as usize;
                let t = self.u8()? as i8;
                Value::Ext(t, self.bytes(n)?)
            }
            0xc9 => {
                let n = self.be(4)? as usize;
                let t = self.u8()? as i8;
                Value::Ext(t, self.bytes(n)?)
            }
            0xca => Value::F32(f32::from_bits(self.be(4)? as u32)),
            0xcb => Value::F64(f64::from_bits(self.be(8)?)),
            0xcc => Value::UInt(self.be(1)?),
            0xcd => Value::UInt(self.be(2)?),
            0xce => Value::UInt(self.be(4)?),
            0xcf => Value::UInt(self.be(8)?),
            0xd0 => Value::Int(self.be(1)? as i8 as i64),
            0xd1 => Value::Int(self.be(2)? as i16 as i64),
            0xd2 => Value::Int(self.be(4)? as i32 as i64),
            0xd3 => Value::Int(self.be(8)? as i64),
            0xd4 => {
                let t = self.u8()? as i8;
                Value::Ext(t, self.bytes(1)?)
            }
            0xd5 => {
                let t = self.u8()? as i8;
                Value::Ext(t, self.bytes(2)?)
            }
            0xd6 => {
                let t = self.u8()? as i8;
                Value::Ext(t, self.bytes(4)?)
            }
            0xd7 => {
                let t = self.u8()? as i8;
                Value::Ext(t, self.bytes(8)?)
            }
            0xd8 => {
                let t = self.u8()? as i8;
                Value::Ext(t, self.bytes(16)?)
            }
            0xd9 => {
                let n = self.u8()? as usize;
                Value::Str(self.bytes(n)?)
            }
            0xda => {
                let n = self.be(2)? as usize;
                Value::Str(self.bytes(n)?)
            }
            0xdb => {
                let n = self.be(4)? as usize;
                Value::Str(self.bytes(n)?)
            }
            0xdc => {
                let n = self.be(2)? as usize;
                self.array(n)?
            }
            0xdd => {
                let n = self.be(4)? as usize;
                self.array(n)?
            }
            0xde => {
                let n = self.be(2)? as usize;
                self.map(n)?
            }
            0xdf => {
                let n = self.be(4)? as usize;
                self.map(n)?
            }
            0xe0..=0xff => Value::Int(b as i8 as i64),
        })
    }

    fn array(&mut self, n: usize) -> Result<Value> {
        let mut out = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            out.push(self.value()?);
        }
        Ok(Value::Array(out))
    }

    fn map(&mut self, n: usize) -> Result<Value> {
        let mut out = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            let k = self.value()?;
            let v = self.value()?;
            out.push((k, v));
        }
        Ok(Value::Map(out))
    }
}

// --- encode ---------------------------------------------------------------

pub fn encode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_value(value, &mut out);
    out
}

pub fn write_value(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Nil => out.push(0xc0),
        Value::Bool(false) => out.push(0xc2),
        Value::Bool(true) => out.push(0xc3),
        Value::UInt(n) => write_uint(*n, out),
        Value::Int(n) => write_int(*n, out),
        Value::F32(x) => {
            out.push(0xca);
            out.extend_from_slice(&x.to_bits().to_be_bytes());
        }
        Value::F64(x) => {
            out.push(0xcb);
            out.extend_from_slice(&x.to_bits().to_be_bytes());
        }
        Value::Str(b) => {
            write_str_header(b.len(), out);
            out.extend_from_slice(b);
        }
        Value::Bin(b) => {
            write_len_header(b.len(), 0xc4, 0xc5, 0xc6, out);
            out.extend_from_slice(b);
        }
        Value::Array(a) => {
            write_len_header(a.len(), 0x90, 0xdc, 0xdd, out);
            for v in a {
                write_value(v, out);
            }
        }
        Value::Map(m) => {
            write_len_header(m.len(), 0x80, 0xde, 0xdf, out);
            for (k, v) in m {
                write_value(k, out);
                write_value(v, out);
            }
        }
        Value::Ext(t, b) => {
            let n = b.len();
            match n {
                1 => out.push(0xd4),
                2 => out.push(0xd5),
                4 => out.push(0xd6),
                8 => out.push(0xd7),
                16 => out.push(0xd8),
                _ if n <= u8::MAX as usize => {
                    out.push(0xc7);
                    out.push(n as u8);
                }
                _ if n <= u16::MAX as usize => {
                    out.push(0xc8);
                    out.extend_from_slice(&(n as u16).to_be_bytes());
                }
                _ => {
                    out.push(0xc9);
                    out.extend_from_slice(&(n as u32).to_be_bytes());
                }
            }
            out.push(*t as u8);
            out.extend_from_slice(b);
        }
    }
}

fn write_uint(n: u64, out: &mut Vec<u8>) {
    if n <= 0x7f {
        out.push(n as u8);
    } else if n <= u8::MAX as u64 {
        out.push(0xcc);
        out.push(n as u8);
    } else if n <= u16::MAX as u64 {
        out.push(0xcd);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n <= u32::MAX as u64 {
        out.push(0xce);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        out.push(0xcf);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

fn write_int(n: i64, out: &mut Vec<u8>) {
    if n >= 0 {
        write_uint(n as u64, out);
    } else if n >= -32 {
        out.push(n as i8 as u8);
    } else if n >= i8::MIN as i64 {
        out.push(0xd0);
        out.push(n as i8 as u8);
    } else if n >= i16::MIN as i64 {
        out.push(0xd1);
        out.extend_from_slice(&(n as i16).to_be_bytes());
    } else if n >= i32::MIN as i64 {
        out.push(0xd2);
        out.extend_from_slice(&(n as i32).to_be_bytes());
    } else {
        out.push(0xd3);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

fn write_str_header(n: usize, out: &mut Vec<u8>) {
    if n <= 31 {
        out.push(0xa0 | n as u8);
    } else if n <= u16::MAX as usize {
        out.push(0xda);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(0xdb);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    }
}

/// `fix` is the low-nibble header (or unused for bin), `n16`/`n32` the
/// type bytes for the 16/32-bit length variants.
fn write_len_header(n: usize, fix: u8, n16: u8, n32: u8, out: &mut Vec<u8>) {
    let use_fix = fix != 0xc4 && n <= 15;
    if use_fix {
        out.push(fix | n as u8);
    } else if n <= u8::MAX as usize && fix == 0xc4 {
        out.push(0xc4);
        out.push(n as u8);
    } else if n <= u16::MAX as usize {
        out.push(n16);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(n32);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_roundtrip_as_f32() {
        let v = Value::Array(vec![Value::F32(0.1), Value::Int(-1), Value::string("hi")]);
        let enc = encode(&v);
        assert_eq!(&enc[..1], &[0x93]);
        assert_eq!(&enc[1..6], &[0xca, 0x3d, 0xcc, 0xcc, 0xcd]);
        assert_eq!(decode_all(&enc).unwrap(), v);
    }

    #[test]
    fn map_helpers_preserve_order() {
        let mut m = Value::Map(Vec::new());
        m.set(1, Value::UInt(2));
        assert_eq!(m.get(1).unwrap().as_u64(), Some(2));
        m.set(1, Value::UInt(3));
        assert_eq!(m.get(1).unwrap().as_u64(), Some(3));
        assert_eq!(m.map().len(), 1);
    }
}
