// SPDX-License-Identifier: GPL-2.0-or-later

//! Raw HID transport shared by the VIA/Vial and display protocols.
//!
//! The raw HID interface is found by its **usage page `0xFF60` / usage
//! `0x61`**, the values QMK assigns to it. Never select it by VID/PID or by
//! interface number: many hobby boards ship with the placeholder ID
//! `feed:0001`, and the interface number depends on which other QMK features
//! are enabled.
//!
//! No backend exists yet. Planned: `hidapi` for native builds, WebHID for the
//! wasm build.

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

// TODO: enumerate devices and open the interface with hidapi (native).
// TODO: WebHID backend for the wasm build (`requestDevice` with a
//       `usagePage: 0xFF60, usage: 0x61` filter).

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
