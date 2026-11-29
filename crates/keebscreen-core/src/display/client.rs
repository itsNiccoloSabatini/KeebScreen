// SPDX-License-Identifier: GPL-2.0-or-later

//! Blocking display client over any [`Transport`] (hidapi in the CLI and
//! the desktop GUI). It only moves reports; the protocol rules are in
//! [`Exchange`].

use std::time::{Duration, Instant};

use super::exchange::{Exchange, Step};
use super::{DEFAULT_CHANNEL, DisplayInfo, Mode, Seq};
use crate::transport::Transport;
use crate::{Frame, Result};

/// Default wait for each answer.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(500);

/// Pause before re-sending a request.
const RETRY_DELAY: Duration = Duration::from_millis(20);

/// Runs `ex` to completion over `transport`, waiting up to `timeout` for
/// each answer; `progress(done, total)` after each step.
pub fn run(
    transport: &mut impl Transport,
    ex: &mut Exchange,
    timeout: Duration,
    mut progress: impl FnMut(usize, usize),
) -> Result<()> {
    while let Some(req) = ex.request().copied() {
        transport.write(&req)?;
        let answer = wait_for(transport, ex, timeout)?;
        if ex.handle(answer.as_ref())? == Step::Retry {
            std::thread::sleep(RETRY_DELAY);
        }
        let (done, total) = ex.progress();
        progress(done, total);
    }
    Ok(())
}

fn wait_for(
    transport: &mut impl Transport,
    ex: &Exchange,
    timeout: Duration,
) -> Result<Option<crate::transport::Report>> {
    let deadline = Instant::now() + timeout;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match transport.read(left)? {
            Some(resp) if ex.matches(&resp) => return Ok(Some(resp)),
            Some(_) => {}
            None => break,
        }
    }
    Ok(None)
}

/// Talks to the `keebscreen` firmware module.
pub struct DisplayClient<T> {
    transport: T,
    channel: u8,
    seq: Seq,
    timeout: Duration,
}

impl<T: Transport> DisplayClient<T> {
    #[must_use]
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            channel: DEFAULT_CHANNEL,
            seq: Seq::new(1),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Uses a channel other than [`DEFAULT_CHANNEL`] (`KEEBSCREEN_VIA_CHANNEL`).
    #[must_use]
    pub fn with_channel(mut self, channel: u8) -> Self {
        self.channel = channel;
        self
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Runs an exchange to completion; `progress(done, total)` after each step.
    pub fn run(&mut self, ex: &mut Exchange, progress: impl FnMut(usize, usize)) -> Result<()> {
        run(&mut self.transport, ex, self.timeout, progress)
    }

    /// `GET_INFO` (read-only).
    pub fn info(&mut self) -> Result<DisplayInfo> {
        let mut ex = Exchange::get_info(self.channel, &mut self.seq);
        self.run(&mut ex, |_, _| {})?;
        ex.info()
    }

    /// Uploads `frame` to slot 0 and shows it (RAM only).
    pub fn send_frame(
        &mut self,
        info: &DisplayInfo,
        frame: &Frame,
        progress: impl FnMut(usize, usize),
    ) -> Result<()> {
        let data = info.encode_frame(frame)?;
        let mut ex = Exchange::upload(self.channel, &mut self.seq, info, 0, &data, true)?;
        self.run(&mut ex, progress)
    }

    /// Shows what was last uploaded to `slot`.
    pub fn show(&mut self, slot: u8) -> Result<()> {
        self.set_mode(Mode::Slot, slot)
    }

    /// Hands the display back to the keymap: its default image.
    pub fn reset(&mut self) -> Result<()> {
        self.set_mode(Mode::Firmware, 0)
    }

    fn set_mode(&mut self, mode: Mode, slot: u8) -> Result<()> {
        let mut ex = Exchange::set_mode(self.channel, &mut self.seq, mode, slot);
        self.run(&mut ex, |_, _| {})
    }

    /// Gives the transport back.
    pub fn into_inner(self) -> T {
        self.transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::fake::FakeFirmware;
    use crate::display::{Status, StatusCode};
    use crate::{Error, decode_ssd1306_pages};

    fn client(fw: FakeFirmware) -> DisplayClient<FakeFirmware> {
        DisplayClient::new(fw).with_timeout(Duration::from_millis(5))
    }

    fn test_frame() -> Frame {
        let mut frame = Frame::new(128, 32).unwrap();
        for i in 0..32 {
            frame.set(i * 4, i, true);
        }
        frame
    }

    #[test]
    fn info_round_trip() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        assert_eq!((info.width, info.height), (128, 32));
        assert_eq!((info.slot_count, info.slot_size), (1, 512));
        assert_eq!(info.mode, Mode::Firmware as u8);
    }

    #[test]
    fn send_show_reset_round_trip() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        // Nothing uploaded yet.
        assert_eq!(
            c.show(0),
            Err(Error::DisplayStatus {
                command: "SET_MODE",
                status: StatusCode(Status::EmptySlot as u8),
            })
        );

        let frame = test_frame();
        let mut steps = Vec::new();
        c.send_frame(&info, &frame, |done, total| steps.push((done, total)))
            .unwrap();
        assert_eq!(steps.last(), Some(&(27, 27)));
        let fw = c.into_inner();
        assert_eq!(fw.mode, Mode::Slot as u8);
        let shown = decode_ssd1306_pages(fw.screen().unwrap(), 128, 32).unwrap();
        assert_eq!(shown, frame);

        let mut c = client(fw);
        c.reset().unwrap();
        assert_eq!(c.info().unwrap().mode, Mode::Firmware as u8);
        assert!(c.into_inner().screen().is_none());

        // The frame stays in RAM: SHOW brings it back without re-uploading.
        let mut c = client(FakeFirmware::new());
        c.send_frame(&info, &frame, |_, _| {}).unwrap();
        c.reset().unwrap();
        c.show(0).unwrap();
        assert_eq!(c.into_inner().mode, Mode::Slot as u8);
    }

    #[test]
    fn recovers_from_corrupted_chunks_and_lost_answers() {
        let mut fw = FakeFirmware::new();
        fw.corrupt_chunks = 2;
        fw.drop_answers = 2;
        fw.unlock_echoes = 1;
        let mut c = client(fw);
        let info = c.info().unwrap();
        let frame = test_frame();
        c.send_frame(&info, &frame, |_, _| {}).unwrap();
        let fw = c.into_inner();
        let shown = decode_ssd1306_pages(fw.screen().unwrap(), 128, 32).unwrap();
        assert_eq!(shown, frame);
    }

    #[test]
    fn ignores_other_programs_reports() {
        let mut fw = FakeFirmware::new();
        fw.noise = true;
        let mut c = client(fw);
        assert!(c.info().is_ok());
    }

    #[test]
    fn module_missing() {
        let mut fw = FakeFirmware::new();
        fw.installed = false;
        let mut c = client(fw);
        assert_eq!(c.info(), Err(Error::DisplayNotInstalled));
    }

    #[test]
    fn silent_device_times_out() {
        let mut fw = FakeFirmware::new();
        fw.drop_answers = u32::MAX;
        let mut c = client(fw);
        assert_eq!(c.info(), Err(Error::Timeout));
    }

    #[test]
    fn wrong_frame_size_is_refused_before_sending() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        let frame = Frame::new(128, 64).unwrap();
        assert!(matches!(
            c.send_frame(&info, &frame, |_, _| {}),
            Err(Error::DisplayUnsupported(_))
        ));
    }
}
