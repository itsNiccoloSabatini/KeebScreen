// SPDX-License-Identifier: GPL-2.0-or-later

//! `KeebScreen` display protocol, see `docs/protocol.md` (draft v0.1).
//!
//! Only `GET_INFO` (read-only) is implemented, for capability detection.
//! Uploads (`WRITE_CHUNK`, `COMMIT`) and `SET_MODE` are TODO.

use crate::transport::{REPORT_SIZE, Report};
use crate::via::command;

/// Default VIA custom-value channel (`'K'`), `KEEBSCREEN_VIA_CHANNEL` in firmware.
pub const DEFAULT_CHANNEL: u8 = 0x4B;

/// Value the host puts in the status byte; working firmware always overwrites it.
pub const STATUS_PENDING: u8 = 0xFF;

/// Byte offsets inside a 32-byte report.
pub mod offset {
    pub const VIA_CMD: usize = 0;
    pub const CHANNEL: usize = 1;
    pub const CMD: usize = 2;
    pub const STATUS: usize = 3;
    pub const SEQ: usize = 4;
    pub const PAYLOAD: usize = 5;
}

/// Display commands (byte 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Command {
    GetInfo = 0x01,
    WriteChunk = 0x02,
    Commit = 0x03,
    SetMode = 0x04,
}

/// Status codes returned by the firmware (byte 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    Ok = 0x00,
    UnknownCommand = 0x01,
    BadLength = 0x02,
    BadSlot = 0x03,
    OutOfRange = 0x04,
    CrcMismatch = 0x05,
    Busy = 0x06,
    Unsupported = 0x07,
    StorageError = 0x08,
}

impl Status {
    /// Decodes a status byte; `None` for unknown codes and [`STATUS_PENDING`].
    #[must_use]
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0x00 => Self::Ok,
            0x01 => Self::UnknownCommand,
            0x02 => Self::BadLength,
            0x03 => Self::BadSlot,
            0x04 => Self::OutOfRange,
            0x05 => Self::CrcMismatch,
            0x06 => Self::Busy,
            0x07 => Self::Unsupported,
            0x08 => Self::StorageError,
            _ => return None,
        })
    }
}

/// What the display shows (`SET_MODE` byte 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// The keymap's own `oled_task_user()`.
    Firmware = 0x00,
    Off = 0x01,
    Slot = 0x02,
}

/// `GET_INFO` response payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayInfo {
    pub proto_major: u8,
    pub proto_minor: u8,
    pub width: u16,
    pub height: u16,
    /// Panel mounting, in 90° clockwise steps.
    pub rotation: u8,
    pub pixel_format: u8,
    pub slot_count: u8,
    pub slot_size: u32,
    pub max_chunk: u8,
    pub capabilities: u16,
    pub module_version: (u8, u8, u8),
    pub mode: u8,
    pub active_slot: u8,
}

/// Outcome of a `GET_INFO` probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InfoResponse {
    /// The module answered.
    Info(DisplayInfo),
    /// The module answered with an error status.
    Error(u8),
    /// Nothing handled the request: `id_unhandled` in byte 0, or the status
    /// byte still [`STATUS_PENDING`]. The module is not installed.
    NotInstalled,
}

/// `GET_INFO` request (read-only, `via_cmd = 0x08`).
#[must_use]
pub fn get_info_request(channel: u8, seq: u8) -> Report {
    let mut r = [0; REPORT_SIZE];
    r[offset::VIA_CMD] = command::CUSTOM_GET_VALUE;
    r[offset::CHANNEL] = channel;
    r[offset::CMD] = Command::GetInfo as u8;
    r[offset::STATUS] = STATUS_PENDING;
    r[offset::SEQ] = seq;
    r
}

/// Whether `resp` answers [`get_info_request`]`(channel, seq)`.
#[must_use]
pub fn is_get_info_response(resp: &Report, channel: u8, seq: u8) -> bool {
    matches!(
        resp[offset::VIA_CMD],
        command::CUSTOM_GET_VALUE | command::UNHANDLED
    ) && resp[offset::CHANNEL] == channel
        && resp[offset::CMD] == Command::GetInfo as u8
        && resp[offset::SEQ] == seq
}

