// SPDX-License-Identifier: GPL-2.0-or-later

//! `KeebScreen` display protocol, see `docs/protocol.md` (draft v0.3).
//!
//! This module builds and parses reports (pure functions). [`exchange`]
//! turns them into sans-IO operations with retries, shared by every
//! backend; [`client`] runs them over a blocking
//! [`Transport`](crate::transport::Transport).
//!
//! Flash writes only happen through the explicit storage operations
//! ([`exchange::Exchange::upload`] with `persist`,
//! [`exchange::Exchange::set_mode`] with `persist`,
//! [`exchange::Exchange::set_layer`] with `persist`,
//! [`exchange::Exchange::erase_storage`]); previews stay in RAM.

use std::fmt;

use crate::transport::{REPORT_SIZE, Report};
use crate::via::command;
use crate::{Error, Frame, Result, checksum, ssd1306};

#[cfg(not(target_arch = "wasm32"))]
pub mod client;
pub mod exchange;
#[cfg(test)]
mod fake;

/// Newest protocol version this host speaks.
pub const PROTO_VERSION: (u8, u8) = (0, 3);

/// Oldest minor version (of [`PROTO_VERSION`]'s major) this host still
/// drives. While the major is 0 (draft) only these exact minors are known:
/// 0.2 (module 0.2.x) lacks the layer map, everything else is the same.
pub const PROTO_MIN_MINOR: u8 = 2;

/// Data bytes that fit in one `WRITE_CHUNK` (bytes 12..32).
pub const CHUNK_DATA_MAX: usize = REPORT_SIZE - 12;

/// `pixel_format` of 1-bit SSD1306 pages.
pub const PIXEL_FORMAT_SSD1306: u8 = 0x01;

/// `capabilities` bits of `GET_INFO`.
pub mod capability {
    pub const PERSISTENT_STORAGE: u16 = 1 << 0;
    pub const ANIMATIONS: u16 = 1 << 1;
    /// `GET_LAYER_MAP`/`SET_LAYER_MAP` (protocol 0.3+).
    pub const LAYER_MAP: u16 = 1 << 2;
}

/// `SET_LAYER_MAP` flags.
pub mod set_layer_flag {
    /// Also store the entry in flash (needs [`super::capability::PERSISTENT_STORAGE`]).
    pub const PERSIST: u8 = 1 << 0;
}

/// "No slot" in the layer map.
pub const NO_SLOT: u8 = 0xFF;

/// `COMMIT` flags.
pub mod commit_flag {
    /// Also store the slot in flash (needs [`capability::PERSISTENT_STORAGE`]).
    pub const PERSIST: u8 = 1 << 0;
    /// Show the slot right away (`SET_MODE SLOT`).
    pub const SHOW: u8 = 1 << 1;
}

/// `SET_MODE` flags.
pub mod set_mode_flag {
    /// Also store the mode/slot as the startup choice.
    pub const PERSIST: u8 = 1 << 0;
}

/// Key `ERASE_STORAGE` must carry (bytes 5..9), so a stray packet can't wipe
/// the stored images.
pub const ERASE_KEY: [u8; 4] = *b"ERAS";

/// Where `READ_CHUNK` reads from (byte 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Source {
    /// The slot's RAM copy, what `SLOT` mode shows.
    Ram = 0x00,
    /// The copy stored in flash.
    Storage = 0x01,
}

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
    ReadChunk = 0x05,
    EraseStorage = 0x08,
    GetLayerMap = 0x09,
    SetLayerMap = 0x0A,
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
    EmptySlot = 0x09,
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
            0x09 => Self::EmptySlot,
            _ => return None,
        })
    }

    /// Name as written in `docs/protocol.md`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::UnknownCommand => "UNKNOWN_COMMAND",
            Self::BadLength => "BAD_LENGTH",
            Self::BadSlot => "BAD_SLOT",
            Self::OutOfRange => "OUT_OF_RANGE",
            Self::CrcMismatch => "CRC_MISMATCH",
            Self::Busy => "BUSY",
            Self::Unsupported => "UNSUPPORTED",
            Self::StorageError => "STORAGE_ERROR",
            Self::EmptySlot => "EMPTY_SLOT",
        }
    }
}

/// A raw status byte, printed with its name when known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusCode(pub u8);

