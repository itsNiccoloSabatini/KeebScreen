// SPDX-License-Identifier: GPL-2.0-or-later

//! Devices section: list raw HID interfaces (usage page `0xFF60` / usage
//! `0x61`) and probe what they support. The probe is **read-only** and
//! defined in `keebscreen_core::device`; this module only moves reports.

use egui::{RichText, Ui};
use keebscreen_core::device::{Capabilities, DisplayStatus};
use keebscreen_core::transport::HidInterfaceInfo;

use crate::bootsel::BootselPanel;
use crate::platform::{Inbox, LoadedFile};
use crate::widgets::{Tone, badge};

/// How long to wait for each probe answer.
const PROBE_TIMEOUT_MS: u64 = 300;

/// A raw HID interface and what the probe found.
pub struct DeviceEntry {
    pub info: HidInterfaceInfo,
    pub caps: Result<Capabilities, String>,
}

type ScanResult = Result<Vec<DeviceEntry>, String>;

#[derive(Default)]
pub struct DevicesPanel {
    entries: Vec<DeviceEntry>,
    inbox: Inbox<ScanResult>,
    busy: bool,
    scanned: bool,
    error: Option<String>,
    bootsel: BootselPanel,
}

impl DevicesPanel {
    /// A flash dump the user asked to open in the firmware explorer.
    pub fn take_explorer_file(&mut self) -> Option<LoadedFile> {
        self.bootsel.take_explorer_file()
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if let Some(result) = self.inbox.take() {
            self.busy = false;
            self.scanned = true;
            match result {
                Ok(entries) => {
                    self.entries = entries;
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }

        ui.heading("Devices");
        ui.label(concat!(
            "Keyboards exposing a QMK raw HID interface (usage page 0xFF60, usage 0x61). ",
            "Detection only sends read-only queries.",
        ));
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            let label = if cfg!(target_arch = "wasm32") {
                "🔌 Connect…"
            } else {
                "⟳ Refresh"
            };
            if ui
                .add_enabled(!self.busy, egui::Button::new(label))
                .clicked()
            {
                self.busy = true;
                backend::scan(ui.ctx(), &self.inbox);
                #[cfg(not(target_arch = "wasm32"))]
                self.bootsel.refresh();
            }
            if self.busy {
                ui.spinner();
                ui.label("Probing…");
            }
        });
        if cfg!(target_arch = "wasm32") {
            ui.label(
                RichText::new(
                    "WebHID needs a Chromium-based browser; serial numbers are not available.",
                )
                .weak()
                .small(),
            );
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.add_space(8.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            if self.entries.is_empty() && self.scanned && !self.busy {
                ui.label("No raw HID keyboard found.");
            }
            for entry in &self.entries {
                device_card(ui, entry);
                ui.add_space(6.0);
            }
            ui.add_space(12.0);
            ui.separator();
            self.bootsel.ui(ui);
        });
    }
}

fn device_card(ui: &mut Ui, entry: &DeviceEntry) {
    let info = &entry.info;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let title = info.product.as_deref().unwrap_or("Unknown device");
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong().size(16.0));
            if let Some(m) = &info.manufacturer {
                ui.label(RichText::new(m).weak());
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.monospace(format!("{:04x}:{:04x}", info.vendor_id, info.product_id));
            if let Some(serial) = &info.serial_number {
                ui.label(RichText::new("serial").weak());
                ui.monospace(serial);
            }
        });
        ui.add_space(4.0);
        match &entry.caps {
            Ok(caps) => capability_badges(ui, caps),
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, format!("Could not probe: {e}"));
            }
        }
    });
}

