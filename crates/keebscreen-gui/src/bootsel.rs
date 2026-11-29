// SPDX-License-Identifier: GPL-2.0-or-later

//! RP2040 boards in BOOTSEL mode: read the whole flash over PICOBOOT and
//! hand the dump to the firmware explorer. The protocol (read commands
//! only) lives in `keebscreen_core::picoboot`; this module is UI only.

use egui::{RichText, Ui};
use keebscreen_core::picoboot::usb::{DeviceInfo, Picoboot};
use keebscreen_core::picoboot::{FlashSize, RP2040_BOOTSEL_PID, RPI_VID};

use crate::platform::{self, Inbox, LoadedFile};
use crate::widgets::{Tone, badge};

const SIZES: [(&str, FlashSize); 5] = [
    ("Auto", FlashSize::Auto),
    ("2 MB", FlashSize::Bytes(2 << 20)),
    ("4 MB", FlashSize::Bytes(4 << 20)),
    ("8 MB", FlashSize::Bytes(8 << 20)),
    ("16 MB", FlashSize::Bytes(16 << 20)),
];

const DUMP_NAME: &str = "rp2040_flash.bin";

type DumpResult = Result<Vec<u8>, String>;

#[derive(Default)]
pub struct BootselPanel {
    devices: Vec<DeviceInfo>,
    list_inbox: Inbox<Result<Vec<DeviceInfo>, String>>,
    listed: bool,
    size: usize,
    busy: bool,
    progress_inbox: Inbox<(u32, u32)>,
    progress: Option<(u32, u32)>,
    result_inbox: Inbox<DumpResult>,
    dump: Option<Vec<u8>>,
    message: Option<(Tone, String)>,
    to_explorer: Option<LoadedFile>,
}

impl BootselPanel {
    /// Looks for boards in BOOTSEL mode (native only: listing needs no
    /// permission prompt there).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn refresh(&mut self) {
        let result = keebscreen_core::picoboot::usb::list_bootsel().map_err(|e| e.to_string());
        self.list_inbox.put(result);
    }

    /// A finished dump the user wants to see in the explorer.
    pub fn take_explorer_file(&mut self) -> Option<LoadedFile> {
        self.to_explorer.take()
    }

    fn poll(&mut self) {
        if let Some(result) = self.list_inbox.take() {
            self.listed = true;
            match result {
                Ok(devices) => self.devices = devices,
                Err(e) => self.message = Some((Tone::Warn, e)),
            }
        }
        if let Some(p) = self.progress_inbox.take() {
            self.progress = Some(p);
        }
        if let Some(result) = self.result_inbox.take() {
            self.busy = false;
            match result {
                Ok(bytes) => {
                    self.message = Some((
                        Tone::Good,
                        format!(
                            "Read {}. The board stays in BOOTSEL: press reset or replug it to restart the firmware.",
                            size_label(bytes.len())
                        ),
                    ));
                    self.dump = Some(bytes);
                }
                Err(e) => self.message = Some((Tone::Warn, e)),
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll();
        ui.heading("Bootloader (BOOTSEL)");
        ui.label(concat!(
            "To read a board's firmware, put it in BOOTSEL mode: double-tap reset ",
            "(KeebScreen firmware) or hold BOOTSEL while plugging it in. ",
            "Only read commands are sent; the flash is never written.",
        ));
        ui.add_space(6.0);

        #[cfg(target_arch = "wasm32")]
        if ui
            .add_enabled(!self.busy, egui::Button::new("🔌 Connect BOOTSEL…"))
            .on_hover_text("WebUSB, Chromium-based browsers only")
            .clicked()
        {
            backend::request(ui.ctx(), &self.list_inbox);
        }

        if self.devices.is_empty() {
            if self.listed {
                ui.label(RichText::new("No RP2040 in BOOTSEL mode found.").weak());
            }
        } else {
            for index in 0..self.devices.len() {
                self.device_card(ui, index);
                ui.add_space(6.0);
            }
        }
        if let Some((tone, text)) = &self.message {
            let color = match tone {
                Tone::Good => ui.visuals().text_color(),
                _ => ui.visuals().warn_fg_color,
            };
            ui.colored_label(color, text);
        }
        if self.dump.is_some() {
            self.dump_actions(ui);
        }
    }

    fn device_card(&mut self, ui: &mut Ui, index: usize) {
        let info = self.devices[index].clone();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let title = info.product_string().unwrap_or("RP2040 boot ROM");
                ui.label(RichText::new(title).strong().size(16.0));
                if let Some(m) = info.manufacturer_string() {
                    ui.label(RichText::new(m).weak());
                }
                badge(ui, "BOOTSEL", Tone::Good);
            });
            ui.horizontal_wrapped(|ui| {
                ui.monospace(format!("{RPI_VID:04x}:{RP2040_BOOTSEL_PID:04x}"));
                if let Some(serial) = info.serial_number() {
                    ui.label(RichText::new("serial").weak());
                    ui.monospace(serial);
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!self.busy, |ui| {
                    egui::ComboBox::from_id_salt(("flash-size", index))
                        .selected_text(SIZES[self.size].0)
                        .show_ui(ui, |ui| {
                            for (i, (label, _)) in SIZES.iter().enumerate() {
                                ui.selectable_value(&mut self.size, i, *label);
                            }
                        })
                        .response
                        .on_hover_text("Auto detects the flash size like `picotool save -a`");
                    if ui.button("💾 Dump flash").clicked() {
                        self.busy = true;
                        self.dump = None;
                        self.message = None;
                        self.progress = None;
                        backend::dump(
                            ui.ctx(),
                            info.clone(),
                            SIZES[self.size].1,
                            &self.progress_inbox,
                            &self.result_inbox,
                        );
                    }
                });
            });
            if self.busy {
                let (done, total) = self.progress.unwrap_or((0, 0));
                let fraction = if total == 0 {
                    0.0
                } else {
                    done as f32 / total as f32
                };
                let text = if total == 0 {
                    "Connecting…".to_owned()
                } else {
                    format!(
                        "{} / {}",
                        size_label(done as usize),
                        size_label(total as usize)
                    )
                };
                ui.add(egui::ProgressBar::new(fraction).text(text).animate(true));
            }
        });
    }

    fn dump_actions(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("🔍 Open in Firmware explorer").clicked()
                && let Some(bytes) = &self.dump
            {
                self.to_explorer = Some(LoadedFile {
                    name: DUMP_NAME.to_owned(),
                    bytes: bytes.clone(),
                });
            }
            if ui.button("💾 Save .bin…").clicked()
                && let Some(bytes) = &self.dump
            {
                self.message = match platform::save_files(&[(DUMP_NAME.to_owned(), bytes.clone())])
                {
                    Ok(Some(path)) => Some((Tone::Good, format!("Saved {path}"))),
                    Ok(None) => None,
                    Err(e) => Some((Tone::Warn, e)),
                };
            }
        });
    }
}

