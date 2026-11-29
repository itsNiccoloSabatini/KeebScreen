// SPDX-License-Identifier: GPL-2.0-or-later

//! The keyboard whose `keebscreen` module answered, shared by the Devices,
//! Image and Display sections, and the background jobs that talk to it.
//! The protocol (requests, retries, timeouts) is
//! `keebscreen_core::display::exchange`; this module only runs a job's
//! exchanges on a worker thread (hidapi) or a future (WebHID).
//!
//! Only [`DisplayLink::save`], [`DisplayLink::set_boot`] and
//! [`DisplayLink::erase`] write the keyboard's flash; everything else stays
//! in its RAM.

use std::collections::BTreeMap;

use egui::TextureHandle;
use keebscreen_core::display::exchange::Exchange;
use keebscreen_core::display::{
    Boot, DEFAULT_CHANNEL, DisplayInfo, Mode, Seq, Source, WriteReport,
};
use keebscreen_core::{Error, Frame, decode_ssd1306_pages};

use crate::platform::Inbox;

/// How to reach the device again: the hidapi interface, or the WebHID device.
#[cfg(not(target_arch = "wasm32"))]
pub type DeviceHandle = keebscreen_core::transport::HidInterfaceInfo;
#[cfg(target_arch = "wasm32")]
pub type DeviceHandle = web_sys::HidDevice;

/// A keyboard with the display module.
#[derive(Clone)]
pub struct Target {
    pub name: String,
    pub handle: DeviceHandle,
    pub info: DisplayInfo,
}

/// What a job does; decides how its finished exchanges are read.
#[derive(Clone)]
enum Job {
    Preview,
    Save {
        slot: u8,
        boot: bool,
    },
    SetBoot(Boot),
    Erase,
    Reset,
    Show(u8),
    /// Reads these stored slots back for the thumbnails.
    ReadSlots(Vec<u8>),
}

type JobResult = Result<(Job, Vec<Exchange>), String>;

/// A stored frame read back from the keyboard.
pub struct Thumbnail {
    pub frame: Frame,
    pub texture: Option<TextureHandle>,
}

#[derive(Default)]
pub struct DisplayLink {
    target: Option<Target>,
    seq: Seq,
    busy: bool,
    progress: Inbox<(usize, usize)>,
    last_progress: Option<(usize, usize)>,
    result: Inbox<JobResult>,
    /// Stored slots read back, by slot.
    pub thumbnails: BTreeMap<u8, Thumbnail>,
    /// Stored slots whose thumbnail must be (re-)read.
    stale: Vec<u8>,
    /// Outcome of the last job, for the status line.
    pub status: Option<Result<String, String>>,
}

impl DisplayLink {
    /// Called after each device scan.
    pub fn set_target(&mut self, target: Option<Target>) {
        let same_device = match (&self.target, &target) {
            (Some(a), Some(b)) => a.name == b.name && a.info.slot_count == b.info.slot_count,
            _ => false,
        };
        self.target = target;
        if !same_device {
            self.thumbnails.clear();
            self.stale.clear();
            self.status = None;
        }
        self.refresh_stale();
    }

    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Whether the thumbnails are still being read.
    pub fn reading_thumbnails(&self) -> bool {
        !self.stale.is_empty()
    }

    /// Fraction of the running job, if any.
    pub fn progress(&self) -> Option<f32> {
        let (done, total) = self.last_progress?;
        (self.busy && total > 0).then(|| done as f32 / total as f32)
    }

    /// Why `frame` can't be sent right now; `None` if it can.
    pub fn send_blocker(&self, frame: Option<&Frame>) -> Option<String> {
        let Some(target) = &self.target else {
            return Some("No keyboard with the KeebScreen module (see Devices)".into());
        };
        let Some(frame) = frame else {
            return Some("Open an image first".into());
        };
        if self.busy {
            return Some("Busy".into());
        }
        target.info.encode_frame(frame).err().map(|e| e.to_string())
    }

    /// Why nothing can be saved to flash right now; `None` if it can.
    pub fn save_blocker(&self, frame: Option<&Frame>) -> Option<String> {
        if let Some(t) = &self.target
            && !t.info.has_persistent_storage()
        {
            return Some("This firmware has no storage region: images stay in RAM only".into());
        }
        self.send_blocker(frame)
    }

