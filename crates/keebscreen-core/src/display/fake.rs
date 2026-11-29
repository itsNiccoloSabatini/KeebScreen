// SPDX-License-Identifier: GPL-2.0-or-later

//! A fake `keebscreen` firmware module for tests: the same rules as
//! `firmware/modules/keebscreen/keebscreen.c` (one 128×32 RAM slot), behind
//! vial-qmk's VIA dispatcher, with knobs to inject transport faults.

use std::collections::VecDeque;
use std::time::Duration;

use super::{
    Command, DEFAULT_CHANNEL, DisplayInfo, InfoResponse, Mode, Status, commit_flag, offset,
    parse_get_info,
};
use crate::checksum::{crc16_ccitt_false, crc32_iso_hdlc};
use crate::transport::{REPORT_SIZE, Report, Transport};
use crate::via::command;

const WIDTH: u16 = 128;
const HEIGHT: u16 = 32;
const FRAME: usize = 512;
const MAX_CHUNK: u8 = 20;

pub struct FakeFirmware {
    pending: VecDeque<Report>,
    staging: [u8; FRAME],
    slot: Option<[u8; FRAME]>,
    pub mode: u8,
    /// `false`: firmware without the module (`id_unhandled`).
    pub installed: bool,
    /// Flip a data bit in this many `WRITE_CHUNK`s before the firmware sees them.
    pub corrupt_chunks: u32,
    /// Swallow this many answers.
    pub drop_answers: u32,
    /// Echo this many requests unprocessed, as during a Vial unlock.
    pub unlock_echoes: u32,
    /// Queue an unrelated report (another program's VIA traffic) before each answer.
    pub noise: bool,
}

impl FakeFirmware {
    pub fn new() -> Self {
        Self {
            pending: VecDeque::new(),
            staging: [0; FRAME],
            slot: None,
            mode: Mode::Firmware as u8,
            installed: true,
            corrupt_chunks: 0,
            drop_answers: 0,
            unlock_echoes: 0,
            noise: false,
        }
    }

    /// What the module draws, `None` in FIRMWARE mode (the keymap draws).
    pub fn screen(&self) -> Option<&[u8]> {
        if self.mode == Mode::Slot as u8 {
            self.slot.as_ref().map(<[u8; FRAME]>::as_slice)
        } else {
            None
        }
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
            None => Status::UnknownCommand,
        };
        r[offset::STATUS] = status as u8;
    }

    fn get_info(&self, r: &mut Report) -> Status {
        r[5..].fill(0);
        r[5] = 0;
        r[6] = 1;
        r[7..9].copy_from_slice(&WIDTH.to_le_bytes());
        r[9..11].copy_from_slice(&HEIGHT.to_le_bytes());
        r[12] = super::PIXEL_FORMAT_SSD1306;
        r[13] = 1;
        r[14..18].copy_from_slice(&u32::try_from(FRAME).unwrap_or(0).to_le_bytes());
        r[18] = MAX_CHUNK;
        r[21..24].copy_from_slice(&[0, 1, 0]);
        r[24] = self.mode;
        Status::Ok
    }

    fn write_chunk(&mut self, r: &Report) -> Status {
        let offset = usize::from(r[6]) | usize::from(r[7]) << 8 | usize::from(r[8]) << 16;
        let len = usize::from(r[9]);
        let crc = u16::from_le_bytes([r[10], r[11]]);
        if r[5] != 0 {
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

    fn commit(&mut self, r: &Report) -> Status {
        let length = usize::from(r[6]) | usize::from(r[7]) << 8 | usize::from(r[8]) << 16;
        let crc = u32::from_le_bytes([r[9], r[10], r[11], r[12]]);
        let flags = r[13];
        if r[5] != 0 {
            return Status::BadSlot;
        }
        if length == 0 || length > FRAME || !length.is_multiple_of(FRAME) {
            return Status::BadLength;
        }
        if flags & !commit_flag::SHOW != 0 {
            return Status::Unsupported;
        }
        if crc32_iso_hdlc(&self.staging[..length]) != crc {
            return Status::CrcMismatch;
        }
        self.slot = Some(self.staging);
        if flags & commit_flag::SHOW != 0 {
            self.mode = Mode::Slot as u8;
        }
        Status::Ok
    }

    fn set_mode(&mut self, r: &Report) -> Status {
        if r[9] != 0 {
            return Status::Unsupported;
        }
        match r[5] {
            0x02 if r[6] != 0 => Status::BadSlot,
            0x02 if self.slot.is_none() => Status::EmptySlot,
            0x00..=0x02 => {
                self.mode = r[5];
                Status::Ok
            }
            _ => Status::Unsupported,
        }
    }
}

impl Transport for FakeFirmware {
    fn write(&mut self, report: &Report) -> crate::Result<()> {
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

    fn read(&mut self, _timeout: Duration) -> crate::Result<Option<Report>> {
        Ok(self.pending.pop_front())
    }
}
