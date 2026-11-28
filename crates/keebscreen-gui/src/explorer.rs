// SPDX-License-Identifier: GPL-2.0-or-later

//! Firmware explorer: browse a flash dump as SSD1306 pages, find bitmaps,
//! select a region and extract it.
//!
//! The dump is drawn in blocks of [`BLOCK_ROWS`] page rows; only blocks near
//! the visible area have a texture, so a 2 MB dump scrolls smoothly.
//! Decoding is `keebscreen_core::dump::region_frame`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use egui::{Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Ui, pos2, vec2};
use keebscreen_core::dump::region_frame;
use keebscreen_core::export::png_bytes;

use crate::image_panel::status_line;
use crate::platform::{self, FileInbox, LoadedFile};
use crate::widgets;

/// Page rows (8 pixel rows each) per cached texture.
const BLOCK_ROWS: usize = 64;
/// Width of the offset ruler, in points.
const RULER_W: f32 = 78.0;
/// Bytes shown in the selection hexdump.
const HEXDUMP_MAX: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum WidthChoice {
    Preset(u32),
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Selection {
    start: usize,
    len: usize,
}

impl Selection {
    fn end(self) -> usize {
        self.start + self.len
    }
}

pub struct ExplorerPanel {
    file: Option<LoadedFile>,
    width_choice: WidthChoice,
    custom_width: u32,
    zoom: u32,
    blocks: HashMap<usize, TextureHandle>,
    blocks_width: u32,
    selection: Option<Selection>,
    drag_anchor: Option<usize>,
    hover: Option<usize>,
    preview: Option<(Selection, u32, TextureHandle, bool)>,
    status: Option<Result<String, String>>,
    pub inbox: FileInbox,
}

impl Default for ExplorerPanel {
    fn default() -> Self {
        Self {
            file: None,
            width_choice: WidthChoice::Preset(128),
            custom_width: 96,
            zoom: 2,
            blocks: HashMap::new(),
            blocks_width: 0,
            selection: None,
            drag_anchor: None,
            hover: None,
            preview: None,
            status: None,
            inbox: FileInbox::default(),
        }
    }
}

impl ExplorerPanel {
    pub fn load(&mut self, file: LoadedFile) {
        self.status = Some(Ok(format!(
            "Loaded {} ({} bytes)",
            file.name,
            file.bytes.len()
        )));
        self.file = Some(file);
        self.blocks.clear();
        self.selection = None;
        self.preview = None;
    }

    fn width(&self) -> u32 {
        match self.width_choice {
            WidthChoice::Preset(w) => w,
            WidthChoice::Custom => self.custom_width.clamp(1, 2048),
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        match self.inbox.take() {
            Some(Ok(file)) => self.load(file),
            Some(Err(e)) => self.status = Some(Err(e)),
            None => {}
        }

        ui.heading("Firmware explorer");
        self.toolbar(ui);
        widgets::notice(
            ui,
            "⚠ Extracted assets may be third-party trademarks — do not redistribute.",
        );
        if let Some(status) = &self.status {
            status_line(ui, status);
        }
        ui.separator();

        if self.file.is_none() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("Open or drop a flash backup (.bin) to browse it")
                        .weak()
                        .size(18.0),
                );
            });
            return;
        }
        if self.blocks_width != self.width() {
            self.blocks.clear();
            self.blocks_width = self.width();
        }

        egui::Panel::bottom("explorer_status")
            .exact_size(24.0)
            .show(ui, |ui| self.hover_line(ui));
        egui::Panel::right("explorer_selection")
            .resizable(true)
            .default_size(330.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.selection_ui(ui));
            });
        egui::CentralPanel::default_margins().show(ui, |ui| self.dump_view(ui));
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("📂 Open dump…").clicked() {
                platform::open_file(ui.ctx(), "Firmware dumps", &["bin", "img"], &self.inbox);
            }
            if let Some(f) = &self.file {
                ui.label(format!("{} — {} bytes", f.name, f.bytes.len()));
            }
            ui.separator();
            ui.label("Width");
            egui::ComboBox::from_id_salt("explorer_width")
                .selected_text(match self.width_choice {
                    WidthChoice::Preset(w) => format!("{w}"),
                    WidthChoice::Custom => "custom".into(),
                })
                .show_ui(ui, |ui| {
                    for w in [128, 64, 72, 32] {
                        ui.selectable_value(
                            &mut self.width_choice,
                            WidthChoice::Preset(w),
                            format!("{w}"),
                        );
                    }
                    ui.selectable_value(&mut self.width_choice, WidthChoice::Custom, "custom");
                });
            if self.width_choice == WidthChoice::Custom {
                ui.add(
                    egui::DragValue::new(&mut self.custom_width)
                        .range(1..=2048)
                        .suffix(" px"),
                );
            }
            ui.separator();
            ui.add(egui::Slider::new(&mut self.zoom, 1..=8).text("zoom"));
        });
    }

    fn data(&self) -> &[u8] {
        self.file.as_ref().map_or(&[], |f| f.bytes.as_slice())
    }

    fn dump_view(&mut self, ui: &mut Ui) {
        let width = self.width();
        let w = width as usize;
        let len = self.data().len();
        let rows = len.div_ceil(w);
        let zoom = self.zoom as f32;
        let row_h = 8.0 * zoom;
        let image_w = w as f32 * zoom;

        egui::ScrollArea::both()
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                let total = vec2(RULER_W + image_w, rows as f32 * row_h);
                let (rect, response) = ui.allocate_exact_size(total, Sense::click_and_drag());
                let image_origin = rect.min + vec2(RULER_W, 0.0);

                let first_row = ((viewport.min.y / row_h).floor().max(0.0) as usize).min(rows);
                let last_row = ((viewport.max.y / row_h).ceil().max(0.0) as usize).min(rows);
                let visible_blocks = (first_row / BLOCK_ROWS)..last_row.div_ceil(BLOCK_ROWS);

                self.paint_blocks(ui, visible_blocks.clone(), image_origin, rows);
                self.evict_blocks(&visible_blocks);
                paint_ruler(ui, rect, first_row..last_row, row_h, w);
                if let Some(sel) = self.selection {
                    paint_selection(ui, image_origin, sel, w, zoom, first_row..last_row);
                }

                let offset_at = |pos: Pos2, clamp: bool| -> Option<usize> {
                    let local = pos - image_origin;
                    let (mut x, mut y) = (local.x / zoom, local.y / row_h);
                    if clamp {
                        x = x.clamp(0.0, (w - 1) as f32);
                        y = y.clamp(0.0, rows.saturating_sub(1) as f32);
                    } else if x < 0.0 || y < 0.0 || x >= w as f32 {
                        return None;
                    }
                    let off = y as usize * w + x as usize;
                    (off < len)
                        .then_some(off)
                        .or(clamp.then(|| len.saturating_sub(1)))
                };

                self.hover = response.hover_pos().and_then(|p| offset_at(p, false));
                if response.drag_started() {
                    self.drag_anchor = response
                        .interact_pointer_pos()
                        .and_then(|p| offset_at(p, false));
                }
                if response.dragged()
                    && let (Some(anchor), Some(pos)) =
                        (self.drag_anchor, response.interact_pointer_pos())
                    && let Some(cur) = offset_at(pos, true)
                {
                    self.selection = Some(page_snapped(anchor, cur, w, len));
                }
                if response.drag_stopped() {
                    self.drag_anchor = None;
                }
                if response.clicked()
                    && let Some(off) = response
                        .interact_pointer_pos()
                        .and_then(|p| offset_at(p, false))
                {
                    self.selection = Some(page_snapped(off, off, w, len));
                }
            });
    }

    fn paint_blocks(&mut self, ui: &Ui, blocks: Range<usize>, origin: Pos2, rows: usize) {
        let width = self.width();
        let w = width as usize;
        let zoom = self.zoom as f32;
        let painter = ui.painter();
        for b in blocks {
            let first = b * BLOCK_ROWS;
            let n_rows = BLOCK_ROWS.min(rows - first);
            if !self.blocks.contains_key(&b) {
                let data = self.data();
                let start = first * w;
                let end = (start + n_rows * w).min(data.len());
                if let Ok(frame) = region_frame(&data[start..end], width) {
                    let tex = widgets::frame_texture(ui.ctx(), &format!("dump_block_{b}"), &frame);
                    self.blocks.insert(b, tex);
                }
            }
            if let Some(tex) = self.blocks.get(&b) {
                let rect = Rect::from_min_size(
                    origin + vec2(0.0, first as f32 * 8.0 * zoom),
                    vec2(w as f32 * zoom, n_rows as f32 * 8.0 * zoom),
                );
                painter.image(tex.id(), rect, widgets::full_uv(), Color32::WHITE);
            }
        }
    }

    /// Drops textures more than two blocks away from the visible ones.
    fn evict_blocks(&mut self, visible: &Range<usize>) {
        let keep = visible.start.saturating_sub(2)..visible.end + 2;
        self.blocks.retain(|b, _| keep.contains(b));
    }

    fn hover_line(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let w = self.width() as usize;
            match self.hover {
                Some(off) => {
                    let byte = self.data().get(off).copied().unwrap_or(0);
                    ui.monospace(format!(
                        "offset 0x{off:06X} ({off})   page row {}   column {}   byte 0x{byte:02X} {byte:08b}",
                        off / w,
                        off % w
                    ));
                }
                None => {
                    ui.label(RichText::new("Hover the dump to see offsets; drag to select pages").weak());
                }
            }
        });
    }

    fn selection_ui(&mut self, ui: &mut Ui) {
        ui.strong("Selection");
        let len = self.data().len();
        let w = self.width() as usize;
        let Some(mut sel) = self.selection else {
            ui.label(RichText::new("Drag over the dump to select whole pages.").weak());
            return;
        };
        egui::Grid::new("sel_grid").num_columns(2).show(ui, |ui| {
            ui.label("Start");
            ui.add(
                egui::DragValue::new(&mut sel.start)
                    .range(0..=len.saturating_sub(1))
                    .hexadecimal(6, false, true)
                    .prefix("0x"),
            );
            ui.end_row();
            ui.label("Length");
            ui.add(
                egui::DragValue::new(&mut sel.len)
                    .range(1..=len)
                    .suffix(" B"),
            );
            ui.end_row();
        });
        sel.len = sel.len.min(len - sel.start).max(1);
        ui.horizontal(|ui| {
            if ui.small_button("Snap to pages").clicked() {
                sel = page_snapped(sel.start, sel.end() - 1, w, len);
            }
            if ui.small_button("Clear").clicked() {
                self.selection = None;
            }
        });
        if self.selection.is_none() {
            return;
        }
        self.selection = Some(sel);

        let pages = sel.len.div_ceil(w);
        ui.label(format!(
            "0x{:06X}–0x{:06X} · {} bytes · {}×{} px",
            sel.start,
            sel.end() - 1,
            sel.len,
            w,
            pages * 8
        ));
        if sel.len % w != 0 {
            ui.label(
                RichText::new("Not a whole number of pages: the last one is zero-padded.")
                    .weak()
                    .small(),
            );
        }

        ui.add_space(6.0);
        self.selection_preview(ui, sel);

        ui.add_space(6.0);
        if ui.button("💾 Extract (.bin + .png)").clicked() {
            self.extract(sel);
        }

        ui.add_space(6.0);
        ui.strong("Hexdump");
        let data = &self.data()[sel.start..sel.end()];
        let shown = &data[..data.len().min(HEXDUMP_MAX)];
        ui.label(
            RichText::new(hexdump(sel.start, shown))
                .monospace()
                .size(11.0),
        );
        if data.len() > HEXDUMP_MAX {
            ui.label(
                RichText::new(format!("… first {HEXDUMP_MAX} of {} bytes", data.len())).weak(),
            );
        }
    }

    fn selection_preview(&mut self, ui: &mut Ui, sel: Selection) {
        let width = self.width();
        let w = width as usize;
        let up_to_date = matches!(&self.preview, Some((s, pw, _, _)) if *s == sel && *pw == width);
        if !up_to_date {
            // Keep the texture within what every backend supports.
            let max_rows = (ui.ctx().input(|i| i.max_texture_side).min(4096) / 8).max(1);
            let len = sel.len.min(max_rows * w);
            let truncated = len < sel.len;
            let region = &self.data()[sel.start..sel.start + len];
            self.preview = region_frame(region, width).ok().map(|frame| {
                (
                    sel,
                    width,
                    widgets::frame_texture(ui.ctx(), "selection_preview", &frame),
                    truncated,
                )
            });
        }
        if let Some((_, _, tex, truncated)) = &self.preview {
            let [tw, th] = tex.size();
            let avail = ui.available_width().max(32.0);
            let scale = (avail / tw as f32).clamp(1.0, 4.0).floor();
            let size = vec2(tw as f32 * scale, th as f32 * scale);
            egui::ScrollArea::vertical()
                .id_salt("sel_preview")
                .max_height(260.0)
                .show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter()
                        .image(tex.id(), rect, widgets::full_uv(), Color32::WHITE);
                });
            if *truncated {
                ui.label(
                    RichText::new("Preview truncated (selection too tall).")
                        .weak()
                        .small(),
                );
            }
        }
    }

    fn extract(&mut self, sel: Selection) {
        let width = self.width();
        let Some(file) = &self.file else { return };
        let region = &file.bytes[sel.start..sel.end()];
        let stem = format!("{}_{:#x}_w{width}", platform::stem(&file.name), sel.start);
        let result = region_frame(region, width)
            .and_then(|frame| png_bytes(&frame, 4))
            .map_err(|e| e.to_string())
            .and_then(|png| {
                platform::save_files(&[
                    (format!("{stem}.bin"), region.to_vec()),
                    (format!("{stem}.png"), png),
                ])
            });
        self.status = Some(result.map(|r| r.unwrap_or_else(|| "Extract cancelled".into())));
    }
}

