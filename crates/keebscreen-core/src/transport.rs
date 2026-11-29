// SPDX-License-Identifier: GPL-2.0-or-later

//! Raw HID transport shared by the VIA/Vial and display protocols.
//!
//! The raw HID interface is found by its **usage page `0xFF60` / usage
//! `0x61`**, the values QMK assigns to it. Never select it by VID/PID or by
//! interface number: many hobby boards ship with the placeholder ID
//! `feed:0001`, and the interface number depends on which other QMK features
//! are enabled.
//!
//! Backends: [`native`] (`hidapi`, feature `hidapi`) here; WebHID lives in
//! the GUI's web build. Both only move reports: building and parsing them is
//! done by [`crate::via`], [`crate::display`] and [`crate::device`].

use std::time::Duration;

use crate::Result;

/// QMK raw HID usage page (`RAW_USAGE_PAGE`).
pub const RAW_HID_USAGE_PAGE: u16 = 0xFF60;

/// QMK raw HID usage (`RAW_USAGE_ID`).
pub const RAW_HID_USAGE: u16 = 0x61;

/// Raw HID report size in each direction (`RAW_EPSIZE`), without report ID.
pub const REPORT_SIZE: usize = 32;

/// One raw HID report as seen by the firmware.
pub type Report = [u8; REPORT_SIZE];

/// A HID interface as reported by the OS, before it is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidInterfaceInfo {
    /// Backend-specific path used to open the interface.
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    /// Vial firmware exposes `vial:<id>` here.
    pub serial_number: Option<String>,
}

impl HidInterfaceInfo {
    /// Whether this is a QMK raw HID interface (the only selection criterion).
    #[must_use]
    pub fn is_raw_hid(&self) -> bool {
        self.usage_page == RAW_HID_USAGE_PAGE && self.usage == RAW_HID_USAGE
    }
}

/// Keeps only the QMK raw HID interfaces of an enumeration.
pub fn raw_hid_interfaces(
    all: impl IntoIterator<Item = HidInterfaceInfo>,
) -> impl Iterator<Item = HidInterfaceInfo> {
    all.into_iter().filter(HidInterfaceInfo::is_raw_hid)
}

/// An open raw HID interface.
///
/// Requests and responses are 32-byte reports; the backend adds the report-ID
/// byte required by hidapi (`0x00`) on writes.
pub trait Transport {
    /// Sends one report to the device.
    fn write(&mut self, report: &Report) -> Result<()>;

    /// Waits up to `timeout` for one report from the device; `None` on timeout.
    fn read(&mut self, timeout: Duration) -> Result<Option<Report>>;
}

/// What a backend should do after [`Operation::handle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Send the next request (or stop, if [`Operation::request`] is `None`).
    Next,
    /// Send the same request again, after a short pause.
    Retry,
}

/// A sans-IO request/response operation (a display exchange, a keymap
/// read…). Every backend runs it the same way and only moves reports:
///
/// ```text
/// while let Some(req) = op.request() {
///     send(req);
///     let answer = wait_for(op.timeout_ms(), |r| op.matches(r)); // None on timeout
///     op.handle(answer.as_ref())?;                               // Retry: wait a bit
/// }
/// ```
pub trait Operation {
    /// The request to send now; `None` once the operation is complete.
    fn request(&self) -> Option<&Report>;
    /// Whether `resp` answers the current request (other programs may share
    /// the interface: reports that don't match are ignored).
    fn matches(&self, resp: &Report) -> bool;
    /// How long to wait for the answer to the current request.
    fn timeout_ms(&self) -> u32;
    /// Reacts to the answer to the current request; `None` means it timed out.
    fn handle(&mut self, resp: Option<&Report>) -> Result<Step>;
    /// Requests answered so far and the total (an estimate while unknown).
    fn progress(&self) -> (usize, usize);
}

/// Pause before re-sending a request.
pub const RETRY_DELAY_MS: u64 = 20;

