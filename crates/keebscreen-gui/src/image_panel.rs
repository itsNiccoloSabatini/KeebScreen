// SPDX-License-Identifier: GPL-2.0-or-later

//! Image section: convert a picture into a 1-bit frame with a live,
//! pixel-perfect preview, then export it. All conversion is
//! `keebscreen_core::convert_image`.

use egui::{RichText, Sense, TextureHandle, Ui, vec2};
use image::DynamicImage;
use keebscreen_core::export::{c_header, c_identifier, png_bytes};
use keebscreen_core::{
    ConvertOptions, Dither, Frame, Resize, Rotation, convert_image, encode_ssd1306_pages,
};

use crate::display_link::DisplayLink;
use crate::platform::{self, FileInbox, LoadedFile};
use crate::widgets::{self, OLED_OFF};

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp"];

pub struct ImagePanel {
    source: Option<(String, DynamicImage)>,
    opts: ConvertOptions,
    rotation: Rotation,
    frame: Option<Frame>,
    texture: Option<TextureHandle>,
    dirty: bool,
    zoom: u32,
    grid: bool,
    name: String,
    status: Option<Result<String, String>>,
    pub inbox: FileInbox,
}

impl Default for ImagePanel {
    fn default() -> Self {
        Self {
            source: None,
            opts: ConvertOptions::new(128, 32),
            rotation: Rotation::R0,
            frame: None,
            texture: None,
            dirty: false,
            zoom: 6,
            grid: true,
            name: "image".into(),
            status: None,
            inbox: FileInbox::default(),
        }
    }
}

impl ImagePanel {
    /// Loads an image file (first frame of a GIF).
    pub fn load(&mut self, file: LoadedFile) {
        match image::load_from_memory(&file.bytes) {
            Ok(img) => {
                self.name = c_identifier(platform::stem(&file.name));
                self.status = Some(Ok(format!(
                    "Loaded {} ({}×{})",
                    file.name,
                    img.width(),
                    img.height()
                )));
                self.source = Some((file.name, img));
                self.dirty = true;
            }
            Err(e) => self.status = Some(Err(format!("{}: {e}", file.name))),
        }
    }

    /// The converted frame, if an image is loaded.
    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// Texture of [`ImagePanel::frame`].
    pub fn texture(&self) -> Option<&TextureHandle> {
        self.texture.as_ref()
    }

    /// Changes the conversion target, e.g. to the connected display's size.
    pub fn set_target_size(&mut self, width: u32, height: u32) {
        self.opts.width = width;
        self.opts.height = height;
        self.rotation = Rotation::R0;
        self.dirty = true;
    }

