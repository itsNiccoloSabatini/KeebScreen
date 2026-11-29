// SPDX-License-Identifier: GPL-2.0-or-later

//! Blocking display client over any [`Transport`] (hidapi in the CLI and
//! the desktop GUI). It only moves reports; the protocol rules are in
//! [`Exchange`].

use std::time::Duration;

use super::exchange::{Exchange, TIMEOUT_MS};
use super::{Boot, DEFAULT_CHANNEL, DisplayInfo, Mode, Seq, Source, WriteReport};
use crate::transport::{Operation, Transport, run_blocking};
use crate::{Frame, Result};

/// Default wait for each answer ([`TIMEOUT_MS`]); requests that write the
/// flash wait proportionally longer ([`Exchange::timeout_ms`]).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(TIMEOUT_MS as u64);

/// Runs `op` (a display [`Exchange`], a keymap read…) to completion over
/// `transport`, waiting up to `timeout` for each ordinary answer (scaled up
/// for flash writes, see [`Exchange::timeout_ms`]); `progress(done, total)`
/// after each step.
pub fn run(
    transport: &mut impl Transport,
    op: &mut impl Operation,
    timeout: Duration,
    progress: impl FnMut(usize, usize),
) -> Result<()> {
    run_blocking(transport, op, |ms| timeout * ms / TIMEOUT_MS, progress)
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

    /// Uploads `frame` to `slot` and shows it (RAM only: a preview).
    pub fn send_frame(
        &mut self,
        info: &DisplayInfo,
        frame: &Frame,
        slot: u8,
        progress: impl FnMut(usize, usize),
    ) -> Result<()> {
        let data = info.encode_frame(frame)?;
        let mut ex = Exchange::upload(self.channel, &mut self.seq, info, slot, &data, true, false)?;
        self.run(&mut ex, progress)
    }

    /// Uploads `frame` to `slot`, shows it and stores it in flash; with
    /// `boot`, also makes it the startup image.
    pub fn save_frame(
        &mut self,
        info: &DisplayInfo,
        frame: &Frame,
        slot: u8,
        boot: bool,
        progress: impl FnMut(usize, usize),
    ) -> Result<WriteReport> {
        let data = info.encode_frame(frame)?;
        let mut ex = Exchange::upload(self.channel, &mut self.seq, info, slot, &data, true, true)?;
        if boot {
            ex = ex.then(Exchange::set_boot(
                self.channel,
                &mut self.seq,
                info,
                Boot::Slot(slot),
            )?);
        }
        self.run(&mut ex, progress)?;
        Ok(ex.write_report())
    }

    /// Stores what the display shows at power-up (and shows it now).
    pub fn set_boot(&mut self, info: &DisplayInfo, boot: Boot) -> Result<WriteReport> {
        let mut ex = Exchange::set_boot(self.channel, &mut self.seq, info, boot)?;
        self.run(&mut ex, |_, _| {})?;
        Ok(ex.write_report())
    }

    /// Erases every stored frame; the keyboard starts with its default image.
    pub fn erase_storage(&mut self, info: &DisplayInfo) -> Result<WriteReport> {
        let mut ex = Exchange::erase_storage(self.channel, &mut self.seq, info)?;
        self.run(&mut ex, |_, _| {})?;
        Ok(ex.write_report())
    }

    /// The layer → slot map and the active layer (read-only).
    pub fn layer_map(&mut self, info: &DisplayInfo) -> Result<super::LayerMap> {
        let mut ex = Exchange::get_layer_map(self.channel, &mut self.seq, info)?;
        self.run(&mut ex, |_, _| {})?;
        ex.layer_map().ok_or(crate::Error::Timeout)
    }

    /// Gives `layer` the image of `slot` (`None`: none); `persist` stores it.
    pub fn set_layer(
        &mut self,
        info: &DisplayInfo,
        layer: u8,
        slot: Option<u8>,
        persist: bool,
    ) -> Result<WriteReport> {
        let mut ex = Exchange::set_layer(self.channel, &mut self.seq, info, layer, slot, persist)?;
        self.run(&mut ex, |_, _| {})?;
        Ok(ex.write_report())
    }

    /// Reads `slot` back, decoded.
    pub fn read_slot(&mut self, info: &DisplayInfo, slot: u8, source: Source) -> Result<Frame> {
        let mut ex = Exchange::read_slot(self.channel, &mut self.seq, info, slot, source)?;
        self.run(&mut ex, |_, _| {})?;
        crate::decode_ssd1306_pages(
            ex.read_data(),
            u32::from(info.width),
            u32::from(info.height),
        )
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
    use crate::display::fake::{SLOTS, WRITE_MS};
    use crate::display::{Status, StatusCode, capability};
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
        assert_eq!((info.slot_count, info.slot_size), (8, 512));
        assert!(info.has_persistent_storage());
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
        c.send_frame(&info, &frame, 0, |done, total| steps.push((done, total)))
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
        c.send_frame(&info, &frame, 0, |_, _| {}).unwrap();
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
        c.send_frame(&info, &frame, 0, |_, _| {}).unwrap();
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
            c.send_frame(&info, &frame, 0, |_, _| {}),
            Err(Error::DisplayUnsupported(_))
        ));
    }

    fn frame(seed: u32) -> Frame {
        let mut frame = Frame::new(128, 32).unwrap();
        for i in 0..32 {
            frame.set((i * 3 + seed * 7) % 128, i, true);
        }
        frame
    }

    fn written(ms: u32) -> WriteReport {
        WriteReport { written: true, ms }
    }

    #[test]
    fn preview_never_writes_flash() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        c.send_frame(&info, &frame(1), 2, |_, _| {}).unwrap();
        c.show(2).unwrap();
        c.reset().unwrap();
        let fw = c.into_inner();
        assert_eq!(fw.sector_writes, 0);
        assert!(fw.power_cycle().screen().is_none());
    }

    #[test]
    fn save_survives_power_cycle() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        let f = frame(2);
        let report = c.save_frame(&info, &f, 3, true, |_, _| {}).unwrap();
        // Slot sector + header sector.
        assert_eq!(report, written(2 * u32::from(WRITE_MS)));

        let fw = c.into_inner().power_cycle();
        let shown = decode_ssd1306_pages(fw.screen().unwrap(), 128, 32).unwrap();
        assert_eq!(shown, f);
        let mut c = client(fw);
        let info = c.info().unwrap();
        assert_eq!(info.boot(), Boot::Slot(3));
        assert_eq!(info.stored_slots, 1 << 3);
        assert_eq!(info.storage_usage(), (512, 8 * 512));
        assert_eq!(c.read_slot(&info, 3, Source::Storage).unwrap(), f);
        assert_eq!(c.read_slot(&info, 3, Source::Ram).unwrap(), f);
        assert_eq!(
            c.read_slot(&info, 0, Source::Storage),
            Err(Error::DisplayStatus {
                command: "READ_CHUNK",
                status: StatusCode(Status::EmptySlot as u8),
            })
        );

        // Same image again: nothing is written.
        let report = c.save_frame(&info, &f, 3, true, |_, _| {}).unwrap();
        assert_eq!(report, WriteReport::default());
    }

    #[test]
    fn boot_choice_and_erase() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        c.save_frame(&info, &frame(3), 0, false, |_, _| {}).unwrap();
        c.save_frame(&info, &frame(4), 1, true, |_, _| {}).unwrap();
        assert_eq!(c.info().unwrap().boot(), Boot::Slot(1));
        c.set_boot(&info, Boot::Slot(0)).unwrap();
        assert_eq!(c.info().unwrap().boot(), Boot::Slot(0));
        // Restore default at startup keeps the images.
        assert_eq!(
            c.set_boot(&info, Boot::Default).unwrap(),
            written(u32::from(WRITE_MS))
        );
        let info = c.info().unwrap();
        assert_eq!((info.boot(), info.stored_slots), (Boot::Default, 0b11));
        assert!(c.into_inner().power_cycle().screen().is_none());

        let mut c = client(FakeFirmware::with_flash(super::super::fake::Flash {
            slots: [Some([0xAA; 512]), None, None, None, None, None, None, None],
            boot: Some((Mode::Slot as u8, 0)),
            layers: [None; 16],
        }));
        let info = c.info().unwrap();
        assert!(c.erase_storage(&info).unwrap().written);
        let info = c.info().unwrap();
        assert_eq!((info.boot(), info.stored_slots), (Boot::Default, 0));
        assert!(!c.erase_storage(&info).unwrap().written);
        assert!(c.into_inner().power_cycle().screen().is_none());
    }

    #[test]
    fn boot_slot_must_be_stored() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        // Only previewed, not stored.
        c.send_frame(&info, &frame(5), 4, |_, _| {}).unwrap();
        assert_eq!(
            c.set_boot(&info, Boot::Slot(4)),
            Err(Error::DisplayStatus {
                command: "SET_MODE",
                status: StatusCode(Status::EmptySlot as u8),
            })
        );
        assert!(c.set_boot(&info, Boot::Slot(SLOTS)).is_err());
    }

    #[test]
    fn storage_errors_are_reported() {
        let mut fw = FakeFirmware::new();
        fw.worn_out = true;
        let mut c = client(fw);
        let info = c.info().unwrap();
        assert_eq!(
            c.save_frame(&info, &frame(6), 0, true, |_, _| {}),
            Err(Error::DisplayStatus {
                command: "COMMIT",
                status: StatusCode(Status::StorageError as u8),
            })
        );
        // Firmware without a storage region: refused before sending.
        let mut fw = FakeFirmware::new();
        fw.storage = false;
        let mut c = client(fw);
        let info = c.info().unwrap();
        assert_eq!(info.capabilities & capability::PERSISTENT_STORAGE, 0);
        assert!(matches!(
            c.save_frame(&info, &frame(6), 0, true, |_, _| {}),
            Err(Error::DisplayUnsupported(_))
        ));
        assert!(c.send_frame(&info, &frame(6), 0, |_, _| {}).is_ok());
    }

    #[test]
    fn save_recovers_from_transport_faults() {
        let mut fw = FakeFirmware::new();
        fw.corrupt_chunks = 3;
        fw.drop_answers = 2;
        fw.unlock_echoes = 1;
        fw.noise = true;
        let mut c = client(fw);
        let info = c.info().unwrap();
        let f = frame(7);
        c.save_frame(&info, &f, 5, true, |_, _| {}).unwrap();
        let fw = c.into_inner().power_cycle();
        assert_eq!(
            decode_ssd1306_pages(fw.screen().unwrap(), 128, 32).unwrap(),
            f
        );
    }

    #[test]
    fn lost_answer_to_a_save_is_retried_safely() {
        // The first COMMIT is executed but its answer is lost; the retry
        // finds the same content and writes nothing more.
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        let mut fw = c.into_inner();
        // 26 WRITE_CHUNKs get through, then the COMMIT answer disappears.
        let f = frame(8);
        let data = info.encode_frame(&f).unwrap();
        let mut seq = Seq::new(100);
        let mut ex =
            Exchange::upload(DEFAULT_CHANNEL, &mut seq, &info, 0, &data, true, true).unwrap();
        let mut steps = 0;
        while let Some(req) = ex.request().copied() {
            if steps == 26 {
                fw.drop_answers = 1;
            }
            fw.write(&req).unwrap();
            let answer = fw.read(Duration::ZERO).unwrap();
            ex.handle(answer.as_ref()).unwrap();
            steps += 1;
        }
        assert_eq!(fw.sector_writes, 1);
        assert_eq!(steps, 28); // one retry
    }

    #[test]
    fn unplugged_during_save() {
        let mut fw = FakeFirmware::new();
        fw.unplug_after = Some(10);
        let mut c = client(fw);
        let info = c.info().unwrap();
        assert!(matches!(
            c.save_frame(&info, &frame(9), 0, true, |_, _| {}),
            Err(Error::Hid(_))
        ));
        // Nothing reached the flash: the old startup image stays.
        let fw = c.into_inner();
        assert_eq!(fw.sector_writes, 0);
        assert!(fw.power_cycle().screen().is_none());
    }

    #[test]
    fn layer_images() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        assert!(info.has_layer_map());
        c.save_frame(&info, &frame(11), 1, false, |_, _| {})
            .unwrap();
        // Only previewed: can't be stored for a layer.
        c.send_frame(&info, &frame(12), 2, |_, _| {}).unwrap();
        assert_eq!(
            c.set_layer(&info, 1, Some(2), true),
            Err(Error::DisplayStatus {
                command: "SET_LAYER_MAP",
                status: StatusCode(Status::EmptySlot as u8),
            })
        );
        assert_eq!(
            c.set_layer(&info, 1, Some(1), true).unwrap(),
            written(u32::from(WRITE_MS))
        );
        assert_eq!(
            c.set_layer(&info, 1, Some(1), true).unwrap(),
            WriteReport::default()
        );
        let map = c.layer_map(&info).unwrap();
        assert_eq!((map.slot(0), map.slot(1)), (None, Some(1)));
        assert_eq!(map.active_layer, 0);

        let mut fw = c.into_inner().power_cycle();
        fw.layer = 1;
        assert_eq!(
            decode_ssd1306_pages(fw.screen().unwrap(), 128, 32).unwrap(),
            frame(11)
        );
        let mut c = client(fw);
        let map = c.layer_map(&info).unwrap();
        assert_eq!((map.active_layer, map.layer_slot), (1, Some(1)));
        c.set_layer(&info, 1, None, true).unwrap();
        // Layer 0 is the base image: refused before sending.
        assert!(matches!(
            c.set_layer(&info, 0, Some(1), true),
            Err(Error::InvalidOption(_))
        ));
        assert!(c.into_inner().screen().is_none());
    }

    #[test]
    fn layer_map_needs_module_0_3() {
        let mut fw = FakeFirmware::new();
        fw.proto_minor = 2;
        let mut c = client(fw);
        let info = c.info().unwrap();
        info.check_supported().unwrap();
        assert!(matches!(
            c.layer_map(&info),
            Err(Error::DisplayUnsupported(_))
        ));
        let mut fw = FakeFirmware::new();
        fw.storage = false;
        let mut c = client(fw);
        let info = c.info().unwrap();
        assert!(matches!(
            c.set_layer(&info, 1, None, true),
            Err(Error::DisplayUnsupported(_))
        ));
        assert!(c.set_layer(&info, 1, None, false).is_ok());
    }

    #[test]
    fn corrupted_reads_are_retried() {
        let mut c = client(FakeFirmware::new());
        let info = c.info().unwrap();
        let f = frame(10);
        c.save_frame(&info, &f, 2, false, |_, _| {}).unwrap();
        let mut fw = c.into_inner();
        fw.corrupt_reads = 2;
        let mut c = client(fw);
        assert_eq!(c.read_slot(&info, 2, Source::Storage).unwrap(), f);
    }
}
