// SPDX-License-Identifier: GPL-2.0-or-later

//! The keyboard whose `keebscreen` module answered, shared by the Devices,
//! Image and Display sections, and the background jobs that talk to it.
//! The protocol (requests, retries, timeouts) is
//! `keebscreen_core::display::exchange`; this module only runs a job's
//! exchanges on a worker thread (hidapi) or a future (WebHID).
//!
//! Only [`DisplayLink::save`], [`DisplayLink::set_boot`],
//! [`DisplayLink::set_layer`] and [`DisplayLink::erase`] write the
//! keyboard's flash; everything else stays in its RAM.

use std::collections::BTreeMap;

use egui::TextureHandle;
use keebscreen_core::display::exchange::Exchange;
use keebscreen_core::display::{
    Boot, Command, DEFAULT_CHANNEL, DisplayInfo, LayerMap, Mode, Seq, Source, WriteReport, offset,
};
use keebscreen_core::{Error, Frame, decode_ssd1306_pages};

use crate::platform::Inbox;
pub use crate::runner::DeviceHandle;
use crate::runner::{self, Op, Outcome};

/// A keyboard with the display module.
#[derive(Clone)]
pub struct Target {
    pub name: String,
    pub handle: DeviceHandle,
    pub info: DisplayInfo,
    /// Dynamic keymap layers, if VIA answered.
    pub layer_count: Option<u8>,
}

/// Whether `ex` ended with a `GET_INFO` answer.
fn is_info(ex: &Exchange) -> bool {
    ex.last_response()
        .is_some_and(|r| r[offset::CMD] == Command::GetInfo as u8)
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
    SetLayer {
        layer: u8,
        slot: Option<u8>,
    },
    /// Reads the layer map (after connecting).
    ReadLayers,
}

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
    running: Option<Job>,
    result: Inbox<Outcome>,
    /// The layer-to-slot map, if the module has one.
    pub layer_map: Option<LayerMap>,
    /// The layer map must be (re-)read.
    layers_stale: bool,
    /// Another job (the Keymap section) is using the device: WebHID can't
    /// share it, so display jobs wait.
    pub device_busy_elsewhere: bool,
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
            self.layer_map = None;
        }
        self.layers_stale = self.target.as_ref().is_some_and(|t| t.info.has_layer_map());
        self.refresh_stale();
    }

    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy || self.device_busy_elsewhere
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
        if self.is_busy() {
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
            if let Some(job) = self.running.take() {
                let done = result.map(|ops| {
                    ops.into_iter()
                        .filter_map(|op| match op {
                            Op::Display(ex) => Some(ex),
                            _ => None,
                        })
                        .collect()
                });
                self.finish(job, done);
            }
        }
        if self.is_busy() {
            return;
        }
        if self.layers_stale {
            self.read_layers(ctx);
        } else if !self.stale.is_empty() {
            self.read_thumbnails(ctx);
        }
    }

    fn finish(&mut self, job: Job, result: Result<Vec<Exchange>, String>) {
        let done = match result {
            Ok(r) => r,
            Err(e) => {
                // Don't retry reads in a loop if they fail.
                self.stale.clear();
                self.layers_stale = false;
                self.status = Some(Err(e));
                return;
            }
        };
        if let Some(info) = done
            .iter()
            .rev()
            .find(|ex| is_info(ex))
            .and_then(|ex| ex.info().ok())
            && let Some(t) = &mut self.target
        {
            t.info = info;
        }
        if let Some(map) = done.iter().find_map(Exchange::layer_map) {
            self.layer_map = Some(map);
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
                    format!("Saved to slot {slot} as the base image (also at startup)")
                } else {
                    format!("Saved to slot {slot}")
                };
                with_write(&what, write)
            }
            Job::SetBoot(boot) => with_write(
                &format!("Base layer image (also at startup): {boot}"),
                write,
            ),
            Job::Erase => {
                self.thumbnails.clear();
                with_write(
                    "Saved images erased: the default image is the base again",
                    write,
                )
            }
            Job::ReadSlots(slots) => {
                self.store_thumbnails(&slots, &done);
                return;
            }
            Job::ReadLayers => {
                self.layers_stale = false;
                return;
            }
            Job::SetLayer { layer, slot } => {
                let what = match slot {
                    Some(s) => format!("Layer {layer} shows slot {s}"),
                    None => format!("Layer {layer} shows the base image"),
                };
                if self
                    .target
                    .as_ref()
                    .is_some_and(|t| t.info.has_persistent_storage())
                {
                    with_write(&what, write)
                } else {
                    format!("{what} (RAM only: until power-off)")
                }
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

    fn read_layers(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.target else { return };
        match Exchange::get_layer_map(DEFAULT_CHANNEL, &mut self.seq, &t.info) {
            Ok(ex) => self.start(ctx, Job::ReadLayers, vec![ex], false),
            Err(_) => self.layers_stale = false,
        }
    }

    /// Re-reads the layer map (the active layer changes as keys are held).
    pub fn refresh_layers(&mut self) {
        if self.target.as_ref().is_some_and(|t| t.info.has_layer_map()) {
            self.layers_stale = true;
        }
    }

    /// Gives `layer` (1..) the image of `slot` (`None`: the base image).
    /// Stored in flash when the firmware has storage.
    pub fn set_layer(&mut self, ctx: &egui::Context, layer: u8, slot: Option<u8>) {
        let job = match &self.target {
            Some(t) => Exchange::set_layer(
                DEFAULT_CHANNEL,
                &mut self.seq,
                &t.info,
                layer,
                slot,
                t.info.has_persistent_storage(),
            ),
            None => return,
        };
        self.start_or_fail(ctx, Job::SetLayer { layer, slot }, job.map(|ex| vec![ex]));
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
    /// it the base layer image (also shown at startup).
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
        if self.is_busy() {
            return;
        }
        if refresh {
            exchanges.push(Exchange::get_info(DEFAULT_CHANNEL, &mut self.seq));
            if let Ok(ex) = Exchange::get_layer_map(DEFAULT_CHANNEL, &mut self.seq, &target.info) {
                exchanges.push(ex);
            }
        }
        self.busy = true;
        if refresh {
            self.status = None;
        }
        let ops: Vec<Op> = exchanges.into_iter().map(Op::Display).collect();
        self.last_progress = Some((0, runner::total(&ops)));
        self.running = Some(job);
        runner::run(
            ctx,
            target.handle.clone(),
            ops,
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