impl fmt::Display for StatusCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match Status::from_u8(self.0) {
            Some(s) => write!(f, "{} (0x{:02X})", s.name(), self.0),
            None => write!(f, "unknown status 0x{:02X}", self.0),
        }
    }
}

impl Command {
    /// Name as written in `docs/protocol.md`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::GetInfo => "GET_INFO",
            Self::WriteChunk => "WRITE_CHUNK",
            Self::Commit => "COMMIT",
            Self::SetMode => "SET_MODE",
            Self::ReadChunk => "READ_CHUNK",
            Self::EraseStorage => "ERASE_STORAGE",
            Self::GetLayerMap => "GET_LAYER_MAP",
            Self::SetLayerMap => "SET_LAYER_MAP",
        }
    }

    #[must_use]
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0x01 => Self::GetInfo,
            0x02 => Self::WriteChunk,
            0x03 => Self::Commit,
            0x04 => Self::SetMode,
            0x05 => Self::ReadChunk,
            0x08 => Self::EraseStorage,
            0x09 => Self::GetLayerMap,
            0x0A => Self::SetLayerMap,
            _ => return None,
        })
    }

    /// VIA command the request travels in: queries use `get_value`.
    fn via_cmd(self) -> u8 {
        match self {
            Self::GetInfo | Self::ReadChunk | Self::GetLayerMap => command::CUSTOM_GET_VALUE,
            _ => command::CUSTOM_SET_VALUE,
        }
    }
}

/// Host-side sequence numbers, echoed by the firmware (wrapping).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seq(u8);

impl Seq {
    #[must_use]
    pub fn new(first: u8) -> Self {
        Self(first)
    }

    /// Returns the current number and advances.
    pub fn take(&mut self) -> u8 {
        let v = self.0;
        self.0 = self.0.wrapping_add(1);
        v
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

impl Mode {
    #[must_use]
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0x00 => Self::Firmware,
            0x01 => Self::Off,
            0x02 => Self::Slot,
            _ => return None,
        })
    }
}

/// What the display shows at power-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boot {
    /// The keymap's default image (logo or placeholder).
    Default,
    /// Blank.
    Off,
    /// A stored slot.
    Slot(u8),
}

impl Boot {
    fn mode_and_slot(self) -> (Mode, u8) {
        match self {
            Self::Default => (Mode::Firmware, 0),
            Self::Off => (Mode::Off, 0),
            Self::Slot(n) => (Mode::Slot, n),
        }
    }
}

impl fmt::Display for Boot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("default image"),
            Self::Off => f.write_str("blank"),
            Self::Slot(n) => write!(f, "slot {n}"),
        }
    }
}

/// What a storage command did (response bytes 26..29).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteReport {
    /// `false`: the flash already held exactly this, nothing was written.
    pub written: bool,
    /// How long the keyboard was blocked by the flash write(s).
    pub ms: u32,
}

impl WriteReport {
    fn add(&mut self, other: Self) {
        self.written |= other.written;
        self.ms += other.ms;
    }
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
    /// Startup mode (`Mode` as `u8`) stored in flash; 0 without storage.
    pub boot_mode: u8,
    pub boot_slot: u8,
    /// Bit n: slot n holds a stored frame.
    pub stored_slots: u16,
    /// Duration of the last flash write since power-up, 0 if none.
    pub last_write_ms: u16,
}

impl DisplayInfo {
    /// Bytes of one frame: `width × ceil(height / 8)`.
    #[must_use]
    pub fn frame_size(&self) -> usize {
        ssd1306::encoded_len(u32::from(self.width), u32::from(self.height))
    }

    /// Whether the module can keep frames across power cycles.
    #[must_use]
    pub fn has_persistent_storage(&self) -> bool {
        self.capabilities & capability::PERSISTENT_STORAGE != 0
    }

    /// The startup choice stored on the device.
    #[must_use]
    pub fn boot(&self) -> Boot {
        match Mode::from_u8(self.boot_mode) {
            Some(Mode::Off) => Boot::Off,
            Some(Mode::Slot) => Boot::Slot(self.boot_slot),
            _ => Boot::Default,
        }
    }

    /// Whether `slot` holds a stored frame.
    #[must_use]
    pub fn is_stored(&self, slot: u8) -> bool {
        slot < 16 && self.stored_slots & (1 << slot) != 0
    }

