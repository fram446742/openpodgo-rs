//! Family detection and a common connection wrapper for both device families.

use crate::device::PodGo;
use crate::editor::PresetEditor;
use crate::error::{Error, Result};
use crate::hx::HxDevice;
use crate::packets::{VENDOR_ID, product_name};
use crate::preset::{ActiveState, PresetEntry};
use crate::view::{Family, PresetView, podgo_view};
use nusb::MaybeFuture;

pub const PODGO_PID: u16 = 0x4247;

#[derive(Debug, Clone)]
pub struct Detected {
    pub family: Family,
    pub name: String,
    pub vendor_id: u16,
    pub product_id: u16,
}

/// Enumerate attached Line 6 devices that either driver can open.
pub fn list_attached() -> Result<Vec<Detected>> {
    let devices = nusb::list_devices()
        .wait()
        .map_err(|e| Error::Usb(e.to_string()))?;
    let mut found = Vec::new();
    for device in devices.filter(|d| d.vendor_id() == VENDOR_ID) {
        let pid = device.product_id();
        let name = if pid == PODGO_PID {
            Some((Family::PodGo, product_name(pid).to_string()))
        } else {
            hx_proto::profile_for(pid).map(|p| (Family::Hx, p.name.to_string()))
        };
        if let Some((family, name)) = name {
            found.push(Detected {
                family,
                name,
                vendor_id: VENDOR_ID,
                product_id: pid,
            });
        }
    }
    Ok(found)
}

pub enum Connected {
    PodGo(PodGo),
    Hx(HxDevice),
}

impl Connected {
    pub fn open_detected(device: &Detected) -> Result<Self> {
        match device.family {
            Family::PodGo => PodGo::open_pid(device.product_id).map(Connected::PodGo),
            Family::Hx => HxDevice::open_pid(device.product_id).map(Connected::Hx),
        }
    }

    pub fn open_auto() -> Result<Self> {
        let attached = list_attached()?;
        let first = attached.first().ok_or(Error::DeviceNotFound)?;
        Self::open_detected(first)
    }

    pub fn family(&self) -> Family {
        match self {
            Connected::PodGo(_) => Family::PodGo,
            Connected::Hx(_) => Family::Hx,
        }
    }

    pub fn name(&self) -> String {
        match self {
            Connected::PodGo(dev) => dev.info().product_name.clone(),
            Connected::Hx(dev) => dev.name().to_string(),
        }
    }

    pub fn product_id(&self) -> u16 {
        match self {
            Connected::PodGo(dev) => dev.product_id(),
            Connected::Hx(dev) => dev.product_id(),
        }
    }

    pub fn as_podgo_mut(&mut self) -> Option<&mut PodGo> {
        match self {
            Connected::PodGo(dev) => Some(dev),
            Connected::Hx(_) => None,
        }
    }

    pub fn as_hx_mut(&mut self) -> Option<&mut HxDevice> {
        match self {
            Connected::PodGo(_) => None,
            Connected::Hx(dev) => Some(dev),
        }
    }

    pub fn list_setlists(&mut self) -> Result<Vec<String>> {
        match self {
            Connected::PodGo(dev) => dev.list_setlists(),
            Connected::Hx(dev) => dev.list_setlists(),
        }
    }

    pub fn list_presets(&mut self, setlist: usize) -> Result<Vec<PresetEntry>> {
        match self {
            Connected::PodGo(dev) => {
                let setlist = u8::try_from(setlist)
                    .map_err(|_| Error::Invalid(format!("setlist {setlist} out of range")))?;
                dev.list_presets(setlist)
            }
            Connected::Hx(dev) => dev.list_presets(setlist),
        }
    }

    pub fn active_state(&mut self) -> Result<ActiveState> {
        match self {
            Connected::PodGo(dev) => dev.active_state(),
            Connected::Hx(dev) => dev.active_state(),
        }
    }

    pub fn view(&mut self) -> Result<PresetView> {
        match self {
            Connected::PodGo(dev) => {
                let preset = dev.active_preset()?;
                let editor = PresetEditor::new(preset.clone());
                Ok(podgo_view(&preset, &editor))
            }
            Connected::Hx(dev) => dev.view(),
        }
    }

    pub fn change_preset(&mut self, setlist: i64, slot: i64) -> Result<bool> {
        match self {
            Connected::PodGo(dev) => dev.change_preset(setlist, slot),
            Connected::Hx(dev) => dev.change_preset(setlist, slot),
        }
    }

    pub fn set_snapshot(&mut self, index: i64) -> Result<bool> {
        match self {
            Connected::PodGo(dev) => dev.set_snapshot(index),
            Connected::Hx(dev) => dev.set_snapshot(index),
        }
    }

    pub fn save_preset(&mut self, setlist: i64, slot: i64, name: &str) -> Result<bool> {
        match self {
            Connected::PodGo(dev) => dev.save_preset(setlist, slot, name),
            Connected::Hx(dev) => dev.save_preset(setlist, slot, name),
        }
    }
}