/// Selection covering whole page rows from `a` to `b` (either order).
fn page_snapped(a: usize, b: usize, w: usize, len: usize) -> Selection {
    let (lo, hi) = (a.min(b) / w, a.max(b) / w);
    let start = lo * w;
    let end = ((hi + 1) * w).min(len);
    Selection {
        start,
        len: end - start,
    }
}

fn paint_ruler(ui: &Ui, rect: Rect, rows: Range<usize>, row_h: f32, w: usize) {
    let painter = ui.painter();
    let text_color = ui.visuals().weak_text_color();
    let font = FontId::monospace(10.0);
    // Label every `step` rows, with `step` a power of two at least 14 points apart.
    let step = ((14.0 / row_h).ceil() as usize).max(1).next_power_of_two();
    let first = rows.start - rows.start % step;
    for row in (first..rows.end).step_by(step) {
        let y = rect.min.y + row as f32 * row_h;
        painter.text(
            pos2(rect.min.x + RULER_W - 8.0, y),
            egui::Align2::RIGHT_TOP,
            format!("0x{:06X}", row * w),
            font.clone(),
            text_color,
        );
        painter.hline(
            (rect.min.x + RULER_W - 5.0)..=(rect.min.x + RULER_W - 1.0),
            y,
            Stroke::new(1.0, text_color),
        );
    }
}