    /// Bytes of storage in use and in total (0, 0 without storage).
    #[must_use]
    pub fn storage_usage(&self) -> (u32, u32) {
        if !self.has_persistent_storage() {
            return (0, 0);
        }
        (
            self.stored_slots.count_ones() * self.slot_size,
            u32::from(self.slot_count) * self.slot_size,
        )
    }

    /// Whether the module shows a slot per layer (`GET_LAYER_MAP`).
    #[must_use]
    pub fn has_layer_map(&self) -> bool {
        self.proto_minor >= 3 && self.capabilities & capability::LAYER_MAP != 0
    }

    /// Checks that this host can drive the display: a protocol version it
    /// knows (exactly, while it is a draft), SSD1306 pages, panel not rotated
    /// relative to the buffer, at least one slot that holds a frame.
    pub fn check_supported(&self) -> Result<()> {
        let unsupported = |why: String| Err(Error::DisplayUnsupported(why));
        let (major, minor) = PROTO_VERSION;
        let known = (PROTO_MIN_MINOR..=minor).contains(&self.proto_minor);
        if self.proto_major != major || (major == 0 && !known) {
            return unsupported(format!(
                "protocol {}.{}, this app speaks {major}.{PROTO_MIN_MINOR} to {major}.{minor}",
                self.proto_major, self.proto_minor
            ));
        }
        if self.pixel_format != PIXEL_FORMAT_SSD1306 {
            return unsupported(format!("pixel format 0x{:02X}", self.pixel_format));
        }
        // TODO: rotated panels. The direction of `rotation` is not pinned
        // down yet, and no firmware reports anything but 0.
        if self.rotation != 0 {
            return unsupported(format!("panel rotation {}", self.rotation));
        }
        if self.slot_count == 0 || (self.slot_size as usize) < self.frame_size() {
            return unsupported("no slot large enough for a frame".into());
        }
        if self.max_chunk == 0 {
            return unsupported("max_chunk is 0".into());
        }
        Ok(())
    }

