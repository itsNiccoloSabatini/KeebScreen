// SPDX-License-Identifier: GPL-2.0-or-later

//! A fake `keebscreen` firmware module for tests: the same rules as
//! `firmware/modules/keebscreen/keebscreen.c` (8 slots of one 128×32 frame,
//! with storage), behind vial-qmk's VIA dispatcher, with knobs to inject
//! transport and storage faults.

use std::collections::VecDeque;
use std::time::Duration;

use super::{
    Command, DEFAULT_CHANNEL, DisplayInfo, ERASE_KEY, InfoResponse, Mode, NO_SLOT, Status,
    capability, commit_flag, offset, parse_get_info, set_layer_flag, set_mode_flag,
};
use crate::checksum::{crc16_ccitt_false, crc32_iso_hdlc};
use crate::transport::{REPORT_SIZE, Report, Transport};
use crate::via::command;
use crate::{Error, Result};

const WIDTH: u16 = 128;
const HEIGHT: u16 = 32;
const FRAME: usize = 512;
const MAX_CHUNK: u8 = 20;
pub const SLOTS: u8 = 8;
const SLOTS_N: usize = SLOTS as usize;
const LAYERS: usize = 16;
/// Fake timing of one sector write (erase + program), as reported.
pub const WRITE_MS: u16 = 48;

type Buf = [u8; FRAME];

/// What survives a power cycle.
#[derive(Clone, Default)]
pub struct Flash {
    pub slots: [Option<Buf>; SLOTS_N],
    /// Startup mode and slot; `None`: no header (keymap default).
    pub boot: Option<(u8, u8)>,
    /// Stored layer map.
    pub layers: [Option<u8>; LAYERS],
}

#[expect(clippy::struct_excessive_bools, reason = "independent fault knobs")]
pub struct FakeFirmware {
    pending: VecDeque<Report>,
    staging: Buf,
    ram: [Option<Buf>; SLOTS_N],
    pub flash: Flash,
    pub mode: u8,
    pub active_slot: u8,
    /// RAM layer map.
    pub layers: [Option<u8>; LAYERS],
    /// Highest active layer (set by the test, as a held `MO()`).
    pub layer: u8,
    /// Reported protocol minor (2: module 0.2, no layer map).
    pub proto_minor: u8,
    last_write_ms: u16,
    /// Flash writes done (sectors erased), to check previews never write.
    pub sector_writes: u32,
    /// `false`: firmware without the module (`id_unhandled`).
    pub installed: bool,
    /// `false`: firmware built without a storage region.
    pub storage: bool,
    /// Flash writes don't stick (`STORAGE_ERROR`).
    pub worn_out: bool,
    /// Flip a data bit in this many `WRITE_CHUNK`s before the firmware sees them.
    pub corrupt_chunks: u32,
    /// Flip a data bit in this many `READ_CHUNK` answers.
    pub corrupt_reads: u32,
    /// Swallow this many answers.
    pub drop_answers: u32,
    /// Echo this many requests unprocessed, as during a Vial unlock.
    pub unlock_echoes: u32,
    /// Queue an unrelated report (another program's VIA traffic) before each answer.
    pub noise: bool,
    /// The keyboard is unplugged after this many more reports.
    pub unplug_after: Option<u32>,
}

impl FakeFirmware {
    pub fn new() -> Self {
        Self::with_flash(Flash::default())
    }

    /// Powers up with `flash` as left by a previous run.
    pub fn with_flash(flash: Flash) -> Self {
        let mut fw = Self {
            pending: VecDeque::new(),
            staging: [0; FRAME],
            ram: flash.slots,
            layers: flash.layers,
            flash,
            layer: 0,
            proto_minor: 3,
            mode: Mode::Firmware as u8,
            active_slot: 0,
            last_write_ms: 0,
            sector_writes: 0,
            installed: true,
            storage: true,
            worn_out: false,
            corrupt_chunks: 0,
            corrupt_reads: 0,
            drop_answers: 0,
            unlock_echoes: 0,
            noise: false,
            unplug_after: None,
        };
        if let Some((mode, slot)) = fw.flash.boot {
            fw.mode = mode;
            fw.active_slot = slot;
        }
        fw
    }

