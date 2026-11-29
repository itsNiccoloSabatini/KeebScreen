// SPDX-License-Identifier: GPL-2.0-or-later

//! VIA / Vial protocol over raw HID.
//!
//! Only **read-only** requests exist so far: the VIA protocol version, the
//! Vial keyboard ID and layer count (capability detection), and the whole
//! keymap with its definition ([`keymap`], [`definition`], [`keycodes`]).
//! Builders and parsers are pure functions; the I/O lives in
//! [`crate::transport`] backends.
//!
//! vial-qmk still speaks **VIA protocol 9** (`VIA_PROTOCOL_VERSION 0x0009`
//! in `quantum/via.h`), while upstream QMK is at 12+. The two differ, e.g.
//! in how commands `0x07`–`0x09` are framed, so later requests must take the
//! negotiated version into account.

use crate::transport::{REPORT_SIZE, Report};

pub mod definition;
pub mod keycodes;
mod keycodes_table;
pub mod keymap;

/// VIA protocol version spoken by vial-qmk.
pub const VIAL_QMK_VIA_PROTOCOL: u16 = 9;

/// Serial number vial-qmk sets on every Vial firmware (`build_vial.mk`).
pub const VIAL_SERIAL_MAGIC: &str = "vial:f64c2b3c";

/// VIA command IDs (byte 0 of a report), from `quantum/via.h` in vial-qmk.
pub mod command {
    /// `id_get_protocol_version`: answers with the VIA protocol version.
    pub const GET_PROTOCOL_VERSION: u8 = 0x01;
    /// `id_custom_set_value` (protocol 12+) / `id_lighting_set_value` (9).
    pub const CUSTOM_SET_VALUE: u8 = 0x07;
    /// `id_custom_get_value` (protocol 12+) / `id_lighting_get_value` (9).
    pub const CUSTOM_GET_VALUE: u8 = 0x08;
    /// `id_vial_prefix`: Vial-specific sub-commands follow in byte 1.
    pub const VIAL_PREFIX: u8 = 0xFE;
    /// `id_unhandled`: written by the firmware when nothing handled a report.
    pub const UNHANDLED: u8 = 0xFF;
}

/// Vial sub-commands (byte 1 after [`command::VIAL_PREFIX`]), from
/// `quantum/vial.h`.
pub mod vial_command {
    /// `vial_get_keyboard_id`: Vial protocol version and keyboard UID.
    pub const GET_KEYBOARD_ID: u8 = 0x00;
}

/// Request for the VIA protocol version (read-only).
#[must_use]
pub fn protocol_version_request() -> Report {
    let mut r = [0; REPORT_SIZE];
    r[0] = command::GET_PROTOCOL_VERSION;
    r
}

/// Whether `resp` answers [`protocol_version_request`].
#[must_use]
pub fn is_protocol_version_response(resp: &Report) -> bool {
    matches!(resp[0], command::GET_PROTOCOL_VERSION | command::UNHANDLED)
}

/// Parses the VIA protocol version: bytes 1–2, **big-endian**.
///
/// `None` if the firmware didn't handle the command, or answered `0`: no VIA
/// version is 0, and vial-qmk echoes non-Vial requests unchanged while an
/// unlock is in progress.
#[must_use]
pub fn parse_protocol_version(resp: &Report) -> Option<u16> {
    if resp[0] != command::GET_PROTOCOL_VERSION {
        return None;
    }
    let version = u16::from_be_bytes([resp[1], resp[2]]);
    (version != 0).then_some(version)
}

/// Answer to the Vial `get keyboard id` command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VialKeyboardId {
    /// Vial protocol version (6 for current vial-qmk).
    pub protocol: u32,
    /// `VIAL_KEYBOARD_UID`, identifies the keyboard definition.
    pub uid: [u8; 8],
    /// Bit 0 of byte 12: `VialRGB` is supported.
    pub vialrgb: bool,
}

impl VialKeyboardId {
    /// The UID as Vial prints it, e.g. `A8 17 64 EC 40 E2 CB 70`.
    #[must_use]
    pub fn uid_hex(&self) -> String {
        self.uid
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Request for the Vial keyboard ID: `FE 00` (read-only).
#[must_use]
pub fn vial_keyboard_id_request() -> Report {
    let mut r = [0; REPORT_SIZE];
    r[0] = command::VIAL_PREFIX;
    r[1] = vial_command::GET_KEYBOARD_ID;
    r
}

/// Parses the Vial keyboard ID.
///
/// Vial overwrites the whole report: bytes 0–3 are the protocol version
/// (little-endian `u32`), 4–11 the UID. Firmware without Vial answers
/// `id_unhandled` in byte 0 and leaves the rest (`00 …`) as sent; a report
/// that comes back unchanged was not processed either.
#[must_use]
pub fn parse_vial_keyboard_id(resp: &Report) -> Option<VialKeyboardId> {
    if *resp == vial_keyboard_id_request()
        || (resp[0] == command::UNHANDLED && resp[1..].iter().all(|&b| b == 0))
    {
        return None;
    }
    let protocol = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
    let mut uid = [0; 8];
    uid.copy_from_slice(&resp[4..12]);
    Some(VialKeyboardId {
        protocol,
        uid,
        vialrgb: resp[12] & 1 != 0,
    })
}

// TODO: plain VIA keyboards carry no definition; reading their keymap needs
//       the user's VIA JSON (`KeymapRead::with_definition`), not wired yet.
// TODO(phase 3): keycode writes, layer edits.
// TODO(phase 4): macros, tap dance, combos, key overrides, encoders.

#[cfg(test)]
mod tests {
    use super::*;

    fn report(prefix: &[u8]) -> Report {
        let mut r = [0; REPORT_SIZE];
        r[..prefix.len()].copy_from_slice(prefix);
        r
    }

    #[test]
    fn via_version_is_big_endian() {
        let resp = report(&[0x01, 0x00, 0x09]);
        assert!(is_protocol_version_response(&resp));
        assert_eq!(parse_protocol_version(&resp), Some(9));
        assert_eq!(
            parse_protocol_version(&report(&[0x01, 0x00, 0x0C])),
            Some(12)
        );
    }

    #[test]
    fn via_version_unhandled_or_echoed() {
        let unhandled = report(&[0xFF]);
        assert!(is_protocol_version_response(&unhandled));
        assert_eq!(parse_protocol_version(&unhandled), None);
        assert_eq!(parse_protocol_version(&protocol_version_request()), None);
        assert!(!is_protocol_version_response(&report(&[0x08, 0x4B])));
    }

    #[test]
    fn vial_keyboard_id() {
        // vial-qmk: protocol 6, UID of the khor_mtt parity firmware.
        let resp = report(&[
            0x06, 0x00, 0x00, 0x00, 0xA8, 0x17, 0x64, 0xEC, 0x40, 0xE2, 0xCB, 0x70,
        ]);
        let id = parse_vial_keyboard_id(&resp).expect("vial answer");
        assert_eq!(id.protocol, 6);
        assert_eq!(id.uid_hex(), "A8 17 64 EC 40 E2 CB 70");
        assert!(!id.vialrgb);
    }

    #[test]
    fn vial_absent() {
        assert_eq!(parse_vial_keyboard_id(&report(&[0xFF])), None);
        assert_eq!(parse_vial_keyboard_id(&vial_keyboard_id_request()), None);
    }
}
