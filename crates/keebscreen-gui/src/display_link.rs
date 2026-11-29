// SPDX-License-Identifier: GPL-2.0-or-later

//! The keyboard whose `keebscreen` module answered, shared by the Devices,
//! Image and Display sections, and the background jobs that talk to it.
//! The protocol (requests, retries) is `keebscreen_core::display::exchange`;
//! this module only runs it on a worker thread (hidapi) or a future (WebHID).
//! Everything stays in the keyboard's RAM.

use keebscreen_core::Frame;
use keebscreen_core::display::exchange::Exchange;
use keebscreen_core::display::{DEFAULT_CHANNEL, DisplayInfo, Mode, Seq};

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

/// What a finished job changed.
enum Done {
    Shown,
    Reset,
}

type JobResult = Result<Done, String>;

#[derive(Default)]
pub struct DisplayLink {
    target: Option<Target>,
    seq: Seq,
    busy: bool,
    progress: Inbox<(usize, usize)>,
    last_progress: Option<(usize, usize)>,
    result: Inbox<JobResult>,
    /// Outcome of the last job, for the status line.
    pub status: Option<Result<String, String>>,
}

impl DisplayLink {
    /// Called after each device scan.
    pub fn set_target(&mut self, target: Option<Target>) {
        self.target = target;
        if self.target.is_none() {
            self.status = None;
        }
    }

    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Fraction of the running upload, if any.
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

    /// Drains job results; call once per UI frame.
    pub fn poll(&mut self) {
        if let Some(p) = self.progress.take() {
            self.last_progress = Some(p);
        }
        if let Some(result) = self.result.take() {
            self.busy = false;
            self.last_progress = None;
            self.status = Some(match result {
                Ok(Done::Shown) => {
                    if let Some(t) = &mut self.target {
                        t.info.mode = Mode::Slot as u8;
                        t.info.active_slot = 0;
                    }
                    Ok("Shown on the display (until reset or reboot)".into())
                }
                Ok(Done::Reset) => {
                    if let Some(t) = &mut self.target {
                        t.info.mode = Mode::Firmware as u8;
                    }
                    Ok("Back to the default image".into())
                }
                Err(e) => Err(e),
            });
        }
    }

    /// Uploads `frame` and shows it.
    pub fn send(&mut self, ctx: &egui::Context, frame: &Frame) {
        let Some(target) = &self.target else { return };
        let job = target
            .info
            .encode_frame(frame)
            .and_then(|data| {
                Exchange::upload(DEFAULT_CHANNEL, &mut self.seq, &target.info, 0, &data, true)
            })
            .map_err(|e| e.to_string());
        match job {
            Ok(ex) => self.start(ctx, ex, Done::Shown),
            Err(e) => self.status = Some(Err(e)),
        }
    }

    /// Hands the display back to the keymap's default image.
    pub fn reset(&mut self, ctx: &egui::Context) {
        let ex = Exchange::set_mode(DEFAULT_CHANNEL, &mut self.seq, Mode::Firmware, 0);
        self.start(ctx, ex, Done::Reset);
    }

    fn start(&mut self, ctx: &egui::Context, ex: Exchange, done: Done) {
        let Some(target) = &self.target else { return };
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = None;
        self.last_progress = Some(ex.progress());
        backend::run(
            ctx,
            target.handle.clone(),
            ex,
            done,
            self.progress.clone(),
            self.result.clone(),
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod backend {
    use keebscreen_core::display::client::{self, DEFAULT_TIMEOUT};
    use keebscreen_core::display::exchange::Exchange;
    use keebscreen_core::transport::native::{HidapiTransport, api};

    use super::{DeviceHandle, Done, JobResult};
    use crate::platform::Inbox;

    pub fn run(
        ctx: &egui::Context,
        handle: DeviceHandle,
        mut ex: Exchange,
        done: Done,
        progress: Inbox<(usize, usize)>,
        result: Inbox<JobResult>,
    ) {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let outcome = api()
                .and_then(|api| HidapiTransport::open(&api, &handle))
                .and_then(|mut t| {
                    client::run(&mut t, &mut ex, DEFAULT_TIMEOUT, |d, n| {
                        progress.put((d, n));
                        ctx.request_repaint();
                    })
                });
            result.put(outcome.map(|()| done).map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    use keebscreen_core::display::exchange::Exchange;

    use super::{DeviceHandle, Done, JobResult};
    use crate::platform::{Inbox, spawn};
    use crate::webhid::Session;

    pub fn run(
        ctx: &egui::Context,
        device: DeviceHandle,
        mut ex: Exchange,
        done: Done,
        progress: Inbox<(usize, usize)>,
        result: Inbox<JobResult>,
    ) {
        let ctx = ctx.clone();
        spawn(async move {
            let outcome = match Session::open(&device).await {
                Ok(session) => {
                    let r = session
                        .run(&mut ex, |d, n| {
                            progress.put((d, n));
                            ctx.request_repaint();
                        })
                        .await;
                    session.close().await;
                    r
                }
                Err(e) => Err(e),
            };
            result.put(outcome.map(|()| done));
            ctx.request_repaint();
        });
    }
}
