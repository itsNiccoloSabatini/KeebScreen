// SPDX-License-Identifier: GPL-2.0-or-later

//! WebHID report I/O for the browser build: open a device, send 32-byte
//! reports, wait for matching input reports. Only moves bytes; requests and
//! parsing come from `keebscreen_core`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use keebscreen_core::display::exchange::{Exchange, Step};
use keebscreen_core::transport::{REPORT_SIZE, Report};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::Closure;
use web_sys::{HidDevice, HidInputReportEvent};

pub fn js_err(e: &wasm_bindgen::JsValue) -> String {
    e.as_string().unwrap_or_else(|| format!("{e:?}"))
}

/// An open device with an input-report queue.
pub struct Session {
    device: HidDevice,
    queue: Rc<RefCell<VecDeque<Report>>>,
    _listener: Closure<dyn FnMut(HidInputReportEvent)>,
}

impl Session {
    pub async fn open(device: &HidDevice) -> Result<Self, String> {
        if !device.opened() {
            wasm_bindgen_futures::JsFuture::from(device.open())
                .await
                .map_err(|e| js_err(&e))?;
        }
        let queue: Rc<RefCell<VecDeque<Report>>> = Rc::default();
        let sink = Rc::clone(&queue);
        let listener =
            Closure::<dyn FnMut(HidInputReportEvent)>::new(move |ev: HidInputReportEvent| {
                let data = ev.data();
                let mut report = [0u8; REPORT_SIZE];
                let len = data.byte_length().min(REPORT_SIZE);
                for (i, b) in report.iter_mut().enumerate().take(len) {
                    *b = data.get_uint8(i);
                }
                sink.borrow_mut().push_back(report);
            });
        device.set_oninputreport(Some(listener.as_ref().unchecked_ref()));
        Ok(Self {
            device: device.clone(),
            queue,
            _listener: listener,
        })
    }

    pub async fn send(&self, report: &Report) -> Result<(), String> {
        let mut data = *report;
        let promise = self
            .device
            .send_report_with_u8_slice(0, &mut data)
            .map_err(|e| js_err(&e))?;
        wasm_bindgen_futures::JsFuture::from(promise)
            .await
            .map(|_| ())
            .map_err(|e| js_err(&e))
    }

    /// Waits up to `timeout_ms` for a queued report accepted by `matches`.
    pub async fn wait_for(
        &self,
        timeout_ms: f64,
        matches: impl Fn(&Report) -> bool,
    ) -> Option<Report> {
        let deadline = js_sys::Date::now() + timeout_ms;
        loop {
            while let Some(r) = self.queue.borrow_mut().pop_front() {
                if matches(&r) {
                    return Some(r);
                }
            }
            if js_sys::Date::now() >= deadline {
                return None;
            }
            sleep_ms(10).await;
        }
    }

    /// Runs a display [`Exchange`] to completion (the async twin of
    /// `keebscreen_core::display::client::run`).
    pub async fn run(
        &self,
        ex: &mut Exchange,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<(), String> {
        while let Some(req) = ex.request().copied() {
            self.send(&req).await?;
            // Longer for requests that write the flash.
            let timeout = f64::from(ex.timeout_ms());
            let answer = self.wait_for(timeout, |r| ex.matches(r)).await;
            if ex.handle(answer.as_ref()).map_err(|e| e.to_string())? == Step::Retry {
                sleep_ms(20).await;
            }
            let (done, total) = ex.progress();
            progress(done, total);
        }
        Ok(())
    }

    pub async fn close(self) {
        self.device.set_oninputreport(None);
        let _ = wasm_bindgen_futures::JsFuture::from(self.device.close()).await;
    }
}

pub async fn sleep_ms(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}
