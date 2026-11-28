// SPDX-License-Identifier: GPL-2.0-or-later

//! Core library for `KeebScreen`: 1-bit frames, SSD1306 page encoding,
//! image conversion and the raw HID protocol.
//!
//! Nothing in this crate is specific to a particular keyboard.

pub mod convert;
pub mod dump;
mod error;
mod font;
mod frame;
pub mod ssd1306;

pub use convert::{ConvertOptions, Dither, Resize, convert_image};
pub use error::{Error, Result};
pub use frame::{Frame, Rotation};
pub use ssd1306::{decode_ssd1306_pages, encode_ssd1306_pages};
