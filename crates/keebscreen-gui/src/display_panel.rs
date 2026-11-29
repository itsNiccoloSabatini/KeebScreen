// SPDX-License-Identifier: GPL-2.0-or-later

//! Display section: shown once a keyboard's `keebscreen` module answers.
//! Live preview over raw HID: send the Image section's frame, or go back to
//! the keymap's default image. Nothing is written to flash.

use egui::{RichText, Sense, Ui, vec2};
use keebscreen_core::display::Mode;

use crate::display_link::DisplayLink;
use crate::image_panel::{ImagePanel, status_line};
use crate::widgets::{self, OLED_OFF, Tone, badge};

const ZOOM: f32 = 4.0;

pub fn ui(ui: &mut Ui, link: &mut DisplayLink, image: &mut ImagePanel) {
    ui.heading("Display");
    let Some(target) = link.target().cloned() else {
        ui.label("No connected keyboard reports the KeebScreen firmware module.");
        return;
    };
    let info = &target.info;
    let (maj, min, patch) = info.module_version;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&target.name).strong().size(16.0));
        badge(ui, &format!("KeebScreen v{maj}.{min}.{patch}"), Tone::Good);
        badge(
            ui,
            &format!("{}×{}", info.width, info.height),
            Tone::Neutral,
        );
        if info.has_persistent_storage() {
            badge(ui, "persistent storage", Tone::Neutral);
        } else {
            badge(ui, "RAM only", Tone::Neutral)
                .on_hover_text("Frames are lost when the keyboard restarts");
        }
        let mode = match info.mode {
            m if m == Mode::Firmware as u8 => "showing: default image".to_owned(),
            m if m == Mode::Off as u8 => "showing: nothing".to_owned(),
            m if m == Mode::Slot as u8 => "showing: sent frame".to_owned(),
            m => format!("mode 0x{m:02X}"),
        };
        ui.label(RichText::new(mode).weak());
    });
    if let Err(e) = info.check_supported() {
        widgets::notice(ui, &format!("This display can't be driven: {e}"));
        return;
    }
    ui.add_space(8.0);

    ui.strong("Preview");
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    match (image.frame(), image.texture()) {
        (Some(frame), Some(texture)) if (frame.width(), frame.height()) == (w, h) => {
            let size = vec2(w as f32 * ZOOM, h as f32 * ZOOM);
            egui::Frame::new()
                .fill(OLED_OFF)
                .inner_margin(12.0)
                .corner_radius(6.0)
                .show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter_at(rect).image(
                        texture.id(),
                        rect,
                        widgets::full_uv(),
                        egui::Color32::WHITE,
                    );
                });
            ui.label(RichText::new("The frame from the Image section.").weak());
        }
        (Some(frame), _) => {
            ui.label(format!(
                "The Image section makes {}×{} frames; this display needs {w}×{h}.",
                frame.width(),
                frame.height()
            ));
            if ui.button(format!("Use {w}×{h}")).clicked() {
                image.set_target_size(w, h);
            }
        }
        _ => {
            ui.label("Open an image in the Image section to preview it here.");
        }
    }
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        let blocker = link.send_blocker(image.frame());
        let send = ui.add_enabled(blocker.is_none(), egui::Button::new("📤 Send to display"));
        let send = match &blocker {
            Some(why) => send.on_disabled_hover_text(why),
            None => send.on_hover_text("Upload to the keyboard's RAM and show it"),
        };
        if send.clicked()
            && let Some(frame) = image.frame()
        {
            link.send(ui.ctx(), frame);
        }
        if ui
            .add_enabled(!link.is_busy(), egui::Button::new("↺ Reset to default"))
            .on_hover_text("Show the keymap's own image again")
            .clicked()
        {
            link.reset(ui.ctx());
        }
    });
    link_status(ui, link);
}

/// Progress bar while a job runs, then its outcome.
pub fn link_status(ui: &mut Ui, link: &DisplayLink) {
    if let Some(p) = link.progress() {
        ui.add(egui::ProgressBar::new(p).show_percentage());
    } else if link.is_busy() {
        ui.spinner();
    }
    if let Some(status) = &link.status {
        status_line(ui, status);
    }
}
