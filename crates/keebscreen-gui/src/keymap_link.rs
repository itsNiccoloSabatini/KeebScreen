// SPDX-License-Identifier: GPL-2.0-or-later

//! The keyboard whose keymap the Keymap section shows, and the background
//! jobs that read it: the whole keymap once, then (while the section is
//! open) a light poll of the pressed keys and the active layer. Everything
//! here is **read-only**; the requests and parsing are in
//! `keebscreen_core::via::keymap` and `keebscreen_core::display`.

use keebscreen_core::device::{Capabilities, DisplayStatus};
use keebscreen_core::display::exchange::Exchange;
use keebscreen_core::display::{DEFAULT_CHANNEL, DisplayInfo, Seq};
use keebscreen_core::via::keymap::{KeymapRead, KeymapSnapshot, Query, parse_matrix_state};

use crate::platform::Inbox;
use crate::runner::{self, DeviceHandle, Op, Outcome};

/// Seconds between two polls of the pressed keys / active layer.
const POLL_INTERVAL: f64 = 0.15;

/// A keyboard whose keymap can be read (VIA + Vial).
#[derive(Clone)]
pub struct KeymapTarget {
    pub name: String,
    pub handle: DeviceHandle,
    pub caps: Capabilities,
}

impl KeymapTarget {
    /// The display module's info, when it shows layer images.
    fn layer_display(&self) -> Option<&DisplayInfo> {
        match &self.caps.display {
            DisplayStatus::Installed(info) if info.has_layer_map() => Some(info),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Load,
    Poll,
}

#[derive(Default)]
pub struct KeymapLink {
    target: Option<KeymapTarget>,
    pub snapshot: Option<KeymapSnapshot>,
    running: Option<Job>,
    progress: Inbox<(usize, usize)>,
    last_progress: Option<(usize, usize)>,
    result: Inbox<Outcome>,
    /// Outcome of the last load, for the status line.
    pub status: Option<Result<String, String>>,
    /// Key tester on.
    pub tester: bool,
    /// `pressed[row][col]` from the last poll.
    pub pressed: Option<Vec<Vec<bool>>>,
    /// Highest active layer, reported by the display module (0.3+).
    pub active_layer: Option<u8>,
    last_poll: f64,
    seq: Seq,
}

impl KeymapLink {
    /// Called after each device scan.
    pub fn set_target(&mut self, target: Option<KeymapTarget>) {
        let same = match (&self.target, &target) {
            (Some(a), Some(b)) => a.name == b.name && a.caps.vial == b.caps.vial,
            _ => false,
        };
        self.target = target;
        if !same {
            self.snapshot = None;
            self.status = None;
            self.pressed = None;
            self.active_layer = None;
            self.tester = false;
        }
    }

    pub fn target(&self) -> Option<&KeymapTarget> {
        self.target.as_ref()
    }

    /// Whether a job is using the device.
    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// Whether the keymap is being loaded.
    pub fn is_loading(&self) -> bool {
        self.running == Some(Job::Load)
    }

    /// Fraction of the load, if one runs.
    pub fn progress(&self) -> Option<f32> {
        let (done, total) = self.last_progress?;
        (self.is_loading() && total > 0).then(|| done as f32 / total as f32)
    }

    /// Why the key tester can't run; `None` if it can.
    pub fn tester_blocker(&self) -> Option<&'static str> {
        let snap = self.snapshot.as_ref()?;
        if snap.key_tester_available() {
            None
        } else if snap.unlock.is_some_and(|u| !u.unlocked) {
            Some("The keyboard is locked: unlock it in Vial to see pressed keys")
        } else {
            Some("This matrix is too large for VIA's matrix-state answer")
        }
    }

    /// Reads the whole keymap again.
    pub fn load(&mut self, ctx: &egui::Context) {
        if self.is_busy() {
            return;
        }
        self.status = None;
        self.start(
            ctx,
            Job::Load,
            vec![Op::Keymap(Box::new(KeymapRead::vial()))],
        );
    }

    /// Drains results; while `visible`, loads the keymap once and polls the
    /// pressed keys and the active layer. `device_busy`: the display link
    /// is using the device (WebHID can't share it).
    pub fn poll(&mut self, ctx: &egui::Context, visible: bool, device_busy: bool) {
        if let Some(p) = self.progress.take() {
            self.last_progress = Some(p);
        }
        if let Some(result) = self.result.take()
            && let Some(job) = self.running.take()
        {
            self.last_progress = None;
            self.finish(job, result);
        }
        if !visible || device_busy || self.is_busy() || self.target.is_none() {
            return;
        }
        if self.snapshot.is_none() {
            if self.status.is_none() {
                self.load(ctx);
            }
            return;
        }
        let now = ctx.input(|i| i.time);
        if now - self.last_poll < POLL_INTERVAL {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(POLL_INTERVAL));
            return;
        }
        let mut ops = Vec::new();
        if self.tester && self.tester_blocker().is_none() {
            ops.push(Op::Query(Query::matrix_state()));
        }
        if let Some(info) = self.target.as_ref().and_then(KeymapTarget::layer_display)
            && let Ok(ex) = Exchange::get_layer_map(DEFAULT_CHANNEL, &mut self.seq, info)
        {
            ops.push(Op::Display(ex));
        }
        if ops.is_empty() {
            return;
        }
        self.last_poll = now;
        self.start(ctx, Job::Poll, ops);
    }

    fn start(&mut self, ctx: &egui::Context, job: Job, ops: Vec<Op>) {
        let Some(target) = &self.target else { return };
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

    fn finish(&mut self, job: Job, result: Outcome) {
        let ops = match result {
            Ok(ops) => ops,
            Err(e) => {
                if job == Job::Poll {
                    // Stop polling a keyboard that stopped answering.
                    self.tester = false;
                    self.pressed = None;
                }
                self.status = Some(Err(e));
                return;
            }
        };
        for op in ops {
            match op {
                Op::Keymap(read) => match read.snapshot() {
                    Ok(snap) => {
                        self.status = Some(Ok(format!(
                            "Read {} layers ({}×{} matrix)",
                            snap.keymap.layers, snap.keymap.rows, snap.keymap.cols
                        )));
                        self.snapshot = Some(snap);
                    }
                    Err(e) => self.status = Some(Err(e.to_string())),
                },
                Op::Query(q) => {
                    if let (Some(resp), Some(snap)) = (q.answer(), &self.snapshot) {
                        self.pressed = parse_matrix_state(resp, snap.keymap.rows, snap.keymap.cols);
                    }
                }
                Op::Display(ex) => {
                    if let Some(map) = ex.layer_map() {
                        self.active_layer = Some(map.active_layer);
                    }
                }
            }
        }
    }
}
