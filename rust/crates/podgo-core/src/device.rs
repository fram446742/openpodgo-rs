//! High-level POD Go API: transport + sessions + preset operations.

use crate::error::{Error, Result};
use crate::l6helix::{self, Preset};
use crate::packets;
use crate::preset::{self, ActiveState, PresetEntry};
use crate::session::{EventSession, Session, WriteSession};
use crate::usb::{DeviceInfo, NusbTransport, Transport};
use crate::value::Value;

pub struct PodGo {
    info: DeviceInfo,
    transport: NusbTransport,
    session: Session,
    write: Option<WriteSession>,
    event: Option<EventSession>,
    tx: i64,
    read_since_write: bool,
}

impl PodGo {
    pub fn open() -> Result<Self> {
        Self::open_pid(0x4247)
    }

    pub fn open_pid(pid: u16) -> Result<Self> {
        let mut transport = NusbTransport::open_pid(pid)?;
        let info = transport
            .info()
            .cloned()
            .ok_or_else(|| Error::Transport("device info missing".into()))?;
        let mut session = Session::new();
        session.handshake(&mut transport)?;
        Ok(Self {
            info,
            transport,
            session,
            write: None,
            event: None,
            tx: 1000,
            read_since_write: false,
        })
    }

    pub fn info(&self) -> &DeviceInfo {
        &self.info
    }

    pub fn product_id(&self) -> u16 {
        self.info.product_id
    }

    pub fn is_connected(&self) -> bool {
        self.session.is_open()
    }

    fn tx_id(&mut self) -> i64 {
        self.tx += 1;
        self.tx
    }

    pub fn list_setlists(&mut self) -> Result<Vec<String>> {
        preset::read_setlists(&mut self.session, &mut self.transport)
    }

    pub fn list_presets(&mut self, setlist: u8) -> Result<Vec<PresetEntry>> {
        let stream = preset::stream_presets(&mut self.session, &mut self.transport, setlist)?;
        preset::parse_preset_list(&stream.raw)
    }

    pub fn active_state(&mut self) -> Result<ActiveState> {
        preset::read_active_state(&mut self.session, &mut self.transport)
    }

    pub fn active_preset(&mut self) -> Result<Preset> {
        preset::read_active_preset(&mut self.session, &mut self.transport)
    }

    pub fn active_preset_is_edited(&mut self) -> Result<bool> {
        // The object 14 checksum formula is still unconfirmed (see spec 06);
        // conservative False avoids a spurious edited marker.
        Ok(false)
    }

    /// Recall stored slot using MIDI CC32 (setlist) + Program Change.
    ///
    /// The vendor OPEN_PRESETS request with key 100 = 1 is ACKed by the
    /// device but does not switch the active preset; the reference app
    /// recalls through MIDI in its scanner and the pedal acts on it.
    pub fn change_preset(&mut self, setlist: i64, slot: i64) -> Result<bool> {
        let setlist = u8::try_from(setlist)
            .ok()
            .filter(|value| *value <= 127)
            .ok_or_else(|| Error::Invalid(format!("setlist {setlist} out of range")))?;
        let slot = u8::try_from(slot)
            .ok()
            .filter(|value| *value <= 127)
            .ok_or_else(|| Error::Invalid(format!("slot {slot} out of range")))?;
        let mut midi = crate::midi::MidiOut::new(None)?;
        midi.recall(setlist, slot)?;
        std::thread::sleep(std::time::Duration::from_millis(300));
        Ok(true)
    }

    pub fn open_event_channel(&mut self) -> Result<()> {
        let mut event = EventSession::new();
        event.handshake(&mut self.transport)?;
        self.event = Some(event);
        Ok(())
    }

    pub fn poll_event(&mut self) -> Vec<Vec<u8>> {
        match self.event.as_mut() {
            Some(event) => event.poll(&mut self.transport),
            None => Vec::new(),
        }
    }

    fn take_write(&mut self) -> Result<WriteSession> {
        if self.write.is_none() || self.read_since_write {
            let mut ws = WriteSession::new();
            ws.handshake(&mut self.transport)?;
            self.write = Some(ws);
            self.read_since_write = false;
        }
        Ok(self.write.take().expect("write session present"))
    }

    fn write_ok(resp: &[u8]) -> bool {
        packets::decode_open_body(resp).and_then(|b| b.get(103).and_then(Value::as_i64)) == Some(0)
    }

    fn chain_write_ok(resp: &[u8]) -> bool {
        matches!(
            packets::decode_open_body(resp).and_then(|b| b.get(103).and_then(Value::as_i64)),
            Some(0) | Some(1)
        )
    }

    pub fn set_snapshot(&mut self, idx: i64) -> Result<bool> {
        let payload = Value::Map(vec![
            (Value::Int(102), Value::Int(self.tx_id())),
            (Value::Int(100), Value::Int(88)),
            (
                Value::Int(101),
                Value::Map(vec![(Value::Int(92), Value::Int(idx))]),
            ),
        ]);
        let mut ws = self.take_write()?;
        let resp = ws.send_write(&mut self.transport, &payload, 0x04);
        self.write = Some(ws);
        Ok(Self::write_ok(&resp?))
    }

    pub fn set_param(&mut self, block_index: i64, param_idx: i64, value: f32) -> Result<bool> {
        self.set_param_value(block_index, param_idx, Value::F32(value))
    }

