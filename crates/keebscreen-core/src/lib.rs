// SPDX-License-Identifier: GPL-2.0-or-later

//! Core library for `KeebScreen`: 1-bit frames, SSD1306 page encoding,
//! image conversion, and the raw HID protocols (display and VIA/Vial).
//!
//! Nothing in this crate is specific to a particular keyboard.

pub mod backups;
pub mod checksum;
pub mod convert;
pub mod device;
pub mod display;
pub mod dump;
mod error;
pub mod export;
mod font;
mod frame;
pub mod picoboot;
pub mod ssd1306;
pub mod transport;
pub mod via;

pub use convert::{ConvertOptions, Dither, Resize, convert_image};
pub use error::{Error, Result};
pub use frame::{Frame, Rotation};
pub use ssd1306::{decode_ssd1306_pages, encode_ssd1306_pages};
