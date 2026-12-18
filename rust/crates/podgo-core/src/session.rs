//! Handshake and application sessions (read, write, event channels).

use crate::error::{Error, Result};
use crate::packets;
use crate::usb::Transport;
use std::time::Duration;

pub const MAX_INIT_ATTEMPTS: usize = 5;
pub const BACKOFF_BASE_MS: u64 = 300;
/// Short timeout for handshake packets: the pedal ignores the first
/// post-connection attempt, so fail fast and retry.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_millis(300);

pub struct Session {
    seq: u8,
    open: bool,
}

impl Session {
    pub fn new() -> Self {
        Self {
            seq: packets::FIRST_APP_SEQ,
            open: false,
        }
    }

    pub fn seq(&self) -> u8 {
        self.seq
    }

    /// Start the application command sequence again after a fresh handshake.
    pub fn reset_seq(&mut self) {
        self.seq = packets::FIRST_APP_SEQ;
    }

    pub fn advance_seq(&mut self) -> u8 {
        let current = self.seq;
        self.seq = packets::next_seq(self.seq);
        current
    }

    pub fn handshake(&mut self, transport: &mut dyn Transport) -> Result<()> {
        let mut last = String::new();
        for attempt in 0..MAX_INIT_ATTEMPTS {
            transport.drain();
            let mut ok = true;
            for pkt in packets::HANDSHAKE_SEQUENCE {
                if let Err(e) = transport.request(pkt, HANDSHAKE_TIMEOUT) {
                    last = e.to_string();
                    ok = false;
                    break;
                }
            }
            if ok {
                self.seq = packets::FIRST_APP_SEQ;
                self.open = true;
                log::info!("handshake completed (attempt {})", attempt + 1);
                return Ok(());
            }
            let wait = BACKOFF_BASE_MS * (1 << attempt);
            log::warn!(
                "handshake attempt {} failed ({}); retry in {} ms",
                attempt + 1,
                last,
                wait
            );
            std::thread::sleep(Duration::from_millis(wait));
        }
        Err(Error::Handshake(MAX_INIT_ATTEMPTS, last))
    }

