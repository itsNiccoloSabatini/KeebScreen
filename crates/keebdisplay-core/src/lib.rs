//! Core library for KeebDisplay: 1-bit frames, SSD1306 page encoding,
//! image conversion and the raw HID protocol.
//!
//! Nothing in this crate is specific to a particular keyboard.

pub mod dump;
mod error;
mod font;
mod frame;
pub mod ssd1306;

pub use error::{Error, Result};
pub use frame::{Frame, Rotation};