    /// Unplug and plug back in: RAM is lost, the flash stays.
    pub fn power_cycle(self) -> Self {
        Self::with_flash(self.flash)
    }

    /// What the module draws, `None` in FIRMWARE mode (the keymap draws).
    /// The active layer's slot wins (simplified: no "explicit mode" rule).
    pub fn screen(&self) -> Option<&[u8]> {
        if let Some(slot) = self.layer_slot() {
            return self.ram[usize::from(slot)].as_ref().map(<Buf>::as_slice);
        }
        if self.mode == Mode::Slot as u8 {
            self.ram[usize::from(self.active_slot)]
                .as_ref()
                .map(<Buf>::as_slice)
        } else {
            None
        }
    }

    fn layer_slot(&self) -> Option<u8> {
        // Layer 0 shows the base image.
        (self.layer > 0).then_some(())?;
        self.layers
            .get(usize::from(self.layer))
            .copied()
            .flatten()
            .filter(|&s| self.ram[usize::from(s)].is_some())
    }

    /// The `GET_INFO` this firmware answers.
    pub fn info(&self) -> DisplayInfo {
        let mut r = super::get_info_request(DEFAULT_CHANNEL, 0);
        r[offset::STATUS] = self.get_info(&mut r) as u8;
        match parse_get_info(&r) {
            InfoResponse::Info(info) => info,
            other => panic!("fake firmware: {other:?}"),
        }
    }

    /// vial-qmk's `raw_hid_receive()` for `0x07`/`0x08`, then the module.
    fn answer(&mut self, r: &mut Report) {
        let ours = matches!(
            r[offset::VIA_CMD],
            command::CUSTOM_SET_VALUE | command::CUSTOM_GET_VALUE
        ) && r[offset::CHANNEL] == DEFAULT_CHANNEL;
        if !ours || !self.installed {
            r[offset::VIA_CMD] = command::UNHANDLED;
            return;
        }
        let status = match Command::from_u8(r[offset::CMD]) {
            Some(Command::GetInfo) => self.get_info(r),
            Some(Command::WriteChunk) => self.write_chunk(r),
            Some(Command::Commit) => self.commit(r),
            Some(Command::SetMode) => self.set_mode(r),
            Some(Command::ReadChunk) => self.read_chunk(r),
            Some(Command::EraseStorage) => self.erase(r),
            Some(Command::GetLayerMap) if self.proto_minor >= 3 => self.get_layer_map(r),
            Some(Command::SetLayerMap) if self.proto_minor >= 3 => self.set_layer_map(r),
            _ => Status::UnknownCommand,
        };
        r[offset::STATUS] = status as u8;
    }

    fn stored_mask(&self) -> u16 {
        (0..SLOTS_N)
            .filter(|&i| self.flash.slots[i].is_some())
            .fold(0, |m, i| m | 1 << i)
    }

    fn get_info(&self, r: &mut Report) -> Status {
        r[5..].fill(0);
        r[6] = self.proto_minor;
        r[7..9].copy_from_slice(&WIDTH.to_le_bytes());
        r[9..11].copy_from_slice(&HEIGHT.to_le_bytes());
        r[12] = super::PIXEL_FORMAT_SSD1306;
        r[13] = SLOTS;
        r[14..18].copy_from_slice(&u32::try_from(FRAME).unwrap_or(0).to_le_bytes());
        r[18] = MAX_CHUNK;
        let mut caps = if self.proto_minor >= 3 {
            capability::LAYER_MAP
        } else {
            0
        };
        if self.storage {
            caps |= capability::PERSISTENT_STORAGE;
        }
        r[19..21].copy_from_slice(&caps.to_le_bytes());
        r[21..24].copy_from_slice(&[0, self.proto_minor, 0]);
        r[24] = self.mode;
        r[25] = self.active_slot;
        if self.storage {
            let (mode, slot) = self.flash.boot.unwrap_or((0, 0));
            r[26] = mode;
            r[27] = slot;
            r[28..30].copy_from_slice(&self.stored_mask().to_le_bytes());
            r[30..32].copy_from_slice(&self.last_write_ms.to_le_bytes());
        }
        Status::Ok
    }

