//! Minimal WAV reader/writer for impulse responses.
//!
//! Reads mono or multichannel PCM (8/16/24/32-bit) and IEEE float (32/64),
//! averaging channels down to mono. Writes 32-bit float mono, the natural
//! interchange for 48 kHz impulse responses.

use crate::error::{Error, Result};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Wav {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    bytes
        .get(at..at + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}

pub fn decode_wav(bytes: &[u8]) -> Result<Wav> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(Error::Invalid("not a RIFF/WAVE file".into()));
    }
    let mut pos = 12;
    let mut format: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32_at(bytes, pos + 4).unwrap_or(0) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err(Error::Invalid("short WAV fmt chunk".into()));
            }
            let audio_format = u16_at(body, 0).unwrap_or(0);
            let channels = u16_at(body, 2).unwrap_or(0);
            let sample_rate = u32_at(body, 4).unwrap_or(0);
            let bits = u16_at(body, 14).unwrap_or(0);
            format = Some((audio_format, channels, sample_rate, bits));
        } else if id == b"data" {
            data = Some(body);
        }
        pos = body_start.saturating_add(size).saturating_add(size & 1);
    }
    let (audio_format, channels, sample_rate, bits) =
        format.ok_or_else(|| Error::Invalid("WAV missing fmt chunk".into()))?;
    let data = data.ok_or_else(|| Error::Invalid("WAV missing data chunk".into()))?;
    if channels == 0 || sample_rate == 0 {
        return Err(Error::Invalid(
            "WAV has zero channels or sample rate".into(),
        ));
    }
    let channels = channels as usize;
    let frame_bytes = channels * usize::from(bits / 8);
    if frame_bytes == 0 {
        return Err(Error::Invalid("WAV has zero frame size".into()));
    }
    let frames = data.len() / frame_bytes;
    let mut samples = Vec::with_capacity(frames);
    for frame in data.chunks_exact(frame_bytes) {
        let mut sum = 0.0f32;
        for channel in 0..channels {
            let sample = &frame[channel * (bits as usize / 8)..(channel + 1) * (bits as usize / 8)];
            let value = match (audio_format, bits) {
                (1, 8) => (f32::from(sample[0]) - 128.0) / 128.0,
                (1, 16) => f32::from(i16::from_le_bytes(sample.try_into().unwrap())) / 32768.0,
                (1, 24) => {
                    let raw = i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) >> 8;
                    raw as f32 / 8_388_608.0
                }
                (1, 32) => i32::from_le_bytes(sample.try_into().unwrap()) as f32 / 2_147_483_648.0,
                (3, 32) => f32::from_le_bytes(sample.try_into().unwrap()),
                (3, 64) => f64::from_le_bytes(sample.try_into().unwrap()) as f32,
                (fmt, bits) => {
                    return Err(Error::Invalid(format!(
                        "unsupported WAV format {fmt} with {bits} bits"
                    )));
                }
            };
            sum += value;
        }
        samples.push(sum / channels as f32);
    }
    Ok(Wav {
        sample_rate,
        channels: channels as u16,
        samples,
    })
}

pub fn read_wav(path: &Path) -> Result<Wav> {
    let bytes = std::fs::read(path).map_err(Error::Io)?;
    decode_wav(&bytes)
}

pub fn encode_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = samples.len() * 4;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

pub fn write_wav(path: &Path, samples: &[f32], sample_rate: u32) -> Result<()> {
    let bytes = encode_wav(samples, sample_rate);
    std::fs::write(path, bytes).map_err(Error::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_mono_roundtrips() {
        let samples = [0.0, 0.25, -0.5, 1.0];
        let bytes = encode_wav(&samples, 48_000);
        let wav = decode_wav(&bytes).unwrap();
        assert_eq!(wav.sample_rate, 48_000);
        assert_eq!(wav.channels, 1);
        assert_eq!(wav.samples, samples);
    }

    #[test]
    fn pcm16_stereo_averages_channels() {
        let mut data = Vec::new();
        for (left, right) in [(32767i16, -32768i16), (16384, 16384)] {
            data.extend_from_slice(&left.to_le_bytes());
            data.extend_from_slice(&right.to_le_bytes());
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&44_100u32.to_le_bytes());
        bytes.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&data);
        let wav = decode_wav(&bytes).unwrap();
        assert_eq!(wav.sample_rate, 44_100);
        assert_eq!(wav.channels, 2);
        assert_eq!(wav.samples.len(), 2);
        assert!(wav.samples[0].abs() < 1e-4);
        assert!((wav.samples[1] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn rejects_non_wav() {
        assert!(decode_wav(b"not wav").is_err());
    }
}
