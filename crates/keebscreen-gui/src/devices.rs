// SPDX-License-Identifier: GPL-2.0-or-later

//! Devices section: list raw HID interfaces (usage page `0xFF60` / usage
//! `0x61`) and probe what they support. The probe is **read-only** and
//! defined in `keebscreen_core::device`; this module only moves reports.

use egui::{RichText, Ui};
use keebscreen_core::device::{Capabilities, DisplayStatus};
use keebscreen_core::transport::HidInterfaceInfo;

use crate::bootsel::BootselPanel;
use crate::display_link::{DeviceHandle, Target};
use crate::keymap_link::KeymapTarget;
use crate::platform::{Inbox, LoadedFile};
use crate::widgets::{Tone, badge};

/// How long to wait for each probe answer.
const PROBE_TIMEOUT_MS: u64 = 300;

/// A raw HID interface and what the probe found.
pub struct DeviceEntry {
    pub info: HidInterfaceInfo,
    pub caps: Result<Capabilities, String>,
    /// The WebHID device, to talk to it again later.
    #[cfg(target_arch = "wasm32")]
    pub device: web_sys::HidDevice,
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
    /// A scan finished since the last [`DevicesPanel::take_scan_update`].
    updated: bool,
}

impl DevicesPanel {
    /// A flash dump the user asked to open in the firmware explorer.
    pub fn take_explorer_file(&mut self) -> Option<LoadedFile> {
        self.bootsel.take_explorer_file()
    }

    /// Whether a scan finished since the last call.
    pub fn take_scan_update(&mut self) -> bool {
        std::mem::take(&mut self.updated)
    }

    /// The first keyboard whose display module answered.
    pub fn display_target(&self) -> Option<Target> {
        self.entries.iter().find_map(|e| {
            let Ok(caps) = &e.caps else { return None };
            let DisplayStatus::Installed(info) = &caps.display else {
                return None;
            };
            Some(Target {
                name: device_name(&e.info),
                handle: handle(e),
                info: info.clone(),
                layer_count: caps.layer_count,
            })
        })
    }

    /// The first keyboard whose keymap can be read (VIA + Vial).
    pub fn keymap_target(&self) -> Option<KeymapTarget> {
        self.entries.iter().find_map(|e| {
            let Ok(caps) = &e.caps else { return None };
            caps.has_keymap().then(|| KeymapTarget {
                name: device_name(&e.info),
                handle: handle(e),
                caps: caps.clone(),
            })
        })
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if let Some(result) = self.inbox.take() {
            self.busy = false;
            self.scanned = true;
            self.updated = true;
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

fn device_name(info: &HidInterfaceInfo) -> String {
    info.product
        .clone()
        .unwrap_or_else(|| format!("{:04x}:{:04x}", info.vendor_id, info.product_id))
}

/// Tooltip of a "no answer" badge.
fn no_answer() -> String {
    format!("The keyboard didn't answer within {PROBE_TIMEOUT_MS} ms")
}

#[cfg(not(target_arch = "wasm32"))]
fn handle(entry: &DeviceEntry) -> DeviceHandle {
    entry.info.clone()
}

#[cfg(target_arch = "wasm32")]
fn handle(entry: &DeviceEntry) -> DeviceHandle {
    entry.device.clone()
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
            if let Some(serial) = info.serial_number.as_ref().filter(|s| !s.is_empty()) {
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
            None => badge(ui, "VIA: no answer", Tone::Neutral).on_hover_text(no_answer()),
        };
        match &caps.vial {
            Some(id) => badge(ui, &format!("Vial v{}", id.protocol), Tone::Good)
                .on_hover_text(format!("Keyboard UID {}", id.uid_hex())),
            None if caps.vial_serial => {
                badge(ui, "Vial serial, no answer", Tone::Warn).on_hover_text(no_answer())
            }
            None => badge(ui, "Vial: no", Tone::Neutral),
        };
        match &caps.display {
            DisplayStatus::Installed(d) => {
                let (maj, min, patch) = d.module_version;
                let tone = if d.check_supported().is_ok() {
                    Tone::Good
                } else {
                    Tone::Warn
                };
                badge(
                    ui,
                    &format!("KeebScreen v{maj}.{min}.{patch} · {}×{}", d.width, d.height),
                    tone,
                )
                .on_hover_text(match d.check_supported() {
                    Ok(()) => format!("Display protocol {}.{}", d.proto_major, d.proto_minor),
                    Err(e) => e.to_string(),
                });
                if d.has_persistent_storage() {
                    let (used, total) = d.storage_usage();
                    badge(
                        ui,
                        &format!(
                            "saved {}/{} slots · {used}/{total} B",
                            d.stored_slots.count_ones(),
                            d.slot_count
                        ),
                        Tone::Neutral,
                    )
                    .on_hover_text(format!("At power-up: {}", d.boot()))
                } else {
                    badge(ui, &format!("{} RAM slot(s)", d.slot_count), Tone::Neutral)
                        .on_hover_text("No flash storage: images are lost on power-off")
                }
            }
            DisplayStatus::NotInstalled => badge(ui, "KeebScreen: not installed", Tone::Warn),
            DisplayStatus::Error(code) => {
                badge(ui, &format!("KeebScreen: error 0x{code:02X}"), Tone::Warn)
            }
            DisplayStatus::Unknown => {
                badge(ui, "KeebScreen: no answer", Tone::Neutral).on_hover_text(no_answer())
            }
        };
        if let Some(n) = caps.layer_count {
            badge(ui, &format!("{n} layers"), Tone::Neutral);
        }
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
    use keebscreen_core::device::{Capabilities, probe_requests};
    use keebscreen_core::display::DEFAULT_CHANNEL;
    use keebscreen_core::transport::{HidInterfaceInfo, RAW_HID_USAGE, RAW_HID_USAGE_PAGE};
    use web_sys::{HidDevice, HidDeviceFilter, HidDeviceRequestOptions};

    use super::{DeviceEntry, PROBE_TIMEOUT_MS, ScanResult};
    use crate::platform::{Inbox, spawn};
    use crate::webhid::{Session, js_err};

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
        DeviceEntry { info, caps, device }
    }

    async fn probe_caps(device: &HidDevice) -> Result<Capabilities, String> {
        let session = Session::open(device).await?;
        let mut caps = Capabilities::default();
        let mut result = Ok(());
        for req in probe_requests(DEFAULT_CHANNEL, 1) {
            if let Err(e) = session.send(&req.report).await {
                result = Err(e);
                break;
            }
            let answer = session
                .wait_for(PROBE_TIMEOUT_MS as f64, |r| req.matches(r))
                .await;
            caps.record(req.kind, answer.as_ref());
        }
        session.close().await;
        result.map(|()| caps)
    }
}