    pub fn is_open(&self) -> bool {
        self.open
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

pub struct WriteSession {
    seq: u8,
    open: bool,
    cursor: u32,
}

impl WriteSession {
    pub const WRITE_HANDSHAKE: &[u8] = &[
        0x0c, 0x00, 0x00, 0x28, 0x80, 0x10, 0xed, 0x03, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01, 0x00,
        0x21, 0x00, 0x10, 0x00, 0x00,
    ];
    pub const WRITE_OPEN_1: &[u8] = &[
        0x11, 0x00, 0x00, 0x18, 0x80, 0x10, 0xed, 0x03, 0x00, 0x02, 0x00, 0x04, 0x00, 0x10, 0x00,
        0x00, 0x01, 0x00, 0x06, 0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00,
    ];
    pub const WRITE_CHUNK_1: &[u8] = &[
        0x08, 0x00, 0x00, 0x18, 0x80, 0x10, 0xed, 0x03, 0x00, 0x03, 0x00, 0x08, 0x09, 0x10, 0x00,
        0x00,
    ];
    pub const WRITE_OPEN_2: &[u8] = &[
        0x19, 0x00, 0x00, 0x18, 0x80, 0x10, 0xed, 0x03, 0x00, 0x04, 0x00, 0x04, 0x09, 0x10, 0x00,
        0x00, 0x01, 0x00, 0x06, 0x00, 0x09, 0x00, 0x00, 0x00, 0x83, 0x66, 0xcd, 0x03, 0xe8, 0x64,
        0x4c, 0x65, 0x80, 0x00, 0x00, 0x00,
    ];
    const WRITE_DRAIN: Duration = Duration::from_millis(250);
    const WRITE_CHUNK_DRAIN: Duration = Duration::from_millis(80);

    pub fn new() -> Self {
        Self {
            seq: 0,
            open: false,
            cursor: 0,
        }
    }

    pub fn seq(&self) -> u8 {
        self.seq
    }

    pub fn cursor(&self) -> u32 {
        self.cursor
    }

    pub fn advance_seq(&mut self) -> u8 {
        let current = self.seq;
        self.seq = self.seq.wrapping_add(1);
        current
    }

    pub fn handshake(&mut self, transport: &mut dyn Transport) -> Result<()> {
        let open2_cursor = u32::from_le_bytes([
            Self::WRITE_OPEN_2[12],
            Self::WRITE_OPEN_2[13],
            Self::WRITE_OPEN_2[14],
            Self::WRITE_OPEN_2[15],
        ]);
        let mut last = String::new();
        for attempt in 0..MAX_INIT_ATTEMPTS {
            transport.drain();
            let mut resp = Vec::new();
            let mut ok = true;
            for pkt in [
                Self::WRITE_HANDSHAKE,
                Self::WRITE_OPEN_1,
                Self::WRITE_CHUNK_1,
                Self::WRITE_OPEN_2,
            ] {
                match transport.request(pkt, crate::usb::OP_TIMEOUT) {
                    Ok(r) => resp = r,
                    Err(e) => {
                        last = e.to_string();
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                self.seq = 0x05;
                self.cursor = open2_cursor + packets::write_cursor_advance(&resp);
                self.open = true;
                log::info!(
                    "write handshake completed (attempt {}); cursor={:#06x}",
                    attempt + 1,
                    self.cursor
                );
                return Ok(());
            }
            let wait = BACKOFF_BASE_MS * (1 << attempt);
            log::warn!(
                "write handshake attempt {} failed ({}); retry in {} ms",
                attempt + 1,
                last,
                wait
            );
            std::thread::sleep(Duration::from_millis(wait));
        }
        Err(Error::Handshake(MAX_INIT_ATTEMPTS, last))
    }

    fn drain_frames(&mut self, transport: &mut dyn Transport, timeout: Duration) -> Vec<u8> {
        let mut echo = Vec::new();
        loop {
            match transport.read(timeout) {
                Ok(resp) => {
                    if resp.len() > 24
                        && packets::WRITE_FRAMED_SUBHEADERS
                            .iter()
                            .any(|s| *s == &resp[16..20])
                    {
                        echo = resp;
                    }
                }
                Err(_) => break,
            }
        }
        echo
    }

    pub fn send_write(
        &mut self,
        transport: &mut dyn Transport,
        payload: &crate::value::Value,
        cmd: u8,
    ) -> Result<Vec<u8>> {
        let seq = self.advance_seq();
        let pkt = packets::build_vendor_write(payload, seq, cmd, self.cursor)?;
        transport.write(&pkt, crate::usb::OP_TIMEOUT)?;
        self.cursor += 8 + u16::from_le_bytes([pkt[20], pkt[21]]) as u32;
        Ok(self.drain_frames(transport, Self::WRITE_DRAIN))
    }

    pub fn send_write_chunked(
        &mut self,
        transport: &mut dyn Transport,
        payload: &crate::value::Value,
        cmd: u8,
    ) -> Result<Vec<u8>> {
        let body_len = crate::value::encode(payload).len();
        let frames = packets::build_vendor_write_chunked(payload, self.seq, self.cursor, cmd);
        self.seq = self.seq.wrapping_add(frames.len() as u8);
        let mut echo = Vec::new();
        for frame in &frames {
            transport.write(frame, crate::usb::OP_TIMEOUT)?;
            let e = self.drain_frames(transport, Self::WRITE_CHUNK_DRAIN);
            if !e.is_empty() {
                echo = e;
            }
        }
        self.cursor += 8 + body_len as u32;
        Ok(echo)
    }

    pub fn is_open(&self) -> bool {
        self.open
    }
}

impl Default for WriteSession {
    fn default() -> Self {
        Self::new()
    }
}

pub struct EventSession {
    seq: u8,
    cursor: u32,
    open: bool,
}

impl EventSession {
    pub const POLL_TIMEOUT: Duration = Duration::from_millis(200);

    pub fn new() -> Self {
        Self {
            seq: 0,
            cursor: packets::event_rest_cursor(),
            open: false,
        }
    }

    pub fn cursor(&self) -> u32 {
        self.cursor
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn advance_seq(&mut self) -> u8 {
        let current = self.seq;
        self.seq = self.seq.wrapping_add(1);
        current
    }

    pub fn handshake(&mut self, transport: &mut dyn Transport) -> Result<()> {
        let mut last = String::new();
        for attempt in 0..MAX_INIT_ATTEMPTS {
            transport.drain();
            let mut ok = true;
            for pkt in [
                packets::EVENT_HANDSHAKE,
                packets::EVENT_OPEN,
                packets::EVENT_CHUNK,
            ] {
                if let Err(e) = transport.request(pkt, crate::usb::OP_TIMEOUT) {
                    last = e.to_string();
                    ok = false;
                    break;
                }
            }
            if ok {
                self.seq = 0x04;
                self.cursor = packets::event_rest_cursor();
                self.open = true;
                log::info!("event channel opened; cursor={:#06x}", self.cursor);
                return Ok(());
            }
            let wait = BACKOFF_BASE_MS * (1 << attempt);
            log::warn!(
                "event handshake attempt {} failed ({}); retry in {} ms",
                attempt + 1,
                last,
                wait
            );
            std::thread::sleep(Duration::from_millis(wait));
        }
        Err(Error::Handshake(MAX_INIT_ATTEMPTS, last))
    }

    /// Poll the event channel and drain a burst of pending events.
    pub fn poll(&mut self, transport: &mut dyn Transport) -> Vec<Vec<u8>> {
        if !self.open {
            return Vec::new();
        }
        let seq = self.advance_seq();
        let poll = packets::build_event_poll(seq, self.cursor);
        let _ = transport.write(&poll, crate::usb::OP_TIMEOUT);
        let mut frames = Vec::new();
        loop {
            let resp = match transport.read(Self::POLL_TIMEOUT) {
                Ok(r) => r,
                Err(_) => break,
            };
            if resp.len() < 12 || resp[4..6] != [0xf0, 0x03] || resp[11] != 0x04 {
                break;
            }
            self.cursor += packets::event_cursor_advance(&resp);
            let ack = packets::build_event_ack(self.advance_seq(), self.cursor);
            let _ = transport.write(&ack, crate::usb::OP_TIMEOUT);
            frames.push(resp);
        }
        frames
    }
}

impl Default for EventSession {
    fn default() -> Self {
        Self::new()
    }
}
