// SPDX-License-Identifier: GPL-2.0-or-later

//! RP2040 boards in BOOTSEL mode: read the whole flash over PICOBOOT, keep
//! every dump in the dated backup store and restore one with a click
//! (desktop only). Protocol and store live in `keebscreen_core`
//! (`picoboot`, `backups`); this module is UI only.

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

/// What a background job reports while it runs: phase, done, total bytes.
type Progress = Inbox<(&'static str, u32, u32)>;

enum JobDone {
    Dumped {
        bytes: Vec<u8>,
        label: String,
    },
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Restored {
        name: String,
        written: u32,
        skipped: u32,
    },
}

type JobResult = Result<JobDone, String>;

#[derive(Default)]
pub struct BootselPanel {
    devices: Vec<DeviceInfo>,
    list_inbox: Inbox<Result<Vec<DeviceInfo>, String>>,
    listed: bool,
    size: usize,
    busy: bool,
    progress_inbox: Progress,
    progress: Option<(&'static str, u32, u32)>,
    result_inbox: Inbox<JobResult>,
    dump: Option<Vec<u8>>,
    message: Option<(Tone, String)>,
    to_explorer: Option<LoadedFile>,
    #[cfg(not(target_arch = "wasm32"))]
    store: store::StoreUi,
}

impl BootselPanel {
    /// Looks for boards in BOOTSEL mode and re-reads the backup store
    /// (native only: listing needs no permission prompt there).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn refresh(&mut self) {
        let result = keebscreen_core::picoboot::usb::list_bootsel().map_err(|e| e.to_string());
        self.list_inbox.put(result);
        self.store.reload();
    }

    /// A dump or backup the user wants to see in the explorer.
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
            self.message = Some(match result {
                Ok(JobDone::Dumped { bytes, label }) => {
                    let text = self.dumped(&bytes, &label);
                    self.dump = Some(bytes);
                    (Tone::Good, text)
                }
                Ok(JobDone::Restored {
                    name,
                    written,
                    skipped,
                }) => (
                    Tone::Good,
                    format!(
                        "Restored {name}: {written} sectors rewritten and verified, {skipped} already identical. The board is restarting its firmware."
                    ),
                ),
                Err(e) => (Tone::Warn, e),
            });
        }
    }

    /// Message after a dump; natively the dump is also saved to the store.
    #[cfg_attr(target_arch = "wasm32", allow(clippy::unused_self))]
    fn dumped(&mut self, bytes: &[u8], label: &str) -> String {
        let read = format!("Read {}.", size_label(bytes.len()));
        #[cfg(not(target_arch = "wasm32"))]
        let read = match self.store.save(bytes, label) {
            Ok(path) => format!("{read} Backup saved to {path}."),
            Err(e) => format!("{read} Could not save the backup: {e}"),
        };
        #[cfg(target_arch = "wasm32")]
        let _ = label;
        format!("{read} The board stays in BOOTSEL: replug it to restart the firmware.")
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll();
        ui.heading("Bootloader (BOOTSEL)");
        ui.label(concat!(
            "To read or restore a board's firmware, put it in BOOTSEL mode: hold the ",
            "BOOTSEL button while plugging in USB. Dumping only reads the flash.",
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
        if self.busy {
            progress_bar(ui, self.progress);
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

        #[cfg(not(target_arch = "wasm32"))]
        self.backups_ui(ui);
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
                        self.start();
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
        });
    }

    fn start(&mut self) {
        self.busy = true;
        self.dump = None;
        self.message = None;
        self.progress = None;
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
            if ui.button("💾 Save a copy…").clicked()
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

    /// Backup list with restore (desktop only).
    #[cfg(not(target_arch = "wasm32"))]
    fn backups_ui(&mut self, ui: &mut Ui) {
        ui.add_space(12.0);
        let target = self.devices.first().cloned();
        let target_serial = target
            .as_ref()
            .and_then(|t| t.serial_number().map(str::to_owned));
        match self
            .store
            .ui(ui, !self.busy && target.is_some(), target_serial.as_deref())
        {
            Some(store::Action::Open(file)) => self.to_explorer = Some(file),
            Some(store::Action::Restore { name, image }) => {
                if let Some(info) = target {
                    self.start();
                    backend::restore(
                        ui.ctx(),
                        info,
                        name,
                        image,
                        &self.progress_inbox,
                        &self.result_inbox,
                    );
                }
            }
            None => {}
        }
    }
}

fn progress_bar(ui: &mut Ui, progress: Option<(&'static str, u32, u32)>) {
    let (phase, done, total) = progress.unwrap_or(("Connecting…", 0, 0));
    let fraction = if total == 0 {
        0.0
    } else {
        done as f32 / total as f32
    };
    let text = if total == 0 {
        phase.to_owned()
    } else {
        format!(
            "{phase} {} / {}",
            size_label(done as usize),
            size_label(total as usize)
        )
    };
    ui.add(egui::ProgressBar::new(fraction).text(text).animate(true));
}

pub fn size_label(bytes: usize) -> String {
    const MB: usize = 1 << 20;
    if bytes >= MB && bytes.is_multiple_of(MB) {
        format!("{} MB", bytes / MB)
    } else {
        format!("{} KB", bytes / 1024)
    }
}

/// Reads the whole flash in the background.
async fn run_dump(
    info: DeviceInfo,
    size: FlashSize,
    progress: Progress,
    ctx: egui::Context,
) -> JobResult {
    let label = keebscreen_core::backups::rp2040_label(info.serial_number());
    let mut picoboot = Picoboot::open(&info).await.map_err(|e| e.to_string())?;
    let bytes = picoboot
        .dump_flash(size, |done, total| {
            progress.put(("Reading", done, total));
            ctx.request_repaint();
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(JobDone::Dumped { bytes, label })
}

/// Restores `image` (skipping identical sectors), then reboots the board.
#[cfg(not(target_arch = "wasm32"))]
async fn run_restore(
    info: DeviceInfo,
    name: String,
    image: Vec<u8>,
    progress: Progress,
    ctx: egui::Context,
) -> JobResult {
    use keebscreen_core::picoboot::restore::{REBOOT_DELAY_MS, reboot, restore_flash};
    let mut picoboot = Picoboot::open(&info).await.map_err(|e| e.to_string())?;
    let report = restore_flash(&mut picoboot, &image, |done, total| {
        progress.put(("Restoring", done, total));
        ctx.request_repaint();
    })
    .await
    .map_err(|e| e.to_string())?;
    reboot(&mut picoboot, REBOOT_DELAY_MS)
        .await
        .map_err(|e| format!("restored and verified, but the reboot failed: {e}"))?;
    Ok(JobDone::Restored {
        name,
        written: report.written,
        skipped: report.skipped,
    })
}

#[cfg(not(target_arch = "wasm32"))]
mod store {
    //! The dated backup folder: `backups/` of the repo when started with
    //! `just gui` (`KEEBSCREEN_BACKUPS`), else `./backups`.

    use std::path::PathBuf;

    use chrono::{Datelike as _, Local, Timelike as _};
    use egui::{RichText, Ui};
    use keebscreen_core::backups::{
        BackupEntry, Timestamp, list_backups, save_backup, serial_from_name,
    };
    use keebscreen_core::picoboot::write::check_rp2040_image;

    use super::size_label;
    use crate::platform::LoadedFile;

    pub enum Action {
        Open(LoadedFile),
        Restore { name: String, image: Vec<u8> },
    }

    #[derive(Default)]
    pub struct StoreUi {
        entries: Vec<BackupEntry>,
        loaded: bool,
        error: Option<String>,
        confirm: Option<Pending>,
    }

    /// A restore waiting for confirmation: the file is read and checked as
    /// soon as the user clicks Restore, so problems show in the dialog.
    struct Pending {
        entry: BackupEntry,
        image: Result<Vec<u8>, String>,
    }

    impl Pending {
        fn new(entry: BackupEntry) -> Self {
            let image = StoreUi::read(&entry).and_then(|image| {
                check_rp2040_image(&image)
                    .map(|()| image)
                    .map_err(|e| e.to_string())
            });
            Self { entry, image }
        }
    }

    pub fn root() -> PathBuf {
        std::env::var_os("KEEBSCREEN_BACKUPS")
            .map_or_else(|| PathBuf::from("backups"), PathBuf::from)
    }

    fn now() -> Timestamp {
        let t = Local::now();
        Timestamp {
            year: t.year(),
            month: t.month(),
            day: t.day(),
            hour: t.hour(),
            minute: t.minute(),
            second: t.second(),
        }
    }

    impl StoreUi {
        pub fn reload(&mut self) {
            self.loaded = true;
            match list_backups(&root()) {
                Ok(entries) => {
                    self.entries = entries;
                    self.error = None;
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }

        pub fn save(&mut self, bytes: &[u8], label: &str) -> Result<String, String> {
            let path = save_backup(&root(), now(), label, bytes).map_err(|e| e.to_string())?;
            self.reload();
            Ok(path.display().to_string())
        }

        fn read(entry: &BackupEntry) -> Result<Vec<u8>, String> {
            std::fs::read(&entry.path).map_err(|e| format!("{}: {e}", entry.path.display()))
        }

        /// The list, plus the restore confirmation dialog.
        pub fn ui(
            &mut self,
            ui: &mut Ui,
            can_restore: bool,
            target_serial: Option<&str>,
        ) -> Option<Action> {
            if !self.loaded {
                self.reload();
            }
            let mut action = None;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Backups").strong().size(16.0));
                ui.label(
                    RichText::new(root().display().to_string())
                        .monospace()
                        .weak(),
                );
                if ui.small_button("⟳").on_hover_text("Reload").clicked() {
                    self.reload();
                }
            });
            if let Some(e) = &self.error {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
            if self.entries.is_empty() {
                ui.label(RichText::new("No backups yet: every flash dump is saved here.").weak());
            }
            if !can_restore && !self.entries.is_empty() {
                ui.label(
                    RichText::new("Restore needs a board in BOOTSEL mode (press Refresh).")
                        .weak()
                        .small(),
                );
            }
            egui::Grid::new("backups")
                .striped(true)
                .num_columns(4)
                .show(ui, |ui| {
                    for entry in &self.entries {
                        ui.monospace(&entry.relative);
                        ui.label(size_label(
                            usize::try_from(entry.size).unwrap_or(usize::MAX),
                        ));
                        if ui.small_button("🔍 Open").clicked() {
                            match Self::read(entry) {
                                Ok(bytes) => {
                                    action = Some(Action::Open(LoadedFile {
                                        name: entry.relative.replace('/', "_"),
                                        bytes,
                                    }));
                                }
                                Err(e) => self.error = Some(e),
                            }
                        }
                        if ui
                            .add_enabled(can_restore, egui::Button::new("⟲ Restore…").small())
                            .clicked()
                        {
                            self.confirm = Some(Pending::new(entry.clone()));
                        }
                        ui.end_row();
                    }
                });
            if let Some(pending) = &self.confirm {
                match confirm_dialog(ui, pending, target_serial) {
                    Some(true) => {
                        if let Some(Pending {
                            entry,
                            image: Ok(image),
                        }) = self.confirm.take()
                        {
                            action = Some(Action::Restore {
                                name: entry.relative,
                                image,
                            });
                        }
                    }
                    Some(false) => self.confirm = None,
                    None => {}
                }
            }
            action
        }
    }

    /// `Some(true)` to restore, `Some(false)` to cancel, `None` while open.
    fn confirm_dialog(ui: &Ui, pending: &Pending, target_serial: Option<&str>) -> Option<bool> {
        let entry = &pending.entry;
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("restore-confirm")).show(ui.ctx(), |ui| {
            ui.set_max_width(460.0);
            ui.heading("Restore this backup?");
            ui.add_space(6.0);
            ui.monospace(&entry.relative);
            ui.add_space(6.0);
            let warn = ui.visuals().warn_fg_color;
            let error = ui.visuals().error_fg_color;
            match (serial_from_name(&entry.relative), target_serial) {
                (Some(from), Some(to)) if from.eq_ignore_ascii_case(to) => {
                    ui.label(format!("✔ Taken from this board (serial {to})."));
                }
                (Some(from), Some(to)) => {
                    ui.colored_label(
                        error,
                        RichText::new(format!(
                            concat!(
                                "⚠ This backup comes from ANOTHER board (serial {}); the ",
                                "connected board is {}. Only continue if you really mean to ",
                                "copy that board's flash onto this one.",
                            ),
                            from, to
                        ))
                        .strong(),
                    );
                }
                (None, _) => {
                    ui.colored_label(
                        warn,
                        "⚠ The file name doesn't say which board this backup came from.",
                    );
                }
                (Some(_), None) => {
                    ui.colored_label(
                        warn,
                        "⚠ The connected board reports no serial: can't check it matches.",
                    );
                }
            }
            let valid = match &pending.image {
                Ok(_) => {
                    ui.label("✔ Valid RP2040 image (boot2 CRC32 OK).");
                    true
                }
                Err(e) => {
                    ui.colored_label(error, format!("✖ Can't restore this file: {e}"));
                    false
                }
            };
            ui.add_space(6.0);
            let size = size_label(usize::try_from(entry.size).unwrap_or(usize::MAX));
            ui.label(format!(
                concat!(
                    "The first {} of the board's flash will match this file: the firmware, ",
                    "the keymap saved with VIA/Vial and, for a full backup, the images saved ",
                    "with KeebScreen, all as they were when the backup was made. Sectors that ",
                    "already match are skipped; the others are erased, written and read back. ",
                    "Then the board restarts.",
                ),
                size
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(valid, egui::Button::new("⟲ Restore"))
                    .clicked()
                {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        choice
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod backend {
    use keebscreen_core::picoboot::FlashSize;
    use keebscreen_core::picoboot::usb::DeviceInfo;

    use super::{JobResult, Progress, run_dump, run_restore};
    use crate::platform::Inbox;

    /// USB transfers block natively: run jobs on a worker thread.
    fn run(
        ctx: &egui::Context,
        result: &Inbox<JobResult>,
        job: impl Future<Output = JobResult> + Send + 'static,
    ) {
        let ctx = ctx.clone();
        let result = result.clone();
        std::thread::spawn(move || {
            result.put(pollster::block_on(job));
            ctx.request_repaint();
        });
    }

    pub fn dump(
        ctx: &egui::Context,
        info: DeviceInfo,
        size: FlashSize,
        progress: &Progress,
        result: &Inbox<JobResult>,
    ) {
        run(
            ctx,
            result,
            run_dump(info, size, progress.clone(), ctx.clone()),
        );
    }

    pub fn restore(
        ctx: &egui::Context,
        info: DeviceInfo,
        name: String,
        image: Vec<u8>,
        progress: &Progress,
        result: &Inbox<JobResult>,
    ) {
        run(
            ctx,
            result,
            run_restore(info, name, image, progress.clone(), ctx.clone()),
        );
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    use keebscreen_core::picoboot::FlashSize;
    use keebscreen_core::picoboot::usb::{DeviceInfo, request_bootsel};

    use super::{JobResult, Progress, run_dump};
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
        progress: &Progress,
        result: &Inbox<JobResult>,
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