    /// Drains job results and starts thumbnail reads; call once per UI frame.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.progress.take() {
            self.last_progress = Some(p);
        }
        if let Some(result) = self.result.take() {
            self.busy = false;
            self.last_progress = None;
            self.finish(result);
        }
        if !self.busy && !self.stale.is_empty() {
            self.read_thumbnails(ctx);
        }
    }

    fn finish(&mut self, result: JobResult) {
        let (job, done) = match result {
            Ok(r) => r,
            Err(e) => {
                // Don't retry thumbnails in a loop if reading fails.
                self.stale.clear();
                self.status = Some(Err(e));
                return;
            }
        };
        // Every job but the thumbnail read ends with a GET_INFO.
        if !matches!(job, Job::ReadSlots(_))
            && let Some(info) = done.last().and_then(|ex| ex.info().ok())
            && let Some(t) = &mut self.target
        {
            t.info = info;
        }
        let write = done.iter().fold(WriteReport::default(), |mut acc, ex| {
            let r = ex.write_report();
            acc.written |= r.written;
            acc.ms += r.ms;
            acc
        });
        let message = match job {
            Job::Preview => "Shown on the display (a preview: until reset or power-off)".into(),
            Job::Reset => "Back to the default image".into(),
            Job::Show(slot) => format!("Showing slot {slot}"),
            Job::Save { slot, boot } => {
                self.stale.push(slot);
                let what = if boot {
                    format!("Saved to slot {slot}: shown at every power-up")
                } else {
                    format!("Saved to slot {slot}")
                };
                with_write(&what, write)
            }
            Job::SetBoot(boot) => with_write(&format!("At power-up: {boot}"), write),
            Job::Erase => {
                self.thumbnails.clear();
                with_write("Saved images erased: default image at power-up", write)
            }
            Job::ReadSlots(slots) => {
                self.store_thumbnails(&slots, &done);
                return;
            }
        };
        self.status = Some(Ok(message));
        self.refresh_stale();
    }

    fn store_thumbnails(&mut self, slots: &[u8], done: &[Exchange]) {
        let Some(t) = &self.target else { return };
        let (w, h) = (u32::from(t.info.width), u32::from(t.info.height));
        for (&slot, ex) in slots.iter().zip(done) {
            if let Ok(frame) = decode_ssd1306_pages(ex.read_data(), w, h) {
                self.thumbnails.insert(
                    slot,
                    Thumbnail {
                        frame,
                        texture: None,
                    },
                );
            }
        }
        self.stale.retain(|s| !slots.contains(s));
    }

    /// Queues stored slots without a thumbnail; drops thumbnails of slots
    /// that are no longer stored.
    fn refresh_stale(&mut self) {
        let Some(t) = &self.target else { return };
        let info = &t.info;
        if !info.has_persistent_storage() || info.check_supported().is_err() {
            return;
        }
        self.thumbnails.retain(|&s, _| info.is_stored(s));
        for s in 0..info.slot_count {
            if info.is_stored(s) && !self.thumbnails.contains_key(&s) && !self.stale.contains(&s) {
                self.stale.push(s);
            }
        }
        self.stale.retain(|&s| info.is_stored(s));
    }

    fn read_thumbnails(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.target else { return };
        let slots = self.stale.clone();
        let exchanges: Result<Vec<_>, Error> = slots
            .iter()
            .map(|&s| {
                Exchange::read_slot(DEFAULT_CHANNEL, &mut self.seq, &t.info, s, Source::Storage)
            })
            .collect();
        match exchanges {
            Ok(ex) => self.start(ctx, Job::ReadSlots(slots), ex, false),
            Err(e) => {
                self.stale.clear();
                self.status = Some(Err(e.to_string()));
            }
        }
    }

    fn upload(&mut self, frame: &Frame, slot: u8, persist: bool) -> Result<Exchange, Error> {
        let Some(t) = &self.target else {
            return Err(Error::InvalidOption("no keyboard"));
        };
        let data = t.info.encode_frame(frame)?;
        Exchange::upload(
            DEFAULT_CHANNEL,
            &mut self.seq,
            &t.info,
            slot,
            &data,
            true,
            persist,
        )
    }

    /// Uploads `frame` to `slot` and shows it (RAM only).
    pub fn send(&mut self, ctx: &egui::Context, frame: &Frame, slot: u8) {
        let job = self.upload(frame, slot, false);
        self.start_or_fail(ctx, Job::Preview, job.map(|ex| vec![ex]));
    }

    /// Uploads `frame` to `slot`, stores it in flash and, with `boot`, makes
    /// it the startup image.
    pub fn save(&mut self, ctx: &egui::Context, frame: &Frame, slot: u8, boot: bool) {
        let job = self.upload(frame, slot, true).and_then(|ex| {
            let Some(t) = &self.target else {
                return Ok(vec![ex]);
            };
            if boot {
                let b =
                    Exchange::set_boot(DEFAULT_CHANNEL, &mut self.seq, &t.info, Boot::Slot(slot))?;
                Ok(vec![ex.then(b)])
            } else {
                Ok(vec![ex])
            }
        });
        self.start_or_fail(ctx, Job::Save { slot, boot }, job);
    }

    /// Stores what the display shows at power-up (and shows it now).
    pub fn set_boot(&mut self, ctx: &egui::Context, boot: Boot) {
        let job = match &self.target {
            Some(t) => Exchange::set_boot(DEFAULT_CHANNEL, &mut self.seq, &t.info, boot),
            None => return,
        };
        self.start_or_fail(ctx, Job::SetBoot(boot), job.map(|ex| vec![ex]));
    }

    /// Erases every stored image.
    pub fn erase(&mut self, ctx: &egui::Context) {
        let job = match &self.target {
            Some(t) => Exchange::erase_storage(DEFAULT_CHANNEL, &mut self.seq, &t.info),
            None => return,
        };
        self.start_or_fail(ctx, Job::Erase, job.map(|ex| vec![ex]));
    }

    /// Shows what `slot` holds in RAM (RAM only).
    pub fn show(&mut self, ctx: &egui::Context, slot: u8) {
        let ex = Exchange::set_mode(DEFAULT_CHANNEL, &mut self.seq, Mode::Slot, slot);
        self.start_or_fail(ctx, Job::Show(slot), Ok(vec![ex]));
    }

    /// Hands the display back to the keymap's default image (RAM only).
    pub fn reset(&mut self, ctx: &egui::Context) {
        let ex = Exchange::set_mode(DEFAULT_CHANNEL, &mut self.seq, Mode::Firmware, 0);
        self.start_or_fail(ctx, Job::Reset, Ok(vec![ex]));
    }

    fn start_or_fail(
        &mut self,
        ctx: &egui::Context,
        job: Job,
        exchanges: Result<Vec<Exchange>, Error>,
    ) {
        match exchanges {
            Ok(ex) => self.start(ctx, job, ex, true),
            Err(e) => self.status = Some(Err(e.to_string())),
        }
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        job: Job,
        mut exchanges: Vec<Exchange>,
        refresh: bool,
    ) {
        let Some(target) = &self.target else { return };
        if self.busy {
            return;
        }
        if refresh {
            exchanges.push(Exchange::get_info(DEFAULT_CHANNEL, &mut self.seq));
        }
        self.busy = true;
        if refresh {
            self.status = None;
        }
        let total = exchanges.iter().map(|ex| ex.progress().1).sum();
        self.last_progress = Some((0, total));
        backend::run(
            ctx,
            target.handle.clone(),
            job,
            exchanges,
            self.progress.clone(),
            self.result.clone(),
        );
    }
}

