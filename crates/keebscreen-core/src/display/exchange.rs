// SPDX-License-Identifier: GPL-2.0-or-later

//! Sans-IO display operations: a list of requests and the rules to react to
//! each answer (advance, retry, fail). Every backend (hidapi, WebHID) runs
//! the same [`Exchange`]; it only has to move reports:
//!
//! ```text
//! while let Some(req) = ex.request() {
//!     send(req);
//!     let answer = wait_for(|r| ex.matches(r));   // None on timeout
//!     ex.handle(answer.as_ref())?;                 // Retry: wait a bit
//! }
//! ```

use super::{
    Command, DisplayInfo, InfoResponse, Mode, STATUS_PENDING, Seq, Status, StatusCode, commit_flag,
    get_info_request, is_response, offset, parse_get_info, set_mode_request, write_chunk_request,
};
use crate::transport::Report;
use crate::via::command;
use crate::{Error, Result, checksum};

/// Attempts per request before giving up (timeouts, `CRC_MISMATCH`, `BUSY`,
/// or an unprocessed echo while a Vial unlock is in progress).
pub const MAX_ATTEMPTS: u8 = 5;

/// What the backend should do after [`Exchange::handle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Send the next request (or stop, if [`Exchange::request`] is `None`).
    Next,
    /// Send the same request again, after a short pause.
    Retry,
}

/// A display operation in progress.
#[derive(Debug, Clone)]
pub struct Exchange {
    requests: Vec<Report>,
    index: usize,
    attempts: u8,
    last: Option<Report>,
}

impl Exchange {
    fn new(requests: Vec<Report>) -> Self {
        Self {
            requests,
            index: 0,
            attempts: 0,
            last: None,
        }
    }

    /// Reads the module's info (read-only).
    #[must_use]
    pub fn get_info(channel: u8, seq: &mut Seq) -> Self {
        Self::new(vec![get_info_request(channel, seq.take())])
    }

    /// Uploads `data` (one or more encoded frames) into `slot` with
    /// `WRITE_CHUNK`s, then `COMMIT`s it, showing it right away if `show`.
    /// RAM only: the persist flag is never set.
    pub fn upload(
        channel: u8,
        seq: &mut Seq,
        info: &DisplayInfo,
        slot: u8,
        data: &[u8],
        show: bool,
    ) -> Result<Self> {
        info.check_supported()?;
        if slot >= info.slot_count {
            return Err(Error::InvalidOption("slot out of range"));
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
        let flags = if show { commit_flag::SHOW } else { 0 };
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
        Self::new(vec![set_mode_request(channel, seq.take(), mode, slot, 0)])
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
        let ex = Exchange::upload(DEFAULT_CHANNEL, &mut seq, &info, 0, &data, true).unwrap();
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
        for (slot, len) in [(1, 512), (0, 0), (0, 511), (0, 1024)] {
            let data = vec![0; len];
            assert!(Exchange::upload(DEFAULT_CHANNEL, &mut seq, &info, slot, &data, true).is_err());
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
}
