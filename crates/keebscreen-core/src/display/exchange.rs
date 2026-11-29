// SPDX-License-Identifier: GPL-2.0-or-later

//! Sans-IO display operations: a list of requests and the rules to react to
//! each answer (advance, retry, fail). Every backend (hidapi, WebHID) runs
//! the same [`Exchange`]; it only has to move reports:
//!
//! ```text
//! while let Some(req) = ex.request() {
//!     send(req);
//!     let answer = wait_for(ex.timeout_ms(), |r| ex.matches(r)); // None on timeout
//!     ex.handle(answer.as_ref())?;                               // Retry: wait a bit
//! }
//! ```

use super::{
    Boot, Command, DisplayInfo, InfoResponse, LayerMap, Mode, STATUS_PENDING, Seq, Source, Status,
    StatusCode, WriteReport, commit_flag, erase_storage_request, get_info_request,
    get_layer_map_request, is_response, offset, parse_get_info, parse_layer_map, read_chunk_data,
    read_chunk_request, set_layer_flag, set_layer_map_request, set_mode_flag, set_mode_request,
    write_chunk_request, write_report, writes_storage,
};
pub use crate::transport::Step;
use crate::transport::{Operation, Report};
use crate::via::command;
use crate::{Error, Result, checksum};

/// Attempts per request before giving up (timeouts, `CRC_MISMATCH`, `BUSY`,
/// or an unprocessed echo while a Vial unlock is in progress).
pub const MAX_ATTEMPTS: u8 = 5;

/// Wait for an ordinary answer.
pub const TIMEOUT_MS: u32 = 500;
/// Wait for an answer to a request that writes one flash sector: the
/// firmware only answers once the write is over (datasheet worst case for a
/// 4 KiB erase is 400 ms on common chips, typical 45 ms).
pub const STORAGE_TIMEOUT_MS: u32 = 2_000;
/// Wait for `ERASE_STORAGE`, which may erase every sector of the region.
pub const ERASE_TIMEOUT_MS: u32 = 10_000;

/// A display operation in progress.
#[derive(Debug, Clone)]
pub struct Exchange {
    requests: Vec<Report>,
    index: usize,
    attempts: u8,
    last: Option<Report>,
    /// Bytes collected by `READ_CHUNK`s.
    read: Vec<u8>,
    /// Sum of the write reports of the storage requests.
    write: WriteReport,
}

impl Exchange {
    fn new(requests: Vec<Report>) -> Self {
        Self {
            requests,
            index: 0,
            attempts: 0,
            last: None,
            read: Vec::new(),
            write: WriteReport::default(),
        }
    }

    /// Runs `next` after this one (e.g. save a frame, then make it the
    /// startup image).
    #[must_use]
    pub fn then(mut self, next: Self) -> Self {
        self.requests.extend(next.requests);
        self
    }

    /// Reads the module's info (read-only).
    #[must_use]
    pub fn get_info(channel: u8, seq: &mut Seq) -> Self {
        Self::new(vec![get_info_request(channel, seq.take())])
    }

    /// Uploads `data` (one or more encoded frames) into `slot` with
    /// `WRITE_CHUNK`s, then `COMMIT`s it, showing it right away if `show`.
    /// Only with `persist` is it also stored in flash.
    pub fn upload(
        channel: u8,
        seq: &mut Seq,
        info: &DisplayInfo,
        slot: u8,
        data: &[u8],
        show: bool,
        persist: bool,
    ) -> Result<Self> {
        info.check_supported()?;
        if slot >= info.slot_count {
            return Err(Error::InvalidOption("slot out of range"));
        }
        if persist {
            check_storage(info)?;
        }
        if data.is_empty() || data.len() > info.slot_size as usize {
            return Err(Error::InvalidOption("data does not fit in the slot"));
        }
        if !data.len().is_multiple_of(info.frame_size()) {
            return Err(Error::InvalidOption("data is not a whole number of frames"));
        }
        let chunk = usize::from(info.max_chunk).min(super::CHUNK_DATA_MAX);
        let mut requests = Vec::with_capacity(data.len().div_ceil(chunk) + 1);
        for (i, part) in data.chunks(chunk).enumerate() {
            let offset =
                u32::try_from(i * chunk).map_err(|_| Error::InvalidOption("data too large"))?;
            requests.push(write_chunk_request(
                channel,
                seq.take(),
                slot,
                offset,
                part,
            )?);
        }
        let length =
            u32::try_from(data.len()).map_err(|_| Error::InvalidOption("data too large"))?;
        let mut flags = if show { commit_flag::SHOW } else { 0 };
        if persist {
            flags |= commit_flag::PERSIST;
        }
        requests.push(super::commit_request(
            channel,
            seq.take(),
            slot,
            length,
            checksum::crc32_iso_hdlc(data),
            flags,
        )?);
        Ok(Self::new(requests))
    }