    pub fn ui(&mut self, ui: &mut Ui, link: &mut DisplayLink) {
        match self.inbox.take() {
            Some(Ok(file)) => self.load(file),
            Some(Err(e)) => self.status = Some(Err(e)),
            None => {}
        }
        if self.dirty {
            self.reconvert(ui.ctx());
        }

        ui.heading("Image");
        ui.horizontal(|ui| {
            if ui.button("📂 Open image…").clicked() {
                platform::open_file(ui.ctx(), "Images", IMAGE_EXTENSIONS, &self.inbox);
            }
            match &self.source {
                Some((name, img)) => {
                    ui.label(format!("{name} — {}×{}", img.width(), img.height()));
                }
                None => {
                    ui.label(
                        RichText::new("…or drop a PNG, JPG or GIF anywhere in the window").weak(),
                    );
                }
            }
        });
        if let Some(status) = &self.status {
            status_line(ui, status);
        }
        ui.separator();

        egui::Panel::left("image_options")
            .resizable(false)
            .exact_size(260.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.options_ui(ui, link));
            });
        egui::CentralPanel::default_margins().show(ui, |ui| self.preview_ui(ui));
    }

    fn options_ui(&mut self, ui: &mut Ui, link: &mut DisplayLink) {
        let mut changed = false;
        ui.strong("Target");
        ui.horizontal(|ui| {
            changed |= ui
                .add(
                    egui::DragValue::new(&mut self.opts.width)
                        .range(1..=1024)
                        .suffix(" px"),
                )
                .changed();
            ui.label("×");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut self.opts.height)
                        .range(1..=1024)
                        .suffix(" px"),
                )
                .changed();
        });
        ui.horizontal_wrapped(|ui| {
            for (w, h) in [(128, 32), (128, 64), (64, 48), (72, 40)] {
                if ui.small_button(format!("{w}×{h}")).clicked() {
                    self.opts.width = w;
                    self.opts.height = h;
                    changed = true;
                }
            }
        });

        ui.add_space(6.0);
        ui.strong("Resize");
        ui.horizontal(|ui| {
            for (mode, label) in [
                (Resize::Fit, "Fit"),
                (Resize::Fill, "Fill"),
                (Resize::Stretch, "Stretch"),
            ] {
                changed |= ui
                    .selectable_value(&mut self.opts.resize, mode, label)
                    .changed();
            }
        });

        ui.add_space(6.0);
        ui.strong("Dithering");
        for (mode, label) in [
            (Dither::FloydSteinberg, "Floyd–Steinberg"),
            (Dither::Atkinson, "Atkinson"),
            (Dither::Threshold, "Threshold"),
        ] {
            changed |= ui.radio_value(&mut self.opts.dither, mode, label).changed();
        }
        changed |= ui
            .add(egui::Slider::new(&mut self.opts.threshold, 0..=255).text("threshold"))
            .changed();
        changed |= ui.checkbox(&mut self.opts.invert, "Invert").changed();

        ui.add_space(6.0);
        ui.strong("Rotation");
        ui.horizontal(|ui| {
            for rot in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
                changed |= ui
                    .selectable_value(&mut self.rotation, rot, format!("{}°", rot.degrees()))
                    .changed();
            }
        });

        ui.add_space(6.0);
        ui.strong("Preview");
        ui.add(egui::Slider::new(&mut self.zoom, 1..=16).text("zoom"));
        ui.checkbox(&mut self.grid, "Pixel grid");

        if changed {
            self.dirty = true;
        }
        ui.add_space(6.0);
        ui.separator();
        self.export_ui(ui);
        if link.target().is_some() {
            ui.add_space(6.0);
            ui.separator();
            self.display_ui(ui, link);
        }
    }

    /// Live preview on the connected keyboard (RAM only; saving is in the
    /// Display section).
    fn display_ui(&mut self, ui: &mut Ui, link: &mut DisplayLink) {
        let Some(target) = link.target() else { return };
        let (w, h) = (u32::from(target.info.width), u32::from(target.info.height));
        ui.strong("Keyboard display");
        ui.label(RichText::new(format!("{} · {w}×{h}", target.name)).weak());
        let wrong_size = self
            .frame
            .as_ref()
            .is_some_and(|f| (f.width(), f.height()) != (w, h));
        if wrong_size && ui.small_button(format!("Use {w}×{h}")).clicked() {
            self.set_target_size(w, h);
        }
        let blocker = link.send_blocker(self.frame.as_ref());
        let send = ui.add_enabled(blocker.is_none(), egui::Button::new("📤 Send to display"));
        let send = match &blocker {
            Some(why) => send.on_disabled_hover_text(why),
            None => send.on_hover_text(concat!(
                "Preview: upload to the keyboard's RAM and show it. ",
                "To keep it across power cycles, use Save in the Display section.",
            )),
        };
        if send.clicked()
            && let Some(frame) = &self.frame
        {
            link.send(ui.ctx(), frame, 0);
        }
        crate::display_panel::link_status(ui, link);
    }

    fn export_ui(&mut self, ui: &mut Ui) {
        ui.strong("Export");
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut self.name);
        });
        ui.add_enabled_ui(self.frame.is_some(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(".bin")
                    .on_hover_text("Raw SSD1306 page data")
                    .clicked()
                {
                    self.export(Export::Bin);
                }
                if ui
                    .button(".png")
                    .on_hover_text("Preview at the current zoom")
                    .clicked()
                {
                    self.export(Export::Png);
                }
                if ui
                    .button("C header")
                    .on_hover_text("PROGMEM array for QMK")
                    .clicked()
                {
                    self.export(Export::Header);
                }
            });
        });
    }

    fn preview_ui(&mut self, ui: &mut Ui) {
        let (Some(frame), Some(texture)) = (&self.frame, &self.texture) else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("Open or drop an image to start")
                        .weak()
                        .size(18.0),
                );
            });
            return;
        };
        ui.label(format!(
            "{}×{} · {} of {} pixels lit · {} bytes",
            frame.width(),
            frame.height(),
            frame.lit_count(),
            frame.pixels().len(),
            keebscreen_core::ssd1306::encoded_len(frame.width(), frame.height())
        ));
        let zoom = self.zoom as f32;
        let size = vec2(frame.width() as f32 * zoom, frame.height() as f32 * zoom);
        egui::ScrollArea::both().show(ui, |ui| {
            // Bezel around the panel, like a real OLED module.
            egui::Frame::new()
                .fill(OLED_OFF)
                .inner_margin(12.0)
                .corner_radius(6.0)
                .show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    let painter = ui.painter_at(rect);
                    painter.image(texture.id(), rect, widgets::full_uv(), egui::Color32::WHITE);
                    if self.grid && self.zoom >= 4 {
                        widgets::pixel_grid(&painter, rect, frame.width(), frame.height(), zoom);
                    }
                });
        });
    }

    fn reconvert(&mut self, ctx: &egui::Context) {
        self.dirty = false;
        let Some((_, img)) = &self.source else { return };
        match convert_image(img, &self.opts) {
            Ok(frame) => {
                let frame = frame.rotated(self.rotation);
                self.texture = Some(widgets::frame_texture(ctx, "image_preview", &frame));
                self.frame = Some(frame);
            }
            Err(e) => {
                self.frame = None;
                self.texture = None;
                self.status = Some(Err(e.to_string()));
            }
        }
    }

    fn export(&mut self, what: Export) {
        let Some(frame) = &self.frame else { return };
        let id = c_identifier(&self.name);
        let file = match what {
            Export::Bin => Ok((format!("{id}.bin"), encode_ssd1306_pages(frame))),
            Export::Png => png_bytes(frame, self.zoom).map(|b| (format!("{id}.png"), b)),
            Export::Header => Ok((
                format!("{id}.h"),
                c_header(&id, &encode_ssd1306_pages(frame)).into_bytes(),
            )),
        };
        self.status = Some(
            file.map_err(|e| e.to_string())
                .and_then(|f| platform::save_files(&[f]))
                .map(|done| done.unwrap_or_else(|| "Export cancelled".into())),
        );
    }
}

#[derive(Clone, Copy)]
enum Export {
    Bin,
    Png,
    Header,
}

pub fn status_line(ui: &mut Ui, status: &Result<String, String>) {
    match status {
        Ok(msg) => ui.label(RichText::new(msg).weak()),
        Err(e) => ui.colored_label(ui.visuals().error_fg_color, e),
    };
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn loads_and_converts_a_png() {
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::from_fn(64, 32, |x, _| image::Rgb([(x * 4) as u8; 3]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut panel = ImagePanel::default();
        panel.load(LoadedFile {
            name: "my logo.png".into(),
            bytes: png.into_inner(),
        });
        assert_eq!(panel.name, "my_logo");

        let ctx = egui::Context::default();
        let mut link = DisplayLink::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| panel.ui(ui, &mut link));
        out.textures_delta.clear();
        let frame = panel.frame.as_ref().unwrap();
        assert_eq!((frame.width(), frame.height()), (128, 32));
        assert!(panel.texture.is_some());

        panel.rotation = Rotation::R90;
        panel.dirty = true;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| panel.ui(ui, &mut link));
        out.textures_delta.clear();
        let frame = panel.frame.as_ref().unwrap();
        assert_eq!((frame.width(), frame.height()), (32, 128));
    }
}
