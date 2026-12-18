//! USB transport for the POD Go vendor interface, built on `nusb`.

use crate::error::{Error, Result};
use crate::packets::{VENDOR_ID, product_name};
use nusb::MaybeFuture;
use nusb::transfer::{Buffer, Bulk, In, Out};
use std::time::{Duration, Instant};

pub const EP_OUT: u8 = 0x01;
pub const EP_IN: u8 = 0x81;
pub const READ_BUFFER: usize = 512;
pub const OP_TIMEOUT: Duration = Duration::from_millis(2000);
pub const DRAIN_TIMEOUT: Duration = Duration::from_millis(50);

/// Attached Line 6 USB devices: `(vendor_id, product_id, product string)`.
pub fn list_usb_devices() -> Result<Vec<(u16, u16, String)>> {
    let devices = nusb::list_devices()
        .wait()
        .map_err(|e| Error::Usb(e.to_string()))?;
    Ok(devices
        .filter(|d| d.vendor_id() == VENDOR_ID)
        .map(|d| {
            (
                d.vendor_id(),
                d.product_id(),
                d.product_string().unwrap_or_default().to_string(),
            )
        })
        .collect())
}

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub vendor_id: u16,
    pub product_id: u16,
    pub product_name: String,
    pub interface: u8,
    pub ep_out: u8,
    pub ep_in: u8,
}

impl std::fmt::Display for DeviceInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ({:04x}:{:04x}) iface={} out={:#04x} in={:#04x}",
            self.product_name,
            self.vendor_id,
            self.product_id,
            self.interface,
            self.ep_out,
            self.ep_in
        )
    }
}

/// Byte-level USB channel. Implemented for real hardware and, in tests, for
/// recorded/fake devices.
pub trait Transport: Send {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<usize>;
    fn read(&mut self, timeout: Duration) -> Result<Vec<u8>>;

    /// Channel-filtered request/response: the IN endpoint is shared by the
    /// read, write and event channels and the pedal pushes unsolicited
    /// keepalives, so packets that do not mirror this request are dropped.
    fn request(&mut self, data: &[u8], timeout: Duration) -> Result<Vec<u8>> {
        let expected: Vec<u8> = if data.len() >= 8 {
            let mut e = data[6..8].to_vec();
            e.extend_from_slice(&data[4..6]);
            e
        } else {
            Vec::new()
        };
        self.write(data, timeout)?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let resp = self.read(remaining.max(Duration::from_millis(1)))?;
            if expected.is_empty() || resp.len() < 8 || resp[4..8] == expected {
                return Ok(resp);
            }
            log::debug!(
                "request: dropped packet from channel {:02x?} (expected {:02x?})",
                &resp[4..8],
                expected
            );
            if Instant::now() >= deadline {
                return Err(Error::Transport(format!(
                    "no response from channel {:02x?} within {timeout:?}",
                    expected
                )));
            }
        }
    }

    fn drain(&mut self) -> usize {
        let mut drained = 0;
        while self.read(DRAIN_TIMEOUT).is_ok() {
            drained += 1;
        }
        drained
    }

    fn info(&self) -> Option<&DeviceInfo>;
}

pub struct NusbTransport {
    _interface: nusb::Interface,
    ep_out: nusb::Endpoint<Bulk, Out>,
    ep_in: nusb::Endpoint<Bulk, In>,
    in_posted: bool,
    info: DeviceInfo,
}

impl NusbTransport {
    /// Open the POD Go vendor interface.
    pub fn open() -> Result<Self> {
        Self::open_pid(0x4247)
    }

    /// Open a specific Line 6 device by USB product id.
    pub fn open_pid(wanted_pid: u16) -> Result<Self> {
        let devices: Vec<nusb::DeviceInfo> = nusb::list_devices()
            .wait()
            .map_err(|e| Error::Usb(e.to_string()))?
            .filter(|d| d.vendor_id() == VENDOR_ID)
            .collect();
        let found = devices
            .iter()
            .find(|d| d.product_id() == wanted_pid)
            .ok_or(Error::DeviceNotFound)?;

        let pid = found.product_id();
        let product = found
            .product_string()
            .map(str::to_owned)
            .unwrap_or_else(|| product_name(pid).to_string());
        let device = found.open().wait().map_err(|e| Error::Usb(e.to_string()))?;

        // HX Edit claims the interface, releases it, and claims it again; the
        // release clears channel state the pedal keeps across connections.
        let _ = claim(&device, 0);
        let interface = claim(&device, 0).map_err(|e| Error::Usb(e.to_string()))?;

        let mut ep_out = interface
            .endpoint::<Bulk, Out>(EP_OUT)
            .map_err(|e| Error::Usb(e.to_string()))?;
        let mut ep_in = interface
            .endpoint::<Bulk, In>(EP_IN)
            .map_err(|e| Error::Usb(e.to_string()))?;
        let _ = ep_out.clear_halt().wait();
        let _ = ep_in.clear_halt().wait();

        Ok(Self {
            _interface: interface,
            ep_out,
            ep_in,
            in_posted: false,
            info: DeviceInfo {
                vendor_id: VENDOR_ID,
                product_id: pid,
                product_name: product,
                interface: 0,
                ep_out: EP_OUT,
                ep_in: EP_IN,
            },
        })
    }

    fn cancel_read(&mut self) {
        while self.ep_in.pending() > 0 {
            self.ep_in.cancel_all();
            if self
                .ep_in
                .wait_next_complete(Duration::from_millis(50))
                .is_none()
            {
                break;
            }
        }
        self.in_posted = false;
    }
}

/// Claiming immediately after a previous session releases the interface can
/// race Linux's asynchronous cleanup and briefly return EBUSY.
fn claim(device: &nusb::Device, interface: u8) -> Result<nusb::Interface, nusb::Error> {
    let mut last = None;
    for _ in 0..7 {
        match device.claim_interface(interface).wait() {
            Ok(i) => return Ok(i),
            Err(e) => {
                let busy = e.kind() == nusb::ErrorKind::Busy;
                last = Some(e);
                if !busy {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    Err(last.expect("at least one claim attempt"))
}

impl Transport for NusbTransport {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<usize> {
        if self.ep_out.pending() > 0 {
            return Err(Error::Transport("previous write still pending".into()));
        }
        self.ep_out.submit(Buffer::from(data.to_vec()));
        let Some(done) = self.ep_out.wait_next_complete(timeout) else {
            self.ep_out.cancel_all();
            while self.ep_out.pending() > 0 {
                if self
                    .ep_out
                    .wait_next_complete(Duration::from_millis(50))
                    .is_none()
                {
                    break;
                }
            }
            return Err(Error::Transport("bulk write timed out".into()));
        };
        done.into_result()
            .map_err(|e| Error::Transport(e.to_string()))?;
        Ok(data.len())
    }

    fn read(&mut self, timeout: Duration) -> Result<Vec<u8>> {
        if !self.in_posted {
            self.ep_in.submit(Buffer::new(READ_BUFFER));
            self.in_posted = true;
        }
        let Some(done) = self.ep_in.wait_next_complete(timeout) else {
            self.cancel_read();
            return Err(Error::Transport("bulk read timed out".into()));
        };
        self.in_posted = false;
        let buf = done
            .into_result()
            .map_err(|e| Error::Transport(e.to_string()))?;
        Ok(buf.to_vec())
    }

    fn info(&self) -> Option<&DeviceInfo> {
        Some(&self.info)
    }
}