    /// Switches what the display shows (RAM only).
    #[must_use]
    pub fn set_mode(channel: u8, seq: &mut Seq, mode: Mode, slot: u8) -> Self {
        Self::new(vec![set_mode_request(
            channel,
            seq.take(),
            mode,
            slot,
            0,
            0,
        )])
    }

    /// Stores what the display shows at power-up, and switches to it now.
    /// [`Boot::Slot`] needs a slot already stored.
    pub fn set_boot(channel: u8, seq: &mut Seq, info: &DisplayInfo, boot: Boot) -> Result<Self> {
        check_storage(info)?;
        let (mode, slot) = boot.mode_and_slot();
        if let Boot::Slot(n) = boot
            && n >= info.slot_count
        {
            return Err(Error::InvalidOption("slot out of range"));
        }
        Ok(Self::new(vec![set_mode_request(
            channel,
            seq.take(),
            mode,
            slot,
            0,
            set_mode_flag::PERSIST,
        )]))
    }

    /// Erases every stored frame and the startup choice.
    pub fn erase_storage(channel: u8, seq: &mut Seq, info: &DisplayInfo) -> Result<Self> {
        check_storage(info)?;
        Ok(Self::new(vec![erase_storage_request(channel, seq.take())]))
    }

    /// Reads the layer → slot map and the active layer (read-only).
    pub fn get_layer_map(channel: u8, seq: &mut Seq, info: &DisplayInfo) -> Result<Self> {
        check_layer_map(info)?;
        Ok(Self::new(vec![get_layer_map_request(channel, seq.take())]))
    }

    /// Gives `layer` (1..) the image of `slot` (`None`: the base image).
    /// Only with `persist` is the entry stored in flash; the slot must then
    /// be saved. Layer 0 always shows the base image, which is the startup
    /// choice ([`Exchange::set_boot`]).
    ///
    /// The keyboard shows the slot of the highest active layer, counting the
    /// default layer (`DF(n)`); layer 0 or a layer without a slot shows the
    /// base image.
    pub fn set_layer(
        channel: u8,
        seq: &mut Seq,
        info: &DisplayInfo,
        layer: u8,
        slot: Option<u8>,
        persist: bool,
    ) -> Result<Self> {
        check_layer_map(info)?;
        if layer == 0 {
            return Err(Error::InvalidOption(
                "layer 0 shows the base image: set it as the startup image",
            ));
        }
        if persist {
            check_storage(info)?;
        }
        if slot.is_some_and(|s| s >= info.slot_count) {
            return Err(Error::InvalidOption("slot out of range"));
        }
        let flags = if persist { set_layer_flag::PERSIST } else { 0 };
        Ok(Self::new(vec![set_layer_map_request(
            channel,
            seq.take(),
            layer,
            slot,
            flags,
        )]))
    }

    /// The map read by a finished [`Exchange::get_layer_map`].
    #[must_use]
    pub fn layer_map(&self) -> Option<LayerMap> {
        let last = self.last.as_ref()?;
        (last[offset::CMD] == Command::GetLayerMap as u8).then(|| parse_layer_map(last))
    }

    /// Reads one frame of `slot` back (see [`Exchange::read_data`]).
    pub fn read_slot(
        channel: u8,
        seq: &mut Seq,
        info: &DisplayInfo,
        slot: u8,
        source: Source,
    ) -> Result<Self> {
        info.check_supported()?;
        if source == Source::Storage {
            check_storage(info)?;
        }
        if slot >= info.slot_count {
            return Err(Error::InvalidOption("slot out of range"));
        }
        let size = info.frame_size();
        let chunk = usize::from(info.max_chunk).min(super::CHUNK_DATA_MAX);
        let mut requests = Vec::with_capacity(size.div_ceil(chunk));
        for start in (0..size).step_by(chunk) {
            let len = u8::try_from(chunk.min(size - start))
                .map_err(|_| Error::InvalidOption("chunk too large"))?;
            let offset =
                u32::try_from(start).map_err(|_| Error::InvalidOption("data too large"))?;
            requests.push(read_chunk_request(
                channel,
                seq.take(),
                slot,
                offset,
                len,
                source,
            )?);
        }
        Ok(Self::new(requests))
    }

    /// The request to send now; `None` once everything succeeded.
    #[must_use]
    pub fn request(&self) -> Option<&Report> {
        self.requests.get(self.index)
    }

