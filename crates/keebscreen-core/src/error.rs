// SPDX-License-Identifier: GPL-2.0-or-later

use thiserror::Error;

/// Errors produced by `keebscreen-core`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("frame dimensions must be non-zero (got {width}x{height})")]
    EmptyFrame { width: u32, height: u32 },

    #[error("pixel buffer has {actual} entries, expected {expected} for the given dimensions")]
    PixelCountMismatch { expected: usize, actual: usize },

    #[error("SSD1306 buffer has {actual} bytes, expected {expected} for {width}x{height}")]
    BufferLengthMismatch {
        width: u32,
        height: u32,
        expected: usize,
        actual: usize,
    },

    #[error("invalid rotation {0}° (expected 0, 90, 180 or 270)")]
    InvalidRotation(u32),

    #[error("range {offset:#x}+{len:#x} is outside the {size:#x}-byte input")]
    OutOfRange {
        offset: usize,
        len: usize,
        size: usize,
    },

    #[error("invalid option: {0}")]
    InvalidOption(&'static str),

    #[error("HID error: {0}")]
    Hid(String),

    #[error("file error: {0}")]
    Io(String),

    #[error("USB error: {0}")]
    Usb(String),

    #[error("image error: {0}")]
    Image(String),

    #[error("no answer from the keyboard")]
    Timeout,

    #[error("the KeebScreen firmware module is not installed on this keyboard")]
    DisplayNotInstalled,

    #[error("display {command} failed: {status}")]
    DisplayStatus {
        command: &'static str,
        status: crate::display::StatusCode,
    },

    #[error("unsupported display: {0}")]
    DisplayUnsupported(String),

    #[error("VIA/Vial: {0}")]
    Via(String),

    #[error("keyboard definition: {0}")]
    Definition(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