/// Runs `op` to completion over a blocking transport. `scale` turns the
/// operation's timeout into the actual wait; `progress(done, total)` after
/// each step.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_blocking(
    transport: &mut impl Transport,
    op: &mut impl Operation,
    scale: impl Fn(u32) -> Duration,
    mut progress: impl FnMut(usize, usize),
) -> Result<()> {
    use std::time::Instant;

    while let Some(req) = op.request().copied() {
        transport.write(&req)?;
        let deadline = Instant::now() + scale(op.timeout_ms());
        let mut answer = None;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match transport.read(left)? {
                Some(resp) if op.matches(&resp) => {
                    answer = Some(resp);
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }
        if op.handle(answer.as_ref())? == Step::Retry {
            std::thread::sleep(Duration::from_millis(RETRY_DELAY_MS));
        }
        let (done, total) = op.progress();
        progress(done, total);
    }
    Ok(())
}

/// Native backend over `hidapi`.
#[cfg(feature = "hidapi")]
pub mod native {
    use std::ffi::CString;
    use std::time::Duration;

    use hidapi::{HidApi, HidDevice};

    use super::{HidInterfaceInfo, REPORT_SIZE, Report, Transport};
    use crate::{Error, Result};

    fn hid_err(e: &hidapi::HidError) -> Error {
        Error::Hid(e.to_string())
    }

    /// Initialises hidapi (once per process).
    pub fn api() -> Result<HidApi> {
        HidApi::new().map_err(|e| hid_err(&e))
    }

    /// Re-enumerates and returns the QMK raw HID interfaces.
    pub fn list_raw_hid(api: &mut HidApi) -> Result<Vec<HidInterfaceInfo>> {
        api.refresh_devices().map_err(|e| hid_err(&e))?;
        let all = api.device_list().map(|d| HidInterfaceInfo {
            path: d.path().to_string_lossy().into_owned(),
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            usage_page: d.usage_page(),
            usage: d.usage(),
            manufacturer: d.manufacturer_string().map(str::to_owned),
            product: d.product_string().map(str::to_owned),
            serial_number: d.serial_number().map(str::to_owned),
        });
        Ok(super::raw_hid_interfaces(all).collect())
    }

    /// An open raw HID interface.
    pub struct HidapiTransport {
        device: HidDevice,
    }

    impl HidapiTransport {
        pub fn open(api: &HidApi, info: &HidInterfaceInfo) -> Result<Self> {
            let path = CString::new(info.path.as_str())
                .map_err(|_| Error::InvalidOption("HID path contains a NUL byte"))?;
            let device = api.open_path(&path).map_err(|e| hid_err(&e))?;
            Ok(Self { device })
        }
    }

    impl Transport for HidapiTransport {
        fn write(&mut self, report: &Report) -> Result<()> {
            // hidapi wants the report ID first; QMK raw HID has none (0).
            let mut buf = [0u8; REPORT_SIZE + 1];
            buf[1..].copy_from_slice(report);
            self.device.write(&buf).map_err(|e| hid_err(&e))?;
            Ok(())
        }

        fn read(&mut self, timeout: Duration) -> Result<Option<Report>> {
            let mut buf = [0u8; REPORT_SIZE];
            let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
            let n = self
                .device
                .read_timeout(&mut buf, ms)
                .map_err(|e| hid_err(&e))?;
            Ok((n > 0).then_some(buf))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(usage_page: u16, usage: u16) -> HidInterfaceInfo {
        HidInterfaceInfo {
            path: String::new(),
            vendor_id: 0xFEED,
            product_id: 0x0001,
            usage_page,
            usage,
            manufacturer: None,
            product: None,
            serial_number: None,
        }
    }

    #[test]
    fn selects_by_usage_only() {
        let all = [
            iface(0x01, 0x06),
            iface(RAW_HID_USAGE_PAGE, RAW_HID_USAGE),
            iface(0x0C, 0x01),
        ];
        let raw: Vec<_> = raw_hid_interfaces(all).collect();
        assert_eq!(raw.len(), 1);
        assert!(raw[0].is_raw_hid());
    }
}