    /// Whether `resp` answers the current request (other programs may share
    /// the interface; ignore reports that don't match).
    #[must_use]
    pub fn matches(&self, resp: &Report) -> bool {
        self.request().is_some_and(|req| is_response(req, resp))
    }

    /// Requests answered so far and total, for progress bars.
    #[must_use]
    pub fn progress(&self) -> (usize, usize) {
        (self.index, self.requests.len())
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        self.index >= self.requests.len()
    }

    /// How long to wait for the answer to the current request.
    #[must_use]
    pub fn timeout_ms(&self) -> u32 {
        match self.request() {
            Some(req) if req[offset::CMD] == Command::EraseStorage as u8 => ERASE_TIMEOUT_MS,
            Some(req) if writes_storage(req) => STORAGE_TIMEOUT_MS,
            _ => TIMEOUT_MS,
        }
    }

    /// Bytes read by a finished [`Exchange::read_slot`].
    #[must_use]
    pub fn read_data(&self) -> &[u8] {
        &self.read
    }

    /// What the flash writes of this exchange did.
    #[must_use]
    pub fn write_report(&self) -> WriteReport {
        self.write
    }

    /// The last successful answer (e.g. the `GET_INFO` response).
    #[must_use]
    pub fn last_response(&self) -> Option<&Report> {
        self.last.as_ref()
    }

    /// Reacts to the answer to the current request; `None` means it timed out.
    pub fn handle(&mut self, resp: Option<&Report>) -> Result<Step> {
        let Some(req) = self.request().copied() else {
            return Ok(Step::Next);
        };
        let cmd = Command::from_u8(req[offset::CMD]).unwrap_or(Command::GetInfo);
        let Some(resp) = resp else {
            return self.retry(Error::Timeout);
        };
        if resp[offset::VIA_CMD] == command::UNHANDLED {
            return Err(Error::DisplayNotInstalled);
        }
        let status = resp[offset::STATUS];
        let failed = Error::DisplayStatus {
            command: cmd.name(),
            status: StatusCode(status),
        };
        match Status::from_u8(status) {
            Some(Status::Ok) => {
                if cmd == Command::ReadChunk {
                    // Corrupted on the way: reading again is harmless.
                    let Some(data) = read_chunk_data(&req, resp) else {
                        return self.retry(Error::DisplayStatus {
                            command: cmd.name(),
                            status: StatusCode(Status::CrcMismatch as u8),
                        });
                    };
                    self.read.extend_from_slice(data);
                }
                if writes_storage(&req) {
                    self.write.add(write_report(resp));
                }
                self.last = Some(*resp);
                self.index += 1;
                self.attempts = 0;
                Ok(Step::Next)
            }
            // Not processed: vial-qmk echoes everything during a Vial unlock.
            _ if status == STATUS_PENDING => self.retry(Error::Timeout),
            Some(Status::Busy) => self.retry(failed),
            // A chunk got corrupted on the way: rewriting it is idempotent.
            // A COMMIT mismatch means the staging buffer is wrong: no retry.
            Some(Status::CrcMismatch) if cmd == Command::WriteChunk => self.retry(failed),
            _ => Err(failed),
        }
    }

    fn retry(&mut self, give_up: Error) -> Result<Step> {
        self.attempts += 1;
        if self.attempts >= MAX_ATTEMPTS {
            Err(give_up)
        } else {
            Ok(Step::Retry)
        }
    }

    /// The parsed `GET_INFO` answer of a finished [`Exchange::get_info`].
    pub fn info(&self) -> Result<DisplayInfo> {
        match self.last.as_ref().map(parse_get_info) {
            Some(InfoResponse::Info(info)) => Ok(info),
            Some(InfoResponse::Error(code)) => Err(Error::DisplayStatus {
                command: Command::GetInfo.name(),
                status: StatusCode(code),
            }),
            Some(InfoResponse::NotInstalled) => Err(Error::DisplayNotInstalled),
            None => Err(Error::Timeout),
        }
    }
}

impl Operation for Exchange {
    fn request(&self) -> Option<&Report> {
        Exchange::request(self)
    }
    fn matches(&self, resp: &Report) -> bool {
        Exchange::matches(self, resp)
    }
    fn timeout_ms(&self) -> u32 {
        Exchange::timeout_ms(self)
    }
    fn handle(&mut self, resp: Option<&Report>) -> Result<Step> {
        Exchange::handle(self, resp)
    }
    fn progress(&self) -> (usize, usize) {
        Exchange::progress(self)
    }
}

fn check_layer_map(info: &DisplayInfo) -> Result<()> {
    if info.has_layer_map() {
        Ok(())
    } else {
        Err(Error::DisplayUnsupported(
            "this firmware has no layer images (module 0.3 or newer needed)".into(),
        ))
    }
}

