// SPDX-License-Identifier: GPL-2.0-or-later

//! Capability detection: the app shows only the sections a device supports.
//!
//! - VIA/Vial present → Keymap section;
//! - `keebscreen` firmware module present → Display section.
//!
//! A Vial keyboard without a display is a fully supported device.

use crate::display::DisplayInfo;

/// What a connected keyboard can do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// VIA protocol version, if the device answered `GET_PROTOCOL_VERSION`.
    pub via_protocol: Option<u16>,
    /// Whether the device speaks Vial (`id_vial_prefix` commands).
    pub vial: bool,
    /// Display info, if the `keebscreen` module answered `GET_INFO`.
    pub display: Option<DisplayInfo>,
}

impl Capabilities {
    /// Whether the Keymap section is available.
    #[must_use]
    pub fn has_keymap(&self) -> bool {
        self.via_protocol.is_some()
    }

    /// Whether the Display section is available.
    #[must_use]
    pub fn has_display(&self) -> bool {
        self.display.is_some()
    }
}

// TODO: probe a `Transport`: VIA protocol version, then Vial keyboard ID,
//       then display GET_INFO (an `id_unhandled` answer means no module).
