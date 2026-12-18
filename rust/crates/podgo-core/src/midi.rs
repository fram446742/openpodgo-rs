//! MIDI to the POD Go through the class-compliant MIDI port (`midir`).
//!
//! Program Change recalls a preset of the active setlist; CC32 selects the
//! setlist; CC69 snapshots; CC49-56 footswitches; CC68 tap. This works
//! independently of the vendor USB session.

use crate::error::{Error, Result};
use midir::{MidiOutput, MidiOutputConnection};

pub const PORT_NAME_HINT: &str = "POD Go";
pub const PROGRAM_CHANGE: u8 = 0xC0;
pub const CONTROL_CHANGE: u8 = 0xB0;
pub const CC_SETLIST: u8 = 32;
pub const CC_SNAPSHOT: u8 = 69;
pub const CC_TAP_TEMPO: u8 = 68;
pub const CC_FS_BASE: u8 = 49;
pub const CC_EXP1: u8 = 1;
pub const CC_EXP2: u8 = 2;

pub struct MidiOut {
    conn: MidiOutputConnection,
}

pub fn list_output_ports() -> Result<Vec<String>> {
    let out = MidiOutput::new("podgo")
        .map_err(|e| Error::Midi(format!("cannot create MIDI client: {e}")))?;
    let mut names: Vec<String> = out
        .ports()
        .into_iter()
        .filter_map(|port| out.port_name(&port).ok())
        .collect();
    names.sort();
    Ok(names)
}

impl MidiOut {
    pub fn new(port_name: Option<&str>) -> Result<Self> {
        let out = MidiOutput::new("podgo")
            .map_err(|e| Error::Midi(format!("cannot create MIDI client: {e}")))?;
        let ports = out.ports();
        let chosen = match port_name {
            Some(wanted) => ports.iter().find(|p| {
                out.port_name(p)
                    .map(|n| n.to_lowercase().contains(&wanted.to_lowercase()))
                    .unwrap_or(false)
            }),
            None => ports.iter().find(|p| {
                out.port_name(p)
                    .map(|n| n.to_lowercase().contains(&PORT_NAME_HINT.to_lowercase()))
                    .unwrap_or(false)
            }),
        };
        let port = chosen
            .or_else(|| ports.first())
            .ok_or_else(|| Error::Midi("POD Go MIDI port not found; is it connected?".into()))?;
        let name = out.port_name(port).unwrap_or_else(|_| "MIDI".to_string());
        let conn = out
            .connect(port, &format!("podgo-out ({name})"))
            .map_err(|e| Error::Midi(e.to_string()))?;
        Ok(Self { conn })
    }

    pub fn send(&mut self, data: &[u8]) -> Result<()> {
        self.conn.send(data).map_err(|e| Error::Midi(e.to_string()))
    }

    pub fn program_change(&mut self, preset: u8) -> Result<()> {
        if preset > 127 {
            return Err(Error::Invalid("preset out of range 0-127".into()));
        }
        self.send(&[PROGRAM_CHANGE, preset])
    }

    pub fn select_setlist(&mut self, setlist: u8) -> Result<()> {
        self.control_change(CC_SETLIST, setlist)
    }

    pub fn recall(&mut self, setlist: u8, preset: u8) -> Result<()> {
        if preset > 127 {
            return Err(Error::Invalid("preset out of range 0-127".into()));
        }
        // midir goes through the ALSA sequencer, which does not split a
        // multi-message write: send the bank select and program change as
        // separate ordered events.
        self.control_change(CC_SETLIST, setlist)?;
        self.program_change(preset)
    }

    pub fn control_change(&mut self, cc: u8, value: u8) -> Result<()> {
        self.send(&[CONTROL_CHANGE, cc, value])
    }

    pub fn snapshot(&mut self, n: u8) -> Result<()> {
        if n > 3 {
            return Err(Error::Invalid("snapshot out of range 0-3".into()));
        }
        self.control_change(CC_SNAPSHOT, n)
    }

    pub fn footswitch(&mut self, fs: u8, on: bool) -> Result<()> {
        if !(1..=8).contains(&fs) {
            return Err(Error::Invalid("footswitch out of range 1-8".into()));
        }
        self.control_change(CC_FS_BASE + fs - 1, if on { 127 } else { 0 })
    }

    pub fn tap_tempo(&mut self) -> Result<()> {
        self.control_change(CC_TAP_TEMPO, 127)
    }

    pub fn expression(&mut self, pedal: u8, value: u8) -> Result<()> {
        match pedal {
            1 => self.control_change(CC_EXP1, value),
            2 => self.control_change(CC_EXP2, value),
            _ => Err(Error::Invalid("expression pedal out of range 1-2".into())),
        }
    }
}