fn check_storage(info: &DisplayInfo) -> Result<()> {
    if info.has_persistent_storage() {
        Ok(())
    } else {
        Err(Error::DisplayUnsupported(
            "this firmware keeps images in RAM only (no storage region)".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::DEFAULT_CHANNEL;
    use crate::display::fake::FakeFirmware;

    #[test]
    fn upload_is_chunks_then_commit() {
        let info = FakeFirmware::new().info();
        let mut seq = Seq::new(10);
        let data = vec![0xA5; 512];
        let ex = Exchange::upload(DEFAULT_CHANNEL, &mut seq, &info, 0, &data, true, false).unwrap();
        // 512 / 20 = 25.6 -> 26 chunks + COMMIT.
        assert_eq!(ex.progress(), (0, 27));
        assert_eq!(seq, Seq::new(37));
        let first = ex.request().unwrap();
        assert_eq!(first[offset::CMD], Command::WriteChunk as u8);
        assert_eq!(first[offset::SEQ], 10);
    }

    #[test]
    fn upload_validates_its_input() {
        let info = FakeFirmware::new().info();
        let mut seq = Seq::default();
        for (slot, len) in [(8, 512), (0, 0), (0, 511), (0, 1024)] {
            let data = vec![0; len];
            assert!(
                Exchange::upload(DEFAULT_CHANNEL, &mut seq, &info, slot, &data, true, false)
                    .is_err()
            );
        }
    }

    #[test]
    fn retries_then_gives_up() {
        let mut seq = Seq::default();
        let mut ex = Exchange::set_mode(DEFAULT_CHANNEL, &mut seq, Mode::Firmware, 0);
        for _ in 1..MAX_ATTEMPTS {
            assert_eq!(ex.handle(None), Ok(Step::Retry));
        }
        assert_eq!(ex.handle(None), Err(Error::Timeout));
    }

    #[test]
    fn unhandled_means_not_installed() {
        let mut seq = Seq::default();
        let mut ex = Exchange::get_info(DEFAULT_CHANNEL, &mut seq);
        let mut resp = *ex.request().unwrap();
        resp[0] = command::UNHANDLED;
        assert!(ex.matches(&resp));
        assert_eq!(ex.handle(Some(&resp)), Err(Error::DisplayNotInstalled));
    }

    #[test]
    fn errors_carry_the_command_name() {
        let mut seq = Seq::default();
        let mut ex = Exchange::set_mode(DEFAULT_CHANNEL, &mut seq, Mode::Slot, 0);
        let mut resp = *ex.request().unwrap();
        resp[offset::STATUS] = Status::EmptySlot as u8;
        let err = ex.handle(Some(&resp)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "display SET_MODE failed: EMPTY_SLOT (0x09)"
        );
    }

    #[test]
    fn storage_needs_the_capability() {
        let mut info = FakeFirmware::new().info();
        info.capabilities = 0;
        let mut seq = Seq::default();
        let data = vec![0; 512];
        assert!(Exchange::upload(DEFAULT_CHANNEL, &mut seq, &info, 0, &data, true, true).is_err());
        assert!(Exchange::upload(DEFAULT_CHANNEL, &mut seq, &info, 0, &data, true, false).is_ok());
        assert!(Exchange::set_boot(DEFAULT_CHANNEL, &mut seq, &info, Boot::Default).is_err());
        assert!(Exchange::erase_storage(DEFAULT_CHANNEL, &mut seq, &info).is_err());
        assert!(Exchange::read_slot(DEFAULT_CHANNEL, &mut seq, &info, 0, Source::Storage).is_err());
        assert!(Exchange::read_slot(DEFAULT_CHANNEL, &mut seq, &info, 0, Source::Ram).is_ok());
    }

    #[test]
    fn storage_requests_wait_longer() {
        let info = FakeFirmware::new().info();
        let mut seq = Seq::default();
        let data = vec![0; 512];
        let preview =
            Exchange::upload(DEFAULT_CHANNEL, &mut seq, &info, 0, &data, true, false).unwrap();
        assert_eq!(preview.timeout_ms(), TIMEOUT_MS);
        let boot = Exchange::set_boot(DEFAULT_CHANNEL, &mut seq, &info, Boot::Slot(1)).unwrap();
        assert_eq!(boot.timeout_ms(), STORAGE_TIMEOUT_MS);
        let erase = Exchange::erase_storage(DEFAULT_CHANNEL, &mut seq, &info).unwrap();
        assert_eq!(erase.timeout_ms(), ERASE_TIMEOUT_MS);
        assert!(Exchange::set_boot(DEFAULT_CHANNEL, &mut seq, &info, Boot::Slot(8)).is_err());
    }
}
