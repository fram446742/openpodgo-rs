//! Cross-platform Line 6 core: POD Go and HX/Helix USB protocol, preset
//! codecs, editor, MIDI and shared views.

#![forbid(unsafe_code)]

pub mod backup;
pub mod catalog;
pub mod controls;
pub mod device;
pub mod editor;
pub mod error;
pub mod hx;
pub mod hx_catalog;
pub mod l6helix;
pub mod line6;
pub mod midi;
pub mod packets;
pub mod pgb;
pub mod preset;
pub mod session;
pub mod usb;
pub mod value;
pub mod view;
pub mod wav;

pub use device::PodGo;
pub use error::{Error, Result};
pub use hx::HxDevice;
pub use l6helix::{Block, Preset, Snapshot};
pub use line6::{Connected, Detected, list_attached};
pub use preset::{ActiveState, PresetEntry};
pub use usb::{DeviceInfo, NusbTransport, Transport};
pub use value::Value;
pub use view::{
    BlockView, ChainItem, ChainSection, Family, PairedModelView, ParamKind, ParamValue, ParamView,
    PresetView, SnapshotView,
};
