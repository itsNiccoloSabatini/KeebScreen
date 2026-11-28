// SPDX-License-Identifier: GPL-2.0-or-later

//! Small shared UI pieces: OLED-style frame rendering, pixel grid, badges.

use egui::{Color32, ColorImage, Painter, Rect, Stroke, TextureHandle, TextureOptions, Ui};
use keebscreen_core::Frame;

/// Unlit OLED pixel.
pub const OLED_OFF: Color32 = Color32::from_rgb(6, 8, 12);
/// Lit OLED pixel (the blue-white of a typical SSD1306).
pub const OLED_ON: Color32 = Color32::from_rgb(178, 224, 255);

/// A frame as an image with OLED colours.
pub fn frame_image(frame: &Frame) -> ColorImage {
    let pixels = frame
        .pixels()
        .iter()
        .map(|&on| if on { OLED_ON } else { OLED_OFF })
        .collect();
    ColorImage::new([frame.width() as usize, frame.height() as usize], pixels)
}

/// Uploads a frame as a pixel-exact (nearest-neighbour) texture.
pub fn frame_texture(ctx: &egui::Context, name: &str, frame: &Frame) -> TextureHandle {
    ctx.load_texture(name, frame_image(frame), TextureOptions::NEAREST)
}

/// Full-texture UV rect.
pub fn full_uv() -> Rect {
    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
}

/// Draws a pixel grid over `rect`, one cell per `zoom` points.
pub fn pixel_grid(painter: &Painter, rect: Rect, cols: u32, rows: u32, zoom: f32) {
    let stroke = Stroke::new(1.0, Color32::from_white_alpha(24));
    for c in 1..cols {
        let x = rect.min.x + c as f32 * zoom;
        painter.vline(x, rect.y_range(), stroke);
    }
    for r in 1..rows {
        let y = rect.min.y + r as f32 * zoom;
        painter.hline(rect.x_range(), y, stroke);
    }
}

/// Colour of a capability badge.
#[derive(Clone, Copy)]
pub enum Tone {
    Good,
    Neutral,
    Warn,
}

/// A small rounded label, e.g. `VIA v9`.
pub fn badge(ui: &mut Ui, text: &str, tone: Tone) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let (fill, fg) = match (tone, dark) {
        (Tone::Good, true) => (
            Color32::from_rgb(28, 74, 46),
            Color32::from_rgb(150, 230, 170),
        ),
        (Tone::Good, false) => (
            Color32::from_rgb(208, 240, 216),
            Color32::from_rgb(20, 90, 40),
        ),
        (Tone::Warn, true) => (
            Color32::from_rgb(84, 62, 20),
            Color32::from_rgb(250, 210, 130),
        ),
        (Tone::Warn, false) => (
            Color32::from_rgb(252, 236, 200),
            Color32::from_rgb(120, 80, 0),
        ),
        (Tone::Neutral, true) => (Color32::from_gray(52), Color32::from_gray(200)),
        (Tone::Neutral, false) => (Color32::from_gray(228), Color32::from_gray(70)),
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).color(fg).small().strong())
        })
        .response
}

/// A highlighted notice box.
pub fn notice(ui: &mut Ui, text: &str) {
    let dark = ui.visuals().dark_mode;
    let (fill, fg) = if dark {
        (
            Color32::from_rgb(70, 52, 18),
            Color32::from_rgb(250, 214, 140),
        )
    } else {
        (
            Color32::from_rgb(255, 243, 214),
            Color32::from_rgb(110, 70, 0),
        )
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(text).color(fg));
        });
}
