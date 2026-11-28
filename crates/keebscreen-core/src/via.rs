// SPDX-License-Identifier: GPL-2.0-or-later

//! VIA / Vial protocol over raw HID — **placeholder**.
//!
//! Used in phase 2 to read the keymap (also needed by the display: per-layer
//! images, key labels) and in phase 3+ to edit it. See `docs/roadmap.md`.
//!
//! vial-qmk still speaks **VIA protocol 9** (`VIA_PROTOCOL_VERSION 0x0009`
//! in `quantum/via.h`), while upstream QMK is at 12+. The two differ, e.g.
//! in how commands `0x07`–`0x09` are framed, so every request must take the
//! negotiated version into account.

/// VIA protocol version spoken by vial-qmk.
pub const VIAL_QMK_VIA_PROTOCOL: u16 = 9;

/// VIA command IDs (byte 0 of a report) used so far by this crate.
///
/// Values from `quantum/via.h` in vial-qmk.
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

// TODO(phase 2): GET_PROTOCOL_VERSION, Vial keyboard ID and definition
//                (xz-compressed JSON), layer count, keymap buffer reads.
// TODO(phase 2): handle the Vial unlock state (non-Vial commands are echoed
//                unchanged while an unlock is in progress).
// TODO(phase 3): keycode writes, layer edits.
// TODO(phase 4): macros, tap dance, combos, key overrides, encoders.