    fn slot(r: &Report) -> Option<usize> {
        let s = usize::from(r[5]);
        (s < SLOTS_N).then_some(s)
    }

    fn write_chunk(&mut self, r: &Report) -> Status {
        let offset = usize::from(r[6]) | usize::from(r[7]) << 8 | usize::from(r[8]) << 16;
        let len = usize::from(r[9]);
        let crc = u16::from_le_bytes([r[10], r[11]]);
        if Self::slot(r).is_none() {
            return Status::BadSlot;
        }
        if len == 0 || len > usize::from(MAX_CHUNK) {
            return Status::BadLength;
        }
        if offset + len > FRAME {
            return Status::OutOfRange;
        }
        let data = &r[12..12 + len];
        if crc16_ccitt_false(data) != crc {
            return Status::CrcMismatch;
        }
        self.staging[offset..offset + len].copy_from_slice(data);
        Status::Ok
    }

    fn report_write(&mut self, r: &mut Report, written: bool) {
        r[26] = u8::from(written);
        let ms = if written { WRITE_MS } else { 0 };
        r[27..29].copy_from_slice(&ms.to_le_bytes());
        if written {
            self.sector_writes += 1;
            self.last_write_ms = ms;
        }
    }

    fn commit(&mut self, r: &mut Report) -> Status {
        let length = usize::from(r[6]) | usize::from(r[7]) << 8 | usize::from(r[8]) << 16;
        let crc = u32::from_le_bytes([r[9], r[10], r[11], r[12]]);
        let flags = r[13];
        let Some(slot) = Self::slot(r) else {
            return Status::BadSlot;
        };
        if length == 0 || length > FRAME || !length.is_multiple_of(FRAME) {
            return Status::BadLength;
        }
        let known = commit_flag::SHOW
            | if self.storage {
                commit_flag::PERSIST
            } else {
                0
            };
        if flags & !known != 0 {
            return Status::Unsupported;
        }
        if crc32_iso_hdlc(&self.staging[..length]) != crc {
            return Status::CrcMismatch;
        }
        self.ram[slot] = Some(self.staging);
        if flags & commit_flag::PERSIST != 0 {
            let same = self.flash.slots[slot] == Some(self.staging);
            self.report_write(r, !same);
            if !same {
                self.flash.slots[slot] = (!self.worn_out).then_some(self.staging);
            }
            if self.worn_out {
                return Status::StorageError;
            }
        }
        if flags & commit_flag::SHOW != 0 {
            self.mode = Mode::Slot as u8;
            self.active_slot = r[5];
        }
        Status::Ok
    }

    fn set_mode(&mut self, r: &mut Report) -> Status {
        let flags = r[9];
        let known = if self.storage {
            set_mode_flag::PERSIST
        } else {
            0
        };
        if flags & !known != 0 {
            return Status::Unsupported;
        }
        let (mode, slot) = (r[5], r[6]);
        let slot = match Mode::from_u8(mode) {
            Some(Mode::Firmware | Mode::Off) => self.active_slot,
            Some(Mode::Slot) => match self.ram.get(usize::from(slot)) {
                None => return Status::BadSlot,
                Some(None) => return Status::EmptySlot,
                Some(Some(_)) => slot,
            },
            None => return Status::Unsupported,
        };
        if flags & set_mode_flag::PERSIST != 0 {
            if mode == Mode::Slot as u8 && self.flash.slots[usize::from(slot)].is_none() {
                return Status::EmptySlot;
            }
            let boot = (mode, if mode == Mode::Slot as u8 { slot } else { 0 });
            let same = self.flash.boot == Some(boot) || (mode == 0 && self.flash.boot.is_none());
            self.report_write(r, !same);
            if !same && !self.worn_out {
                self.flash.boot = Some(boot);
            }
            if self.worn_out && !same {
                return Status::StorageError;
            }
        }
        self.mode = mode;
        self.active_slot = slot;
        Status::Ok
    }