    /// Encodes `frame` for this display; it must be exactly `width × height`.
    pub fn encode_frame(&self, frame: &Frame) -> Result<Vec<u8>> {
        self.check_supported()?;
        let (w, h) = (u32::from(self.width), u32::from(self.height));
        if (frame.width(), frame.height()) != (w, h) {
            return Err(Error::DisplayUnsupported(format!(
                "frame is {}×{}, the display needs {w}×{h}",
                frame.width(),
                frame.height()
            )));
        }
        Ok(ssd1306::encode_ssd1306_pages(frame))
    }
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

/// Header of a request: VIA command, channel, command, pending status, seq.
fn request(channel: u8, seq: u8, cmd: Command) -> Report {
    let mut r = [0; REPORT_SIZE];
    r[offset::VIA_CMD] = cmd.via_cmd();
    r[offset::CHANNEL] = channel;
    r[offset::CMD] = cmd as u8;
    r[offset::STATUS] = STATUS_PENDING;
    r[offset::SEQ] = seq;
    r
}

fn put_u24(r: &mut Report, at: usize, v: u32) {
    r[at..at + 3].copy_from_slice(&v.to_le_bytes()[..3]);
}

/// `GET_INFO` request (read-only, `via_cmd = 0x08`).
#[must_use]
pub fn get_info_request(channel: u8, seq: u8) -> Report {
    request(channel, seq, Command::GetInfo)
}

/// `WRITE_CHUNK` request: `data` (1..=20 bytes) at `offset` of the staging
/// buffer of `slot`, with its CRC-16.
pub fn write_chunk_request(
    channel: u8,
    seq: u8,
    slot: u8,
    offset: u32,
    data: &[u8],
) -> Result<Report> {
    if data.is_empty() || data.len() > CHUNK_DATA_MAX {
        return Err(Error::InvalidOption("chunk must hold 1 to 20 bytes"));
    }
    if offset > 0x00FF_FFFF {
        return Err(Error::InvalidOption("chunk offset does not fit in 24 bits"));
    }
    let mut r = request(channel, seq, Command::WriteChunk);
    r[5] = slot;
    put_u24(&mut r, 6, offset);
    #[expect(clippy::cast_possible_truncation, reason = "checked above: <= 20")]
    let len = data.len() as u8;
    r[9] = len;
    r[10..12].copy_from_slice(&checksum::crc16_ccitt_false(data).to_le_bytes());
    r[12..12 + data.len()].copy_from_slice(data);
    Ok(r)
}

/// `COMMIT` request for the first `length` bytes of the staging buffer.
pub fn commit_request(
    channel: u8,
    seq: u8,
    slot: u8,
    length: u32,
    crc32: u32,
    flags: u8,
) -> Result<Report> {
    if length == 0 || length > 0x00FF_FFFF {
        return Err(Error::InvalidOption("commit length must fit in 24 bits"));
    }
    let mut r = request(channel, seq, Command::Commit);
    r[5] = slot;
    put_u24(&mut r, 6, length);
    r[9..13].copy_from_slice(&crc32.to_le_bytes());
    r[13] = flags;
    Ok(r)
}

/// `SET_MODE` request. `frame_ms` only matters for animated slots;
/// [`set_mode_flag::PERSIST`] in `flags` also stores it as the startup choice.
#[must_use]
pub fn set_mode_request(
    channel: u8,
    seq: u8,
    mode: Mode,
    slot: u8,
    frame_ms: u16,
    flags: u8,
) -> Report {
    let mut r = request(channel, seq, Command::SetMode);
    r[5] = mode as u8;
    r[6] = slot;
    r[7..9].copy_from_slice(&frame_ms.to_le_bytes());
    r[9] = flags;
    r
}

/// `READ_CHUNK` request: `len` (1..=20) bytes at `offset` of `slot`.
pub fn read_chunk_request(
    channel: u8,
    seq: u8,
    slot: u8,
    offset: u32,
    len: u8,
    source: Source,
) -> Result<Report> {
    if len == 0 || usize::from(len) > CHUNK_DATA_MAX {
        return Err(Error::InvalidOption("chunk must hold 1 to 20 bytes"));
    }
    if offset > 0x00FF_FFFF {
        return Err(Error::InvalidOption("chunk offset does not fit in 24 bits"));
    }
    let mut r = request(channel, seq, Command::ReadChunk);
    r[5] = slot;
    put_u24(&mut r, 6, offset);
    r[9] = len;
    r[10] = source as u8;
    Ok(r)
}

/// The data of a successful `READ_CHUNK` response to `req`, if its CRC-16
/// matches (`None`: corrupted on the way, read it again).
#[must_use]
pub fn read_chunk_data<'a>(req: &Report, resp: &'a Report) -> Option<&'a [u8]> {
    let len = usize::from(req[9]).min(CHUNK_DATA_MAX);
    let data = &resp[12..12 + len];
    (u16_le(resp, 10) == checksum::crc16_ccitt_false(data)).then_some(data)
}

/// `ERASE_STORAGE` request: wipes every stored frame and the startup choice.
#[must_use]
pub fn erase_storage_request(channel: u8, seq: u8) -> Report {
    let mut r = request(channel, seq, Command::EraseStorage);
    r[5..9].copy_from_slice(&ERASE_KEY);
    r
}

/// The layer → slot map (`GET_LAYER_MAP` response). Layer 0 never has a
/// slot: it shows the base image (the startup choice).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerMap {
    /// Highest active layer on the keyboard right now.
    pub active_layer: u8,
    /// Slot on screen because of the active layer, if any.
    pub layer_slot: Option<u8>,
    /// Slot of each layer the map covers (index = layer).
    pub slots: Vec<Option<u8>>,
}

impl LayerMap {
    /// Slot of `layer`; `None` for no slot or a layer past the map.
    #[must_use]
    pub fn slot(&self, layer: u8) -> Option<u8> {
        self.slots.get(usize::from(layer)).copied().flatten()
    }
}

/// `GET_LAYER_MAP` request (read-only).
#[must_use]
pub fn get_layer_map_request(channel: u8, seq: u8) -> Report {
    request(channel, seq, Command::GetLayerMap)
}

/// `SET_LAYER_MAP` request: `slot` (`None`: no slot) for `layer`; with
/// [`set_layer_flag::PERSIST`] the entry is also stored in flash.
#[must_use]
pub fn set_layer_map_request(
    channel: u8,
    seq: u8,
    layer: u8,
    slot: Option<u8>,
    flags: u8,
) -> Report {
    let mut r = request(channel, seq, Command::SetLayerMap);
    r[5] = layer;
    r[6] = slot.unwrap_or(NO_SLOT);
    r[7] = flags;
    r
}

