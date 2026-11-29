// SPDX-License-Identifier: GPL-2.0-or-later

//! Display section: shown once a keyboard's `keebscreen` module answers.
//! "Send" is a preview in the keyboard's RAM; "Save as base image", the
//! base layer image (also shown at startup), a layer's image and "Erase"
//! write its flash, each on an explicit click (erase after a confirmation).

use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};
use keebscreen_core::display::{Boot, DisplayInfo, Mode};

use crate::display_link::DisplayLink;
use crate::image_panel::{ImagePanel, status_line};
use crate::widgets::{self, OLED_OFF, Tone, badge};

const ZOOM: f32 = 4.0;
const THUMB_ZOOM: f32 = 1.0;

/// A flash write waiting for the user's confirmation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Erase,
}

/// How the keyboard picks the image, for tooltips.
const LAYER_RULE: &str = concat!(
    "The display follows the highest active layer, counting the default layer ",
    "set with DF(n). If that layer is 0 or has no image of its own, it shows the ",
    "base image. Send, Show and Reset win until the next layer change.",
);

/// UI state of the section.
#[derive(Default)]
pub struct DisplayPanel {
    /// Slot that Send/Save use.
    slot: u8,
    confirm: Option<Confirm>,
}

impl DisplayPanel {
    pub fn ui(&mut self, ui: &mut Ui, link: &mut DisplayLink, image: &mut ImagePanel) {
        ui.heading("Display");
        let Some(target) = link.target().cloned() else {
            ui.label("No connected keyboard reports the KeebScreen firmware module.");
            return;
        };
        let info = &target.info;
        header(ui, &target.name, info);
        if let Err(e) = info.check_supported() {
            widgets::notice(ui, &format!("This display can't be driven: {e}"));
            return;
        }
        if self.slot >= info.slot_count {
            self.slot = 0;
        }
        ui.add_space(8.0);
        preview(ui, info, image);
        ui.add_space(8.0);
        self.actions(ui, link, image, info);
        link_status(ui, link);

        if info.has_persistent_storage() {
            ui.add_space(12.0);
            ui.separator();
            self.slots_ui(ui, link, info);
        }
        if info.has_persistent_storage() || info.has_layer_map() {
            ui.add_space(12.0);
            ui.separator();
            images_ui(ui, link, info, target.layer_count);
        }
        if !info.has_layer_map() {
            ui.add_space(8.0);
            ui.label(
                RichText::new(
                    "An image per layer needs the KeebScreen module 0.3 or newer (flash a new build).",
                )
                .weak(),
            );
        }
        self.confirm_dialog(ui, link);
    }

    fn actions(
        &mut self,
        ui: &mut Ui,
        link: &mut DisplayLink,
        image: &ImagePanel,
        info: &DisplayInfo,
    ) {
        if info.slot_count > 1 {
            ui.horizontal(|ui| {
                ui.label("Slot");
                egui::ComboBox::from_id_salt("display_slot")
                    .selected_text(slot_label(info, self.slot))
                    .show_ui(ui, |ui| {
                        for s in 0..info.slot_count {
                            ui.selectable_value(&mut self.slot, s, slot_label(info, s));
                        }
                    });
            });
        }
        ui.horizontal_wrapped(|ui| {
            let blocker = link.send_blocker(image.frame());
            let send = ui.add_enabled(blocker.is_none(), egui::Button::new("📤 Send"));
            let send = match &blocker {
                Some(why) => send.on_disabled_hover_text(why),
                None => send.on_hover_text(concat!(
                    "Preview: show it now, in the keyboard's RAM only. ",
                    "Gone after a reset or a power-off; the flash is not touched.",
                )),
            };
            if send.clicked()
                && let Some(frame) = image.frame()
            {
                link.send(ui.ctx(), frame, self.slot);
            }

            let blocker = link.save_blocker(image.frame());
            let save = ui.add_enabled(
                blocker.is_none(),
                egui::Button::new("💾 Save as base image"),
            );
            let save = match &blocker {
                Some(why) => save.on_disabled_hover_text(why),
                None => save.on_hover_text(format!(
                    concat!(
                        "Store it in slot {} of the keyboard's flash as the base layer image: ",
                        "shown at startup and on every layer without an image of its own. ",
                        "Writes the flash (the keyboard pauses for a moment).",
                    ),
                    self.slot
                )),
            };
            if save.clicked()
                && let Some(frame) = image.frame()
            {
                link.save(ui.ctx(), frame, self.slot, true);
            }

            if ui
                .add_enabled(!link.is_busy(), egui::Button::new("↺ Reset to default"))
                .on_hover_text("Show the keymap's own image now (RAM only, nothing is saved)")
                .clicked()
            {
                link.reset(ui.ctx());
            }
        });
        ui.label(
            RichText::new(if info.has_persistent_storage() {
                "Send is only a preview. Save keeps the image across power cycles."
            } else {
                "This firmware keeps images in RAM only: they are gone after a power cycle."
            })
            .weak(),
        );
    }

