use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("no Line 6 device with a vendor interface found (VID 0x0e41)")]
    DeviceNotFound,
    #[error("USB: {0}")]
    Usb(String),
    #[error("transport: {0}")]
    Transport(String),
    #[error("protocol: {0}")]
    Protocol(String),
    #[error("handshake failed after {0} attempts: {1}")]
    Handshake(usize, String),
    #[error("MessagePack: {0}")]
    MsgPack(String),
    #[error("the device rejected the operation (status={status}, code={code:?})")]
    DeviceStatus { status: i64, code: Option<i64> },
    #[error("unknown model id {0}")]
    UnknownModel(i64),
    #[error("unknown model {0}")]
    UnknownModelName(String),
    #[error("model {0} has no wire id / parameter order in the catalog")]
    IncompleteModel(String),
    #[error("model {0} is not compatible with this slot")]
    IncompatibleModel(String),
    #[error("{0}")]
    Invalid(String),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("MIDI: {0}")]
    Midi(String),
    #[error("HX: {0}")]
    Hx(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