    fn read_chunk(&mut self, r: &mut Report) -> Status {
        let offset = usize::from(r[6]) | usize::from(r[7]) << 8 | usize::from(r[8]) << 16;
        let len = usize::from(r[9]);
        let Some(slot) = Self::slot(r) else {
            return Status::BadSlot;
        };
        if len == 0 || len > usize::from(MAX_CHUNK) {
            return Status::BadLength;
        }
        if offset + len > FRAME {
            return Status::OutOfRange;
        }
        let data = match r[10] {
            0 => self.ram[slot],
            1 if self.storage => self.flash.slots[slot],
            _ => return Status::Unsupported,
        };
        let Some(data) = data else {
            return Status::EmptySlot;
        };
        r[10..].fill(0);
        let part = &data[offset..offset + len];
        r[10..12].copy_from_slice(&crc16_ccitt_false(part).to_le_bytes());
        r[12..12 + len].copy_from_slice(part);
        if self.corrupt_reads > 0 {
            self.corrupt_reads -= 1;
            r[12] ^= 0x01;
        }
        Status::Ok
    }

    fn get_layer_map(&self, r: &mut Report) -> Status {
        r[5..].fill(0);
        r[5] = 16;
        r[6] = self.layer;
        r[7] = self.layer_slot().unwrap_or(NO_SLOT);
        for (i, s) in self.layers.iter().enumerate() {
            r[8 + i] = s.unwrap_or(NO_SLOT);
        }
        Status::Ok
    }

    fn set_layer_map(&mut self, r: &mut Report) -> Status {
        let (layer, slot, flags) = (usize::from(r[5]), r[6], r[7]);
        let known = if self.storage {
            set_layer_flag::PERSIST
        } else {
            0
        };
        if flags & !known != 0 {
            return Status::Unsupported;
        }
        if layer == 0 || layer >= LAYERS {
            return Status::OutOfRange;
        }
        let slot = (slot != NO_SLOT).then_some(slot);
        if let Some(s) = slot {
            match self.ram.get(usize::from(s)) {
                None => return Status::BadSlot,
                Some(None) => return Status::EmptySlot,
                Some(Some(_)) => {}
            }
        }
        if flags & set_layer_flag::PERSIST != 0 {
            if slot.is_some_and(|s| self.flash.slots[usize::from(s)].is_none()) {
                return Status::EmptySlot;
            }
            let same = self.flash.layers[layer] == slot;
            self.report_write(r, !same);
            if !same {
                if self.worn_out {
                    return Status::StorageError;
                }
                self.flash.layers[layer] = slot;
            }
        }
        self.layers[layer] = slot;
        Status::Ok
    }

    fn erase(&mut self, r: &mut Report) -> Status {
        if r[5..9] != ERASE_KEY || !self.storage {
            return Status::Unsupported;
        }
        let dirty = self.flash.boot.is_some()
            || self.stored_mask() != 0
            || self.flash.layers.iter().any(Option::is_some);
        self.flash = Flash::default();
        self.report_write(r, dirty);
        Status::Ok
    }
}

impl Transport for FakeFirmware {
    fn write(&mut self, report: &Report) -> Result<()> {
        if let Some(n) = &mut self.unplug_after {
            if *n == 0 {
                return Err(Error::Hid("device disconnected".into()));
            }
            *n -= 1;
        }
        let mut r = *report;
        if self.noise {
            let mut other = [0; REPORT_SIZE];
            other[0] = command::GET_PROTOCOL_VERSION;
            other[2] = 9;
            self.pending.push_back(other);
        }
        if self.unlock_echoes > 0 {
            self.unlock_echoes -= 1;
            self.pending.push_back(r);
            return Ok(());
        }
        if self.corrupt_chunks > 0 && r[offset::CMD] == Command::WriteChunk as u8 {
            self.corrupt_chunks -= 1;
            r[12] ^= 0x01;
        }
        self.answer(&mut r);
        if self.drop_answers > 0 {
            self.drop_answers -= 1;
        } else {
            self.pending.push_back(r);
        }
        Ok(())
    }

    fn read(&mut self, _timeout: Duration) -> Result<Option<Report>> {
        Ok(self.pending.pop_front())
    }
}