fn paint_selection(
    ui: &Ui,
    origin: Pos2,
    sel: Selection,
    w: usize,
    zoom: f32,
    visible: Range<usize>,
) {
    let painter = ui.painter();
    let fill = Color32::from_rgba_unmultiplied(255, 170, 40, 60);
    let stroke = Stroke::new(1.0, Color32::from_rgb(255, 170, 40));
    let row_h = 8.0 * zoom;
    let (first, last) = (sel.start / w, (sel.end() - 1) / w);
    for row in first.max(visible.start)..=last.min(visible.end.saturating_sub(1)) {
        let c0 = if row == first { sel.start % w } else { 0 };
        let c1 = if row == last {
            (sel.end() - 1) % w + 1
        } else {
            w
        };
        let r = Rect::from_min_max(
            origin + vec2(c0 as f32 * zoom, row as f32 * row_h),
            origin + vec2(c1 as f32 * zoom, (row + 1) as f32 * row_h),
        );
        painter.rect_filled(r, 0.0, fill);
    }
    let outline = Rect::from_min_max(
        origin + vec2(0.0, first as f32 * row_h),
        origin + vec2(w as f32 * zoom, (last + 1) as f32 * row_h),
    );
    painter.rect_stroke(outline, 0.0, stroke, egui::StrokeKind::Inside);
}