fn with_write(what: &str, write: WriteReport) -> String {
    if write.written {
        format!("{what} (flash written, keyboard busy {} ms)", write.ms)
    } else {
        format!("{what} (already so: nothing written)")
    }
}

/// Reports progress over all the exchanges of a job.
struct Progress {
    done_before: usize,
    total: usize,
}

impl Progress {
    fn new(exchanges: &[Exchange]) -> Self {
        Self {
            done_before: 0,
            total: exchanges.iter().map(|ex| ex.progress().1).sum(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod backend {
    use keebscreen_core::display::client::{self, DEFAULT_TIMEOUT};
    use keebscreen_core::display::exchange::Exchange;
    use keebscreen_core::transport::native::{HidapiTransport, api};

    use super::{DeviceHandle, Job, JobResult, Progress};
    use crate::platform::Inbox;

    pub fn run(
        ctx: &egui::Context,
        handle: DeviceHandle,
        job: Job,
        mut exchanges: Vec<Exchange>,
        progress: Inbox<(usize, usize)>,
        result: Inbox<JobResult>,
    ) {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut p = Progress::new(&exchanges);
            let outcome = api()
                .and_then(|api| HidapiTransport::open(&api, &handle))
                .and_then(|mut t| {
                    for ex in &mut exchanges {
                        client::run(&mut t, ex, DEFAULT_TIMEOUT, |d, _| {
                            progress.put((p.done_before + d, p.total));
                            ctx.request_repaint();
                        })?;
                        p.done_before += ex.progress().1;
                    }
                    Ok(())
                });
            result.put(
                outcome
                    .map(|()| (job, exchanges))
                    .map_err(|e| e.to_string()),
            );
            ctx.request_repaint();
        });
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    use keebscreen_core::display::exchange::Exchange;

    use super::{DeviceHandle, Job, JobResult, Progress};
    use crate::platform::{Inbox, spawn};
    use crate::webhid::Session;

    pub fn run(
        ctx: &egui::Context,
        device: DeviceHandle,
        job: Job,
        mut exchanges: Vec<Exchange>,
        progress: Inbox<(usize, usize)>,
        result: Inbox<JobResult>,
    ) {
        let ctx = ctx.clone();
        spawn(async move {
            let mut p = Progress::new(&exchanges);
            let outcome = match Session::open(&device).await {
                Ok(session) => {
                    let mut r = Ok(());
                    for ex in &mut exchanges {
                        r = session
                            .run(ex, |d, _| {
                                progress.put((p.done_before + d, p.total));
                                ctx.request_repaint();
                            })
                            .await;
                        if r.is_err() {
                            break;
                        }
                        p.done_before += ex.progress().1;
                    }
                    session.close().await;
                    r
                }
                Err(e) => Err(e),
            };
            result.put(outcome.map(|()| (job, exchanges)));
            ctx.request_repaint();
        });
    }
}
