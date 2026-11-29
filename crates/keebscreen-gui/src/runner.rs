// SPDX-License-Identifier: GPL-2.0-or-later

//! Runs a job's operations (display exchanges, keymap reads, queries — all
//! `keebscreen_core::transport::Operation`) on a worker thread (hidapi) or a
//! future (WebHID). Only moves reports; the protocols live in the core.

use keebscreen_core::display::exchange::Exchange;
use keebscreen_core::transport::{Operation, Report, Step};
use keebscreen_core::via::keymap::{KeymapRead, Query};

use crate::platform::Inbox;

/// How to reach the device again: the hidapi interface, or the WebHID device.
#[cfg(not(target_arch = "wasm32"))]
pub type DeviceHandle = keebscreen_core::transport::HidInterfaceInfo;
#[cfg(target_arch = "wasm32")]
pub type DeviceHandle = web_sys::HidDevice;

/// Any operation a job can run.
#[derive(Clone)]
pub enum Op {
    Display(Exchange),
    Keymap(Box<KeymapRead>),
    Query(Query),
}

impl Op {
    fn inner(&self) -> &dyn Operation {
        match self {
            Self::Display(e) => e,
            Self::Keymap(k) => k.as_ref(),
            Self::Query(q) => q,
        }
    }

    fn inner_mut(&mut self) -> &mut dyn Operation {
        match self {
            Self::Display(e) => e,
            Self::Keymap(k) => k.as_mut(),
            Self::Query(q) => q,
        }
    }
}

impl Operation for Op {
    fn request(&self) -> Option<&Report> {
        self.inner().request()
    }
    fn matches(&self, resp: &Report) -> bool {
        self.inner().matches(resp)
    }
    fn timeout_ms(&self) -> u32 {
        self.inner().timeout_ms()
    }
    fn handle(&mut self, resp: Option<&Report>) -> keebscreen_core::Result<Step> {
        self.inner_mut().handle(resp)
    }
    fn progress(&self) -> (usize, usize) {
        self.inner().progress()
    }
}

/// The finished operations of a job, or why it failed.
pub type Outcome = Result<Vec<Op>, String>;

/// Reports progress over all the operations of a job.
struct Progress {
    done_before: usize,
    total: usize,
}

impl Progress {
    fn new(ops: &[Op]) -> Self {
        Self {
            done_before: 0,
            total: ops.iter().map(|op| op.progress().1).sum(),
        }
    }
}

/// Total steps of `ops`, for the first progress value.
pub fn total(ops: &[Op]) -> usize {
    Progress::new(ops).total
}

/// Runs `ops` in order on `handle`; the outcome lands in `result`.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(
    ctx: &egui::Context,
    handle: DeviceHandle,
    mut ops: Vec<Op>,
    progress: Inbox<(usize, usize)>,
    result: Inbox<Outcome>,
) {
    use keebscreen_core::display::client::{self, DEFAULT_TIMEOUT};
    use keebscreen_core::transport::native::{HidapiTransport, api};

    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut p = Progress::new(&ops);
        let outcome = api()
            .and_then(|api| HidapiTransport::open(&api, &handle))
            .and_then(|mut t| {
                for op in &mut ops {
                    client::run(&mut t, op, DEFAULT_TIMEOUT, |d, _| {
                        progress.put((p.done_before + d, p.total));
                        ctx.request_repaint();
                    })?;
                    p.done_before += op.progress().1;
                }
                Ok(())
            });
        result.put(outcome.map(|()| ops).map_err(|e| e.to_string()));
        ctx.request_repaint();
    });
}

/// Runs `ops` in order on `device`; the outcome lands in `result`.
#[cfg(target_arch = "wasm32")]
pub fn run(
    ctx: &egui::Context,
    device: DeviceHandle,
    mut ops: Vec<Op>,
    progress: Inbox<(usize, usize)>,
    result: Inbox<Outcome>,
) {
    use crate::platform::spawn;
    use crate::webhid::Session;

    let ctx = ctx.clone();
    spawn(async move {
        let mut p = Progress::new(&ops);
        let outcome = match Session::open(&device).await {
            Ok(session) => {
                let mut r = Ok(());
                for op in &mut ops {
                    r = session
                        .run(op, |d, _| {
                            progress.put((p.done_before + d, p.total));
                            ctx.request_repaint();
                        })
                        .await;
                    if r.is_err() {
                        break;
                    }
                    p.done_before += op.progress().1;
                }
                session.close().await;
                r
            }
            Err(e) => Err(e),
        };
        result.put(outcome.map(|()| ops));
        ctx.request_repaint();
    });
}