/// Classic 16-bytes-per-line hexdump with absolute offsets.
fn hexdump(base: usize, data: &[u8]) -> String {
    let mut out = String::new();
    for (i, chunk) in data.chunks(16).enumerate() {
        let _ = write!(out, "{:06X}  ", base + i * 16);
        for b in chunk {
            let _ = write!(out, "{b:02X} ");
        }
        for _ in chunk.len()..16 {
            out.push_str("   ");
        }
        out.push(' ');
        out.extend(
            chunk
                .iter()
                .map(|&b| if b.is_ascii_graphic() { b as char } else { '.' }),
        );
        out.push('\n');
    }
    out.pop();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapping_covers_whole_rows() {
        assert_eq!(
            page_snapped(130, 5, 128, 1000),
            Selection { start: 0, len: 256 }
        );
        assert_eq!(
            page_snapped(900, 990, 128, 1000),
            Selection {
                start: 896,
                len: 104
            }
        );
    }

    /// Headless frames over a 2 MB dump: only blocks near the viewport get
    /// a texture, and scrolling to the end doesn't keep the start alive.
    #[test]
    fn large_dump_is_virtualized() {
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
            ..Default::default()
        };
        let mut panel = ExplorerPanel::default();
        panel.load(LoadedFile {
            name: "dump.bin".into(),
            bytes: (0..2 * 1024 * 1024).map(|i| (i % 251) as u8).collect(),
        });
        for _ in 0..2 {
            let mut out = ctx.run_ui(input(), |ui| panel.ui(ui));
            out.textures_delta.clear();
        }
        let rows = 2 * 1024 * 1024 / 128;
        assert!(!panel.blocks.is_empty());
        assert!(
            panel.blocks.len() <= 6,
            "{} blocks cached",
            panel.blocks.len()
        );
        assert!(panel.blocks.keys().all(|&b| b < 6));
        assert!(rows / BLOCK_ROWS > 100);
    }

    #[test]
    fn hexdump_format() {
        let dump = hexdump(0x10, b"AB\x00");
        assert_eq!(dump, format!("000010  41 42 00 {} AB.", "   ".repeat(13)));
    }
}