fn size_label(bytes: usize) -> String {
    const MB: usize = 1 << 20;
    if bytes >= MB && bytes.is_multiple_of(MB) {
        format!("{} MB", bytes / MB)
    } else {
        format!("{} KB", bytes / 1024)
    }
}

/// Runs the dump in the background and reports progress.
async fn run_dump(
    info: DeviceInfo,
    size: FlashSize,
    progress: Inbox<(u32, u32)>,
    ctx: egui::Context,
) -> DumpResult {
    let mut picoboot = Picoboot::open(&info).await.map_err(|e| e.to_string())?;
    picoboot
        .dump_flash(size, |done, total| {
            progress.put((done, total));
            ctx.request_repaint();
        })
        .await
        .map_err(|e| e.to_string())
}

#[cfg(not(target_arch = "wasm32"))]
mod backend {
    use keebscreen_core::picoboot::FlashSize;
    use keebscreen_core::picoboot::usb::DeviceInfo;

    use super::{DumpResult, run_dump};
    use crate::platform::Inbox;

    /// USB transfers block natively: run the async dump on a worker thread.
    pub fn dump(
        ctx: &egui::Context,
        info: DeviceInfo,
        size: FlashSize,
        progress: &Inbox<(u32, u32)>,
        result: &Inbox<DumpResult>,
    ) {
        let ctx = ctx.clone();
        let progress = progress.clone();
        let result = result.clone();
        std::thread::spawn(move || {
            result.put(pollster::block_on(run_dump(
                info,
                size,
                progress,
                ctx.clone(),
            )));
            ctx.request_repaint();
        });
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    use keebscreen_core::picoboot::FlashSize;
    use keebscreen_core::picoboot::usb::{DeviceInfo, request_bootsel};

    use super::{DumpResult, run_dump};
    use crate::platform::{Inbox, spawn};

    /// `WebUSB` chooser for an RP2040 in BOOTSEL mode.
    pub fn request(ctx: &egui::Context, inbox: &Inbox<Result<Vec<DeviceInfo>, String>>) {
        let ctx = ctx.clone();
        let inbox = inbox.clone();
        spawn(async move {
            let result = request_bootsel()
                .await
                .map(|d| d.into_iter().collect())
                .map_err(|e| e.to_string());
            inbox.put(result);
            ctx.request_repaint();
        });
    }

    pub fn dump(
        ctx: &egui::Context,
        info: DeviceInfo,
        size: FlashSize,
        progress: &Inbox<(u32, u32)>,
        result: &Inbox<DumpResult>,
    ) {
        let ctx = ctx.clone();
        let progress = progress.clone();
        let result = result.clone();
        spawn(async move {
            result.put(run_dump(info, size, progress, ctx.clone()).await);
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_naturally() {
        assert_eq!(size_label(2 << 20), "2 MB");
        assert_eq!(size_label(512 * 1024), "512 KB");
        assert_eq!(size_label(3 << 19), "1536 KB");
    }
}