    fn slots_ui(&mut self, ui: &mut Ui, link: &mut DisplayLink, info: &DisplayInfo) {
        let (used, total) = info.storage_usage();
        ui.horizontal_wrapped(|ui| {
            ui.strong("Saved images");
            ui.label(
                RichText::new(format!(
                    "{} of {} slots · {used} / {total} bytes",
                    info.stored_slots.count_ones(),
                    info.slot_count
                ))
                .weak(),
            );
            if link.reading_thumbnails() {
                ui.spinner();
            }
        });
        ui.add_space(4.0);

        let boot = info.boot();
        let busy = link.is_busy();
        ui.horizontal_wrapped(|ui| {
            for s in 0..info.slot_count {
                self.slot_card(ui, link, info, s);
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !busy && (info.stored_slots != 0 || boot != Boot::Default),
                    egui::Button::new("🗑 Erase saved images"),
                )
                .on_hover_text("Erase every saved image from the keyboard's flash")
                .clicked()
            {
                self.confirm = Some(Confirm::Erase);
            }
        });
    }

    /// One slot: thumbnail read from the keyboard, base badge, actions.
    fn slot_card(&mut self, ui: &mut Ui, link: &mut DisplayLink, info: &DisplayInfo, s: u8) {
        let boot = info.boot();
        let busy = link.is_busy();
        let selected = s == self.slot;
        let stored = info.is_stored(s);
        let is_boot = boot == Boot::Slot(s);
        let stroke = if is_boot {
            Stroke::new(2.0, ui.visuals().selection.bg_fill)
        } else if selected {
            Stroke::new(1.0, ui.visuals().widgets.active.fg_stroke.color)
        } else {
            Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color)
        };
        egui::Frame::group(ui.style())
            .stroke(stroke)
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    let size = vec2(
                        f32::from(info.width) * THUMB_ZOOM,
                        f32::from(info.height) * THUMB_ZOOM,
                    );
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    ui.painter().rect_filled(rect, 2.0, OLED_OFF);
                    if let Some(thumb) = link.thumbnails.get_mut(&s) {
                        let tex = thumb.texture.get_or_insert_with(|| {
                            widgets::frame_texture(ui.ctx(), &format!("slot_{s}"), &thumb.frame)
                        });
                        ui.painter()
                            .image(tex.id(), rect, widgets::full_uv(), Color32::WHITE);
                    } else {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            if stored { "…" } else { "empty" },
                            egui::FontId::proportional(11.0),
                            Color32::from_gray(120),
                        );
                    }
                    if resp
                        .on_hover_text("Use this slot for Send / Save")
                        .clicked()
                    {
                        self.slot = s;
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Slot {s}")).small().strong());
                        if is_boot {
                            badge(ui, "base", Tone::Good)
                                .on_hover_text("The base layer image, also shown at startup");
                        }
                    });
                    if stored && !is_boot {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!busy, egui::Button::new("Show").small())
                                .on_hover_text("Show it now (RAM only)")
                                .clicked()
                            {
                                link.show(ui.ctx(), s);
                            }
                        });
                    }
                });
            });
    }

    fn confirm_dialog(&mut self, ui: &mut Ui, link: &mut DisplayLink) {
        let Some(what) = self.confirm else { return };
        let (title, text, ok) = match what {
            Confirm::Erase => (
                "Erase saved images?",
                concat!(
                    "Every saved image and layer image is erased from the keyboard's flash; ",
                    "the base image goes back to the keymap's default. This can't be undone.",
                ),
                "Erase",
            ),
        };
        let modal = egui::Modal::new(egui::Id::unique("display_confirm")).show(ui.ctx(), |ui| {
            ui.set_max_width(360.0);
            ui.heading(title);
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(ok).clicked() {
                    match what {
                        Confirm::Erase => link.erase(ui.ctx()),
                    }
                    self.confirm = None;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm = None;
                }
            });
        });
        if modal.should_close() {
            self.confirm = None;
        }
    }
}