fn capability_badges(ui: &mut Ui, caps: &Capabilities) {
    ui.horizontal_wrapped(|ui| {
        match caps.via_protocol {
            Some(v) => badge(ui, &format!("VIA v{v}"), Tone::Good),
            None => badge(ui, "VIA: no answer", Tone::Neutral),
        };
        match &caps.vial {
            Some(id) => badge(ui, &format!("Vial v{}", id.protocol), Tone::Good)
                .on_hover_text(format!("Keyboard UID {}", id.uid_hex())),
            None if caps.vial_serial => badge(ui, "Vial serial, no answer", Tone::Warn),
            None => badge(ui, "Vial: no", Tone::Neutral),
        };
        match &caps.display {
            DisplayStatus::Installed(d) => badge(
                ui,
                &format!(
                    "KeebScreen v{}.{} · {}×{}",
                    d.proto_major, d.proto_minor, d.width, d.height
                ),
                Tone::Good,
            ),
            DisplayStatus::NotInstalled => badge(ui, "KeebScreen: not installed", Tone::Warn),
            DisplayStatus::Error(code) => {
                badge(ui, &format!("KeebScreen: error 0x{code:02X}"), Tone::Warn)
            }
            DisplayStatus::Unknown => badge(ui, "KeebScreen: no answer", Tone::Neutral),
        };
    });
    if let Some(id) = &caps.vial {
        ui.label(
            RichText::new(format!("Vial UID {}", id.uid_hex()))
                .monospace()
                .weak()
                .small(),
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod backend {
    use std::time::Duration;

    use keebscreen_core::device::probe_blocking;
    use keebscreen_core::transport::native::{HidapiTransport, api, list_raw_hid};

    use super::{DeviceEntry, PROBE_TIMEOUT_MS, ScanResult};
    use crate::platform::Inbox;

    /// Enumerates and probes on a worker thread (hidapi calls block).
    pub fn scan(ctx: &egui::Context, inbox: &Inbox<ScanResult>) {
        let ctx = ctx.clone();
        let inbox = inbox.clone();
        std::thread::spawn(move || {
            inbox.put(scan_blocking());
            ctx.request_repaint();
        });
    }

    fn scan_blocking() -> ScanResult {
        let mut api = api().map_err(|e| e.to_string())?;
        let infos = list_raw_hid(&mut api).map_err(|e| e.to_string())?;
        Ok(infos
            .into_iter()
            .map(|info| {
                let caps = HidapiTransport::open(&api, &info)
                    .and_then(|mut t| {
                        probe_blocking(&mut t, Duration::from_millis(PROBE_TIMEOUT_MS))
                    })
                    .map(|mut caps| {
                        caps.record_serial(info.serial_number.as_deref());
                        caps
                    })
                    .map_err(|e| e.to_string());
                DeviceEntry { info, caps }
            })
            .collect())
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    use keebscreen_core::device::{Capabilities, probe_requests};
    use keebscreen_core::display::DEFAULT_CHANNEL;
    use keebscreen_core::transport::{
        HidInterfaceInfo, RAW_HID_USAGE, RAW_HID_USAGE_PAGE, REPORT_SIZE, Report,
    };
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::prelude::Closure;
    use web_sys::{HidDevice, HidDeviceFilter, HidDeviceRequestOptions, HidInputReportEvent};

    use super::{DeviceEntry, PROBE_TIMEOUT_MS, ScanResult};
    use crate::platform::{Inbox, spawn};

    fn js_err(e: &wasm_bindgen::JsValue) -> String {
        e.as_string().unwrap_or_else(|| format!("{e:?}"))
    }

    /// Asks the browser for raw HID devices (WebHID chooser), then probes them.
    pub fn scan(ctx: &egui::Context, inbox: &Inbox<ScanResult>) {
        let ctx = ctx.clone();
        let inbox = inbox.clone();
        spawn(async move {
            inbox.put(connect().await);
            ctx.request_repaint();
        });
    }

    async fn connect() -> ScanResult {
        let window = web_sys::window().ok_or("no window")?;
        let hid = window.navigator().hid();
        if hid.is_undefined() {
            return Err("WebHID is not available in this browser.".into());
        }
        let filter = HidDeviceFilter::new();
        filter.set_usage_page(RAW_HID_USAGE_PAGE);
        filter.set_usage(RAW_HID_USAGE);
        let options = HidDeviceRequestOptions::new(&[filter]);
        let devices = hid.request_device(&options).await.map_err(|e| js_err(&e))?;
        let mut entries = Vec::new();
        for device in devices.iter() {
            entries.push(probe(device).await);
        }
        Ok(entries)
    }

    async fn probe(device: HidDevice) -> DeviceEntry {
        let info = HidInterfaceInfo {
            path: String::new(),
            vendor_id: device.vendor_id(),
            product_id: device.product_id(),
            usage_page: RAW_HID_USAGE_PAGE,
            usage: RAW_HID_USAGE,
            manufacturer: None,
            product: Some(device.product_name()),
            serial_number: None,
        };
        let caps = probe_caps(&device).await;
        DeviceEntry { info, caps }
    }

    async fn probe_caps(device: &HidDevice) -> Result<Capabilities, String> {
        if !device.opened() {
            device.open().await.map_err(|e| js_err(&e))?;
        }
        let queue: Rc<RefCell<VecDeque<Report>>> = Rc::default();
        let sink = Rc::clone(&queue);
        let on_report =
            Closure::<dyn FnMut(HidInputReportEvent)>::new(move |ev: HidInputReportEvent| {
                let data = ev.data();
                let mut report = [0u8; REPORT_SIZE];
                let len = data.byte_length().min(REPORT_SIZE);
                for (i, b) in report.iter_mut().enumerate().take(len) {
                    *b = data.get_uint8(i);
                }
                sink.borrow_mut().push_back(report);
            });
        device.set_oninputreport(Some(on_report.as_ref().unchecked_ref()));

        let mut caps = Capabilities::default();
        let mut result = Ok(());
        for req in probe_requests(DEFAULT_CHANNEL, 1) {
            let mut data = req.report;
            let sent = match device.send_report_with_u8_slice(0, &mut data) {
                Ok(promise) => promise.await.map(|_| ()),
                Err(e) => Err(e),
            };
            if let Err(e) = sent {
                result = Err(js_err(&e));
                break;
            }
            let answer = wait_for(&queue, |r| req.matches(r)).await;
            caps.record(req.kind, answer.as_ref());
        }
        device.set_oninputreport(None);
        drop(on_report);
        let _ = device.close().await;
        result.map(|()| caps)
    }

    /// Waits up to `PROBE_TIMEOUT_MS` for a queued report accepted by `matches`.
    async fn wait_for(
        queue: &Rc<RefCell<VecDeque<Report>>>,
        matches: impl Fn(&Report) -> bool,
    ) -> Option<Report> {
        let deadline = js_sys::Date::now() + PROBE_TIMEOUT_MS as f64;
        loop {
            while let Some(r) = queue.borrow_mut().pop_front() {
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

    async fn sleep_ms(ms: i32) {
        let promise = js_sys::Promise::new(&mut |resolve, _reject| {
            if let Some(w) = web_sys::window() {
                let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
            }
        });
        let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
    }
}