fn u16_le(r: &Report, at: usize) -> u16 {
    u16::from_le_bytes([r[at], r[at + 1]])
}

/// Parses a `GET_INFO` response (fields little-endian).
#[must_use]
pub fn parse_get_info(resp: &Report) -> InfoResponse {
    if resp[offset::VIA_CMD] == command::UNHANDLED || resp[offset::STATUS] == STATUS_PENDING {
        return InfoResponse::NotInstalled;
    }
    if resp[offset::STATUS] != Status::Ok as u8 {
        return InfoResponse::Error(resp[offset::STATUS]);
    }
    InfoResponse::Info(DisplayInfo {
        proto_major: resp[5],
        proto_minor: resp[6],
        width: u16_le(resp, 7),
        height: u16_le(resp, 9),
        rotation: resp[11],
        pixel_format: resp[12],
        slot_count: resp[13],
        slot_size: u32::from_le_bytes([resp[14], resp[15], resp[16], resp[17]]),
        max_chunk: resp[18],
        capabilities: u16_le(resp, 19),
        module_version: (resp[21], resp[22], resp[23]),
        mode: resp[24],
        active_slot: resp[25],
    })
}

// TODO: WRITE_CHUNK / COMMIT / SET_MODE builders and parsers.
// TODO: CRC-16/CCITT-FALSE per chunk, CRC-32/ISO-HDLC per image.
// TODO: upload = WRITE_CHUNK* + COMMIT, retrying on CRC_MISMATCH/BUSY.

#[cfg(test)]
mod tests {
    use super::*;

    fn report(prefix: &[u8]) -> Report {
        let mut r = [0; REPORT_SIZE];
        r[..prefix.len()].copy_from_slice(prefix);
        r
    }

    #[test]
    fn request_layout() {
        let r = get_info_request(DEFAULT_CHANNEL, 1);
        assert_eq!(&r[..6], &[0x08, 0x4B, 0x01, 0xFF, 0x01, 0x00]);
    }

    #[test]
    fn parses_the_spec_example() {
        // docs/protocol.md, "Example".
        let resp = report(&[
            0x08, 0x4B, 0x01, 0x00, 0x01, 0x00, 0x01, 0x80, 0x00, 0x20, 0x00, 0x00, 0x01, 0x04,
            0x00, 0x08, 0x00, 0x00, 0x14, 0x03, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        ]);
        assert!(is_get_info_response(&resp, DEFAULT_CHANNEL, 1));
        let InfoResponse::Info(info) = parse_get_info(&resp) else {
            panic!("expected info");
        };
        assert_eq!((info.proto_major, info.proto_minor), (0, 1));
        assert_eq!((info.width, info.height), (128, 32));
        assert_eq!(info.pixel_format, 1);
        assert_eq!((info.slot_count, info.slot_size), (4, 2048));
        assert_eq!(info.max_chunk, 20);
        assert_eq!(info.capabilities, 3);
        assert_eq!(info.module_version, (0, 1, 0));
    }

    #[test]
    fn not_installed() {
        // vial-qmk without VIA_CUSTOM_LIGHTING_ENABLE: byte 0 becomes 0xFF.
        let mut unhandled = get_info_request(DEFAULT_CHANNEL, 7);
        unhandled[0] = 0xFF;
        assert!(is_get_info_response(&unhandled, DEFAULT_CHANNEL, 7));
        assert_eq!(parse_get_info(&unhandled), InfoResponse::NotInstalled);
        // Echoed unchanged: status still pending.
        let echoed = get_info_request(DEFAULT_CHANNEL, 7);
        assert_eq!(parse_get_info(&echoed), InfoResponse::NotInstalled);
        assert!(!is_get_info_response(&echoed, DEFAULT_CHANNEL, 8));
    }

    #[test]
    fn error_status() {
        let mut r = get_info_request(DEFAULT_CHANNEL, 1);
        r[offset::STATUS] = Status::Busy as u8;
        assert_eq!(parse_get_info(&r), InfoResponse::Error(0x06));
        assert_eq!(Status::from_u8(0x06), Some(Status::Busy));
        assert_eq!(Status::from_u8(0xFF), None);
    }
}