/// The base layer image (also shown at startup) and one row per layer
/// 1…N the keyboard has: which saved slot each shows, with a thumbnail.
fn images_ui(ui: &mut Ui, link: &mut DisplayLink, info: &DisplayInfo, layer_count: Option<u8>) {
    ui.horizontal_wrapped(|ui| {
        ui.strong("Layer images").on_hover_text(LAYER_RULE);
        ui.label(RichText::new("(?)").weak())
            .on_hover_text(LAYER_RULE);
    });
    let storage = info.has_persistent_storage();
    // With storage only saved slots can be kept.
    let choices: Vec<u8> = (0..info.slot_count)
        .filter(|&s| !storage || info.is_stored(s))
        .collect();
    let busy = link.is_busy();
    egui::Grid::new("layer_images")
        .num_columns(3)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            base_row(ui, link, info, &choices);

            if !info.has_layer_map() {
                return;
            }
            let Some(map) = link.layer_map.clone() else {
                ui.spinner();
                ui.label("Reading the layer map…");
                ui.end_row();
                return;
            };
            let size = u8::try_from(map.slots.len()).unwrap_or(u8::MAX);
            let count = layer_count.unwrap_or(0).min(size);
            let label = |slot: Option<u8>| match slot {
                Some(s) => format!("Slot {s}"),
                None => "same as base".to_owned(),
            };
            for layer in 1..count {
                let current = map.slot(layer);
                ui.horizontal(|ui| {
                    ui.label(format!("Layer {layer}"));
                    if map.active_layer == layer {
                        badge(ui, "active", Tone::Good);
                    }
                });
                let mut chosen = current;
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt(("layer_slot", layer))
                        .selected_text(label(current))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut chosen, None, label(None));
                            for &s in &choices {
                                ui.selectable_value(&mut chosen, Some(s), label(Some(s)));
                            }
                        });
                });
                if chosen != current {
                    link.set_layer(ui.ctx(), layer, chosen);
                }
                thumbnail(ui, link, info, current);
                ui.end_row();
            }
        });
    if info.has_layer_map() && layer_count.is_none() {
        ui.label(
            RichText::new(
                "The keyboard didn't report its layer count (VIA): set layer images with `keebscreen display layer`.",
            )
            .weak(),
        );
    }
    if choices.is_empty() {
        ui.label(RichText::new("Save an image to a slot first.").weak());
    }
}

/// First row of the layer images: the base layer image, i.e. the startup
/// choice (shown on layer 0 and every layer without an image of its own).
fn base_row(ui: &mut Ui, link: &mut DisplayLink, info: &DisplayInfo, choices: &[u8]) {
    let storage = info.has_persistent_storage();
    let busy = link.is_busy();
    let active = link.layer_map.as_ref().map(|m| m.active_layer);
    let on_base = active
        .is_some_and(|a| a == 0 || link.layer_map.as_ref().is_some_and(|m| m.slot(a).is_none()));
    // Base layer image = the startup choice.
    ui.horizontal(|ui| {
        ui.label("Base layer image (also shown at startup)")
            .on_hover_text(LAYER_RULE);
        if on_base {
            badge(ui, "showing", Tone::Good);
        }
    });
    let boot = info.boot();
    if storage {
        let mut chosen = boot;
        ui.add_enabled_ui(!busy, |ui| {
            egui::ComboBox::from_id_salt("base_image")
                .selected_text(boot_label(boot))
                .show_ui(ui, |ui| {
                    for b in [Boot::Default, Boot::Off]
                        .into_iter()
                        .chain(choices.iter().map(|&s| Boot::Slot(s)))
                    {
                        ui.selectable_value(&mut chosen, b, boot_label(b));
                    }
                });
        });
        if chosen != boot {
            link.set_boot(ui.ctx(), chosen);
        }
    } else {
        ui.label(RichText::new("what Send/Reset show (no storage)").weak());
    }
    thumbnail(
        ui,
        link,
        info,
        if let Boot::Slot(s) = boot {
            Some(s)
        } else {
            None
        },
    );
    ui.end_row();
}

/// Small thumbnail of a saved slot (blank for none).
fn thumbnail(ui: &mut Ui, link: &mut DisplayLink, info: &DisplayInfo, slot: Option<u8>) {
    let size = vec2(f32::from(info.width) * 0.5, f32::from(info.height) * 0.5);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 2.0, OLED_OFF);
    if let Some(t) = slot.and_then(|s| link.thumbnails.get_mut(&s)) {
        let tex = t
            .texture
            .get_or_insert_with(|| widgets::frame_texture(ui.ctx(), "slot_thumb", &t.frame));
        ui.painter()
            .image(tex.id(), rect, widgets::full_uv(), Color32::WHITE);
    }
}