/// Parses a successful `GET_LAYER_MAP` response: byte 5 map size (≤ 16),
/// 6 active layer, 7 slot shown because of it, 8.. one slot per layer.
#[must_use]
pub fn parse_layer_map(resp: &Report) -> LayerMap {
    let opt = |b: u8| (b != NO_SLOT).then_some(b);
    let size = usize::from(resp[5]).min(REPORT_SIZE - 8);
    LayerMap {
        active_layer: resp[6],
        layer_slot: opt(resp[7]),
        slots: resp[8..8 + size].iter().map(|&b| opt(b)).collect(),
    }
}

/// Whether `req` may write the flash (and so take longer to answer).
#[must_use]
pub fn writes_storage(req: &Report) -> bool {
    match Command::from_u8(req[offset::CMD]) {
        Some(Command::Commit) => req[13] & commit_flag::PERSIST != 0,
        Some(Command::SetMode) => req[9] & set_mode_flag::PERSIST != 0,
        Some(Command::EraseStorage) => true,
        Some(Command::SetLayerMap) => req[7] & set_layer_flag::PERSIST != 0,
        _ => false,
    }
}

/// The write report of a successful response to a [`writes_storage`] request.
#[must_use]
pub fn write_report(resp: &Report) -> WriteReport {
    WriteReport {
        written: resp[26] != 0,
        ms: u32::from(u16_le(resp, 27)),
    }
}