    /// Send a typed parameter value (float, integer selector or bool switch).
    pub fn set_param_value(
        &mut self,
        block_index: i64,
        param_idx: i64,
        value: Value,
    ) -> Result<bool> {
        for attempt in 0..2 {
            let payload = Value::Map(vec![
                (Value::Int(102), Value::Int(self.tx_id())),
                (Value::Int(100), Value::Int(30)),
                (
                    Value::Int(101),
                    Value::Map(vec![
                        (Value::Int(98), Value::Int(block_index)),
                        (Value::Int(29), Value::Bool(true)),
                        (Value::Int(26), Value::Int(0)),
                        (Value::Int(28), Value::Int(param_idx)),
                        (Value::Int(119), value.clone()),
                    ]),
                ),
            ]);
            let mut ws = self.take_write()?;
            let resp = ws.send_write(&mut self.transport, &payload, 0x04);
            self.write = Some(ws);
            let ok = match resp {
                Ok(r) => Self::write_ok(&r),
                Err(e) => {
                    log::warn!("set_param attempt {} failed: {e}", attempt + 1);
                    false
                }
            };
            if ok {
                return Ok(true);
            }
            self.read_since_write = true;
        }
        Ok(false)
    }

    pub fn set_model(
        &mut self,
        block_index: i64,
        wire_id: i64,
        no_snapshot_bypass: bool,
    ) -> Result<bool> {
        for attempt in 0..2 {
            let payload = Value::Map(vec![
                (Value::Int(102), Value::Int(self.tx_id())),
                (Value::Int(100), Value::Int(40)),
                (
                    Value::Int(101),
                    Value::Map(vec![
                        (Value::Int(98), Value::Int(block_index)),
                        (
                            Value::Int(100),
                            Value::Map(vec![
                                (Value::Int(23), Value::Bool(no_snapshot_bypass)),
                                (Value::Int(25), Value::Int(wire_id)),
                                (Value::Int(26), Value::Int(-1)),
                            ]),
                        ),
                    ]),
                ),
            ]);
            let mut ws = self.take_write()?;
            let resp = ws.send_write(&mut self.transport, &payload, 0x04);
            self.write = Some(ws);
            let ok = resp.map(|r| Self::write_ok(&r)).unwrap_or(false);
            if ok {
                return Ok(true);
            }
            log::warn!("set_model attempt {} failed", attempt + 1);
            self.read_since_write = true;
        }
        Ok(false)
    }

    pub fn write_chain_blob(&mut self, blob: &[u8], block_index: Option<i64>) -> Result<bool> {
        self.read_since_write = true;
        for attempt in 0..2 {
            let payload = Value::Map(vec![
                (Value::Int(102), Value::Int(self.tx_id())),
                (Value::Int(100), Value::Int(21)),
                (
                    Value::Int(101),
                    Value::Map(vec![(Value::Int(110), Value::Str(blob.to_vec()))]),
                ),
            ]);
            let mut ws = self.take_write()?;
            let resp = ws.send_write_chunked(&mut self.transport, &payload, 0x04);
            self.write = Some(ws);
            let ok = match resp {
                Ok(r) => Self::chain_write_ok(&r),
                Err(e) => {
                    log::warn!("write_chain_blob attempt {} failed: {e}", attempt + 1);
                    false
                }
            };
            if ok {
                self.apply_edit(block_index)?;
                return Ok(true);
            }
            self.read_since_write = true;
        }
        Ok(false)
    }

    pub fn save_preset(&mut self, setlist: i64, slot: i64, name: &str) -> Result<bool> {
        for attempt in 0..2 {
            let payload = Value::Map(vec![
                (Value::Int(102), Value::Int(self.tx_id())),
                (Value::Int(100), Value::Int(71)),
                (
                    Value::Int(101),
                    Value::Map(vec![
                        (Value::Int(107), Value::Int(setlist)),
                        (Value::Int(108), Value::Int(slot)),
                        (
                            Value::Int(109),
                            Value::Str(format!("{name}\0").into_bytes()),
                        ),
                    ]),
                ),
            ]);
            let mut ws = self.take_write()?;
            let resp = ws.send_write(&mut self.transport, &payload, 0x04);
            self.write = Some(ws);
            let ok = resp.map(|r| Self::write_ok(&r)).unwrap_or(false);
            if ok {
                return Ok(true);
            }
            log::warn!("save_preset attempt {} failed", attempt + 1);
            self.read_since_write = true;
        }
        Ok(false)
    }

    fn apply_edit(&mut self, block_index: Option<i64>) -> Result<()> {
        let mut ops: Vec<Value> = Vec::new();
        if let Some(block) = block_index {
            ops.push(Value::Map(vec![
                (Value::Int(102), Value::Int(self.tx_id())),
                (Value::Int(100), Value::Int(33)),
                (
                    Value::Int(101),
                    Value::Map(vec![(Value::Int(102), Value::Int(block))]),
                ),
            ]));
        }
        for op in [23, 22] {
            ops.push(Value::Map(vec![
                (Value::Int(102), Value::Int(self.tx_id())),
                (Value::Int(100), Value::Int(op)),
                (Value::Int(101), Value::Nil),
            ]));
        }
        for payload in ops {
            let mut ws = self.take_write()?;
            let _ = ws.send_write(&mut self.transport, &payload, 0x04);
            self.write = Some(ws);
        }
        Ok(())
    }

    /// Dump the active preset as an l6-helix blob (object 22).
    pub fn active_blob(&mut self) -> Result<Vec<u8>> {
        let buf = preset::read_object(
            &mut self.session,
            &mut self.transport,
            preset::OBJ_ACTIVE_PRESET,
            Value::Map(vec![
                (Value::Int(107), Value::UInt(0)),
                (Value::Int(101), Value::UInt(2)),
            ]),
        )?;
        l6helix::extract_blob(&buf)
    }
}