fn header(ui: &mut Ui, name: &str, info: &DisplayInfo) {
    let (maj, min, patch) = info.module_version;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(name).strong().size(16.0));
        badge(ui, &format!("KeebScreen v{maj}.{min}.{patch}"), Tone::Good);
        badge(
            ui,
            &format!("{}×{}", info.width, info.height),
            Tone::Neutral,
        );
        if info.has_persistent_storage() {
            badge(ui, "flash storage", Tone::Neutral)
                .on_hover_text("Saved images survive power cycles");
        } else {
            badge(ui, "RAM only", Tone::Neutral)
                .on_hover_text("Frames are lost when the keyboard restarts");
        }
        let mode = match Mode::from_u8(info.mode) {
            Some(Mode::Firmware) => "showing: default image".to_owned(),
            Some(Mode::Off) => "showing: nothing".to_owned(),
            Some(Mode::Slot) => format!("showing: slot {}", info.active_slot),
            None => format!("mode 0x{:02X}", info.mode),
        };
        ui.label(RichText::new(mode).weak());
    });
}

fn preview(ui: &mut Ui, info: &DisplayInfo, image: &mut ImagePanel) {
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
                        Color32::WHITE,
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
}

fn slot_label(info: &DisplayInfo, s: u8) -> String {
    let mut label = format!("Slot {s}");
    if info.boot() == Boot::Slot(s) {
        label.push_str(" (base)");
    } else if info.is_stored(s) {
        label.push_str(" (saved)");
    }
    label
}

fn boot_label(boot: Boot) -> String {
    match boot {
        Boot::Default => "the keymap's default image".into(),
        Boot::Off => "blank".into(),
        Boot::Slot(s) => format!("slot {s}"),
    }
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use keebscreen_core::Frame;
    use keebscreen_core::display::{DisplayInfo, capability};
    use keebscreen_core::transport::HidInterfaceInfo;

    use super::*;
    use crate::display_link::{Target, Thumbnail};

    fn info(capabilities: u16) -> DisplayInfo {
        DisplayInfo {
            proto_major: 0,
            proto_minor: 3,
            width: 128,
            height: 32,
            rotation: 0,
            pixel_format: 1,
            slot_count: 8,
            slot_size: 512,
            max_chunk: 20,
            capabilities: capabilities | capability::LAYER_MAP,
            module_version: (0, 3, 0),
            mode: Mode::Slot as u8,
            active_slot: 2,
            boot_mode: Mode::Slot as u8,
            boot_slot: 2,
            stored_slots: 0b101,
            last_write_ms: 48,
        }
    }

    fn target(info: DisplayInfo) -> Target {
        Target {
            name: "Test pad".into(),
            handle: HidInterfaceInfo {
                path: "test".into(),
                vendor_id: 0xFEED,
                product_id: 1,
                usage_page: 0xFF60,
                usage: 0x61,
                manufacturer: None,
                product: None,
                serial_number: None,
            },
            info,
            layer_count: Some(4),
        }
    }

    #[test]
    fn renders_with_and_without_storage() {
        let ctx = egui::Context::default();
        for caps in [capability::PERSISTENT_STORAGE, 0] {
            let mut link = DisplayLink::default();
            link.set_target(Some(target(info(caps))));
            let mut slots = vec![None; 16];
            slots[1] = Some(2);
            link.layer_map = Some(keebscreen_core::display::LayerMap {
                active_layer: 1,
                layer_slot: Some(2),
                slots,
            });
            link.thumbnails.insert(
                2,
                Thumbnail {
                    frame: Frame::new(128, 32).unwrap(),
                    texture: None,
                },
            );
            let mut panel = DisplayPanel {
                slot: 9, // out of range: reset to 0
                confirm: Some(Confirm::Erase),
            };
            let mut image = ImagePanel::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                panel.ui(ui, &mut link, &mut image);
            });
            out.textures_delta.clear();
            assert_eq!(panel.slot, 0);
            // Slots 0 and 2 are stored: both queued or read for thumbnails.
            if caps != 0 {
                assert!(link.thumbnails.contains_key(&2));
                assert!(link.thumbnails[&2].texture.is_some());
                assert!(link.reading_thumbnails());
            }
        }
    }
}