/// Whether `resp` answers `req`: same command, channel and sequence number,
/// and the VIA command echoed or replaced by `id_unhandled`.
#[must_use]
pub fn is_response(req: &Report, resp: &Report) -> bool {
    (resp[offset::VIA_CMD] == req[offset::VIA_CMD] || resp[offset::VIA_CMD] == command::UNHANDLED)
        && resp[offset::CHANNEL] == req[offset::CHANNEL]
        && resp[offset::CMD] == req[offset::CMD]
        && resp[offset::SEQ] == req[offset::SEQ]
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
        boot_mode: resp[26],
        boot_slot: resp[27],
        stored_slots: u16_le(resp, 28),
        last_write_ms: u16_le(resp, 30),
    })
}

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
        // docs/protocol.md, "Example": module 0.2.0 on khor_mtt.
        let resp = report(&[
            0x08, 0x4B, 0x01, 0x00, 0x01, 0x00, 0x02, 0x80, 0x00, 0x20, 0x00, 0x00, 0x01, 0x08,
            0x00, 0x02, 0x00, 0x00, 0x14, 0x01, 0x00, 0x00, 0x02, 0x00, 0x02, 0x03, 0x02, 0x03,
            0x09, 0x00, 0x30, 0x00,
        ]);
        assert!(is_get_info_response(&resp, DEFAULT_CHANNEL, 1));
        let InfoResponse::Info(info) = parse_get_info(&resp) else {
            panic!("expected info");
        };
        assert_eq!((info.proto_major, info.proto_minor), (0, 2));
        assert_eq!((info.width, info.height), (128, 32));
        assert_eq!(info.pixel_format, 1);
        assert_eq!((info.slot_count, info.slot_size), (8, 512));
        assert_eq!(info.max_chunk, 20);
        assert_eq!(info.capabilities, capability::PERSISTENT_STORAGE);
        assert_eq!(info.module_version, (0, 2, 0));
        assert_eq!((info.mode, info.active_slot), (Mode::Slot as u8, 3));
        assert_eq!(info.boot(), Boot::Slot(3));
        assert_eq!(info.stored_slots, 0b1001);
        assert_eq!(info.last_write_ms, 48);
        info.check_supported().unwrap();
    }

    #[test]
    fn parses_storage_fields() {
        let mut resp = info_128x32_report();
        resp[19] = 0x01; // persistent storage
        resp[13] = 8;
        resp[26] = Mode::Slot as u8;
        resp[27] = 3;
        resp[28..30].copy_from_slice(&0b1000_1001u16.to_le_bytes());
        resp[30..32].copy_from_slice(&47u16.to_le_bytes());
        let InfoResponse::Info(info) = parse_get_info(&resp) else {
            panic!("expected info");
        };
        assert!(info.has_persistent_storage());
        assert_eq!(info.boot(), Boot::Slot(3));
        assert!(info.is_stored(0) && info.is_stored(3) && info.is_stored(7));
        assert!(!info.is_stored(1) && !info.is_stored(20));
        assert_eq!(info.storage_usage(), (3 * 512, 8 * 512));
        assert_eq!(info.last_write_ms, 47);
    }

    #[test]
    fn storage_request_layouts() {
        let r = read_chunk_request(DEFAULT_CHANNEL, 5, 2, 0x0100, 20, Source::Storage).unwrap();
        assert_eq!(
            &r[..11],
            &[0x08, 0x4B, 0x05, 0xFF, 5, 2, 0x00, 0x01, 0x00, 20, 0x01]
        );
        assert!(read_chunk_request(DEFAULT_CHANNEL, 5, 0, 0, 21, Source::Ram).is_err());
        let r = erase_storage_request(DEFAULT_CHANNEL, 6);
        assert_eq!(
            &r[..9],
            &[0x07, 0x4B, 0x08, 0xFF, 6, b'E', b'R', b'A', b'S']
        );
        assert!(writes_storage(&r));
        let r = set_mode_request(DEFAULT_CHANNEL, 7, Mode::Slot, 1, 0, set_mode_flag::PERSIST);
        assert_eq!(r[9], 1);
        assert!(writes_storage(&r));
        assert!(!writes_storage(&set_mode_request(
            DEFAULT_CHANNEL,
            7,
            Mode::Slot,
            1,
            0,
            0
        )));
        let r = commit_request(DEFAULT_CHANNEL, 8, 0, 512, 0, commit_flag::PERSIST).unwrap();
        assert!(writes_storage(&r));
    }

    #[test]
    fn read_chunk_response() {
        let req = read_chunk_request(DEFAULT_CHANNEL, 1, 0, 0, 9, Source::Ram).unwrap();
        let mut resp = req;
        resp[offset::STATUS] = 0;
        resp[10..12].copy_from_slice(&0x29B1u16.to_le_bytes());
        resp[12..21].copy_from_slice(b"123456789");
        assert_eq!(read_chunk_data(&req, &resp), Some(&b"123456789"[..]));
        resp[12] ^= 1;
        assert_eq!(read_chunk_data(&req, &resp), None);
    }

    #[test]
    fn write_report_layout() {
        let mut resp = [0; REPORT_SIZE];
        resp[26] = 1;
        resp[27..29].copy_from_slice(&300u16.to_le_bytes());
        assert_eq!(
            write_report(&resp),
            WriteReport {
                written: true,
                ms: 300
            }
        );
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
    fn write_chunk_layout() {
        let r = write_chunk_request(DEFAULT_CHANNEL, 9, 0, 0x01_0203, b"123456789").unwrap();
        assert_eq!(
            &r[..12],
            &[
                0x07, 0x4B, 0x02, 0xFF, 9, 0, 0x03, 0x02, 0x01, 9, 0xB1, 0x29
            ]
        );
        assert_eq!(&r[12..21], b"123456789");
        assert!(r[21..].iter().all(|&b| b == 0));
        assert!(write_chunk_request(DEFAULT_CHANNEL, 0, 0, 0, &[]).is_err());
        assert!(write_chunk_request(DEFAULT_CHANNEL, 0, 0, 0, &[0; 21]).is_err());
        assert!(write_chunk_request(DEFAULT_CHANNEL, 0, 0, 1 << 24, &[0]).is_err());
    }

    #[test]
    fn commit_and_set_mode_layout() {
        let r = commit_request(DEFAULT_CHANNEL, 2, 0, 512, 0xCBF4_3926, commit_flag::SHOW).unwrap();
        assert_eq!(
            &r[..14],
            &[
                0x07, 0x4B, 0x03, 0xFF, 2, 0, 0x00, 0x02, 0x00, 0x26, 0x39, 0xF4, 0xCB, 0x02
            ]
        );
        let r = set_mode_request(DEFAULT_CHANNEL, 3, Mode::Slot, 1, 0x0102, 0);
        assert_eq!(
            &r[..10],
            &[0x07, 0x4B, 0x04, 0xFF, 3, 0x02, 1, 0x02, 0x01, 0]
        );
    }

    #[test]
    fn response_matching() {
        let req = set_mode_request(DEFAULT_CHANNEL, 3, Mode::Firmware, 0, 0, 0);
        let mut resp = req;
        resp[offset::STATUS] = 0;
        assert!(is_response(&req, &resp));
        resp[offset::VIA_CMD] = command::UNHANDLED;
        assert!(is_response(&req, &resp));
        resp[offset::SEQ] = 4;
        assert!(!is_response(&req, &resp));
        // A GET_INFO answer for another program is not ours.
        assert!(!is_response(&req, &get_info_request(DEFAULT_CHANNEL, 3)));
    }

    #[test]
    fn status_names() {
        assert_eq!(StatusCode(0x05).to_string(), "CRC_MISMATCH (0x05)");
        assert_eq!(StatusCode(0x42).to_string(), "unknown status 0x42");
    }

    fn info_128x32_report() -> Report {
        report(&[
            0x08, 0x4B, 0x01, 0x00, 0x01, 0x00, 0x02, 0x80, 0x00, 0x20, 0x00, 0x00, 0x01, 0x01,
            0x00, 0x02, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
        ])
    }

    fn info_128x32() -> DisplayInfo {
        let InfoResponse::Info(info) = parse_get_info(&info_128x32_report()) else {
            panic!("expected info");
        };
        info
    }

    #[test]
    fn encodes_frames_for_the_display() {
        let info = info_128x32();
        assert_eq!(info.frame_size(), 512);
        assert!(!info.has_persistent_storage());
        info.check_supported().unwrap();
        let mut frame = Frame::new(128, 32).unwrap();
        frame.set(0, 9, true);
        let bytes = info.encode_frame(&frame).unwrap();
        assert_eq!(bytes.len(), 512);
        assert_eq!(bytes[128], 0x02);
        assert!(info.encode_frame(&Frame::new(64, 32).unwrap()).is_err());
    }

    #[test]
    fn refuses_unsupported_displays() {
        let base = info_128x32();
        for bad in [
            DisplayInfo {
                proto_major: 1,
                ..base.clone()
            },
            DisplayInfo {
                proto_minor: 1,
                ..base.clone()
            },
            DisplayInfo {
                proto_minor: 4,
                ..base.clone()
            },
            DisplayInfo {
                pixel_format: 2,
                ..base.clone()
            },
            DisplayInfo {
                rotation: 1,
                ..base.clone()
            },
            DisplayInfo {
                slot_size: 100,
                ..base.clone()
            },
            DisplayInfo {
                max_chunk: 0,
                ..base.clone()
            },
        ] {
            assert!(matches!(
                bad.check_supported(),
                Err(Error::DisplayUnsupported(_))
            ));
        }
    }

    #[test]
    fn layer_map_layouts() {
        let r = set_layer_map_request(DEFAULT_CHANNEL, 4, 1, Some(2), set_layer_flag::PERSIST);
        assert_eq!(&r[..8], &[0x07, 0x4B, 0x0A, 0xFF, 4, 1, 2, 1]);
        assert!(writes_storage(&r));
        let r = set_layer_map_request(DEFAULT_CHANNEL, 4, 3, None, 0);
        assert_eq!(r[6], NO_SLOT);
        assert!(!writes_storage(&r));
        let r = get_layer_map_request(DEFAULT_CHANNEL, 5);
        assert_eq!(&r[..5], &[0x08, 0x4B, 0x09, 0xFF, 5]);

        let mut resp = r;
        resp[3] = 0;
        resp[5] = 16;
        resp[6] = 1;
        resp[7] = 2;
        resp[8..24].fill(NO_SLOT);
        resp[9] = 2;
        let map = parse_layer_map(&resp);
        assert_eq!(map.active_layer, 1);
        assert_eq!(map.layer_slot, Some(2));
        assert_eq!(map.slots.len(), 16);
        assert_eq!(
            (map.slot(0), map.slot(1), map.slot(40)),
            (None, Some(2), None)
        );
    }

    #[test]
    fn protocol_0_2_still_supported() {
        let mut info = info_128x32();
        info.capabilities = capability::LAYER_MAP;
        info.check_supported().unwrap();
        assert!(!info.has_layer_map()); // 0.2 has no layer map
        info.proto_minor = 3;
        info.check_supported().unwrap();
        assert!(info.has_layer_map());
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
