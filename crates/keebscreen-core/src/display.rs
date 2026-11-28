// SPDX-License-Identifier: GPL-2.0-or-later

//! `KeebScreen` display protocol — types only, see `docs/protocol.md`
//! (draft v0.1). Framing, encoding and the upload state machine are TODO.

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

// TODO: build requests / parse responses (little-endian fields).
// TODO: CRC-16/CCITT-FALSE per chunk, CRC-32/ISO-HDLC per image.
// TODO: upload = WRITE_CHUNK* + COMMIT, retrying on CRC_MISMATCH/BUSY.
