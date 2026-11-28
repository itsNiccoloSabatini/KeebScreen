// SPDX-License-Identifier: GPL-2.0-or-later

//! Firmware dump analysis: interpret arbitrary bytes as SSD1306 page data so
//! bitmaps stored in a firmware image (logos, fonts, animations) become
//! visible, and cut out the region that contains one.

use image::{Rgb, RgbImage};

use crate::font::{self, GLYPH_HEIGHT};
use crate::ssd1306::{self, decode_ssd1306_pages};
use crate::{Error, Frame, Result, Rotation};

const COLOR_LIT: Rgb<u8> = Rgb([255, 255, 255]);
const COLOR_OFF: Rgb<u8> = Rgb([0, 0, 0]);
/// Pixels past the end of the input (last page padding).
const COLOR_PAD: Rgb<u8> = Rgb([60, 0, 0]);
const COLOR_MARGIN: Rgb<u8> = Rgb([28, 28, 40]);
const COLOR_MINOR_TICK: Rgb<u8> = Rgb([90, 90, 120]);
const COLOR_LABEL: Rgb<u8> = Rgb([255, 200, 0]);

const PAD: u32 = 2;
const MINOR_TICK_LEN: u32 = 3;

/// Options for [`render_dump`].
#[derive(Debug, Clone)]
pub struct RenderOptions {
    /// Display width in pixels, i.e. bytes per page.
    pub width: u32,
    /// Integer upscaling factor.
    pub scale: u32,
    pub rotation: Rotation,
    /// Put an offset label every this many pages.
    pub label_every: u32,
    /// Maximum size in output pixels along the page axis before the output
    /// is split into another image.
    pub max_extent: u32,
    /// Offset of `bytes[0]` in the original file, used for labels.
    pub base_offset: usize,
}

impl RenderOptions {
    #[must_use]
    pub fn new(width: u32) -> Self {
        Self {
            width,
            scale: 1,
            rotation: Rotation::R0,
            label_every: 8,
            max_extent: 4096,
            base_offset: 0,
        }
    }

    fn validate(&self) -> Result<()> {
        if self.width == 0 {
            return Err(Error::InvalidOption("width must be at least 1"));
        }
        if !(1..=64).contains(&self.scale) {
            return Err(Error::InvalidOption("scale must be between 1 and 64"));
        }
        if self.label_every == 0 {
            return Err(Error::InvalidOption(
                "label interval must be at least 1 page",
            ));
        }
        Ok(())
    }

    /// Pages that go into one output image.
    fn pages_per_part(&self) -> u32 {
        let per_page = 8 * self.scale;
        let pages = (self.max_extent / per_page).max(1);
        if pages >= self.label_every {
            pages - pages % self.label_every
        } else {
            pages
        }
    }
}

/// One output image covering `start..end` of the original file.
#[derive(Debug)]
pub struct RenderedPart {
    pub image: RgbImage,
    /// Absolute file offset of the first byte shown.
    pub start: usize,
    /// Absolute file offset one past the last byte shown.
    pub end: usize,
}

/// Renders `bytes` as consecutive SSD1306 pages of `opts.width` columns,
/// with an offset ruler, split into images no taller (along the page axis)
/// than `opts.max_extent` pixels.
///
/// Lit pixels are white, unlit black; padding after the end of the input is
/// dark red. With 0°/180° rotation the ruler is on the left, with 90°/270°
/// on top.
pub fn render_dump(bytes: &[u8], opts: &RenderOptions) -> Result<Vec<RenderedPart>> {
    opts.validate()?;
    let width = opts.width as usize;
    let total_pages = bytes.len().div_ceil(width);
    let pages_per_part = opts.pages_per_part();
    let digits = label_digits(opts.base_offset + bytes.len());

    let parts = (0..total_pages)
        .step_by(pages_per_part as usize)
        .map(|first| {
            let n = u32::try_from(total_pages - first)
                .map_or(pages_per_part, |rest| rest.min(pages_per_part));
            render_part(bytes, opts, first, n, digits)
        })
        .collect();
    Ok(parts)
}

/// Hex digits needed to print every offset up to `max` (at least 6).
fn label_digits(max: usize) -> usize {
    let bits = max.bit_width();
    (bits.div_ceil(4) as usize).max(6)
}

fn render_part(
    bytes: &[u8],
    opts: &RenderOptions,
    first_page: usize,
    n_pages: u32,
    digits: usize,
) -> RenderedPart {
    let width = opts.width as usize;
    let scale = opts.scale;
    let rot = opts.rotation;
    let horizontal_ruler = rot.is_transposed();
    // Rotated page order runs right-to-left (90°) or bottom-to-top (180°).
    let reversed = matches!(rot, Rotation::R90 | Rotation::R180);

    let src_w = opts.width;
    let src_h = n_pages * 8;
    let (cw, ch) = rot.rotated_dims(src_w, src_h);

    let label_w = font::text_width(&format!("0x{:0digits$X}", 0));
    let (margin_left, margin_top) = if horizontal_ruler {
        (0, GLYPH_HEIGHT + 2 * PAD + MINOR_TICK_LEN)
    } else {
        (label_w + 2 * PAD + MINOR_TICK_LEN, 0)
    };
    let img_w = margin_left + cw * scale;
    let img_h = margin_top + ch * scale;
    let mut img = RgbImage::from_pixel(img_w, img_h, COLOR_MARGIN);

    // Content.
    let base = first_page * width;
    for oy in 0..ch {
        for ox in 0..cw {
            let (x, y) = rot.source_coords(ox, oy, src_w, src_h);
            let idx = base + (y as usize / 8) * width + x as usize;
            let color = match bytes.get(idx) {
                None => COLOR_PAD,
                Some(b) if b & (1 << (y % 8)) != 0 => COLOR_LIT,
                Some(_) => COLOR_OFF,
            };
            for dy in 0..scale {
                for dx in 0..scale {
                    img.put_pixel(
                        margin_left + ox * scale + dx,
                        margin_top + oy * scale + dy,
                        color,
                    );
                }
            }
        }
    }

    // Ruler: a minor tick per page, a major tick + label every `label_every` pages.
    let mut next_free = 0u32;
    for p in 0..n_pages {
        let pos = if reversed { src_h - 8 * (p + 1) } else { 8 * p } * scale;
        let abs_page = first_page + p as usize;
        let major = abs_page.is_multiple_of(opts.label_every as usize);
        let label = format!("0x{:0digits$X}", opts.base_offset + abs_page * width);

        if horizontal_ruler {
            let tick_len = if major { margin_top } else { MINOR_TICK_LEN };
            let color = if major { COLOR_LABEL } else { COLOR_MINOR_TICK };
            for y in margin_top - tick_len..margin_top {
                img.put_pixel(pos, y, color);
            }
            let lx = pos + PAD;
            if major && lx >= next_free && lx + label_w <= img_w {
                font::draw_text(&label, lx, PAD, |x, y| img.put_pixel(x, y, COLOR_LABEL));
                next_free = lx + label_w + PAD;
            }
        } else {
            let tick_len = if major { margin_left } else { MINOR_TICK_LEN };
            let color = if major { COLOR_LABEL } else { COLOR_MINOR_TICK };
            for x in margin_left - tick_len..margin_left {
                img.put_pixel(x, pos, color);
            }
            let ly = pos + PAD;
            if major && ly >= next_free && ly + GLYPH_HEIGHT <= img_h {
                font::draw_text(&label, PAD, ly, |x, y| img.put_pixel(x, y, COLOR_LABEL));
                next_free = ly + GLYPH_HEIGHT + PAD;
            }
        }
    }

    let start = opts.base_offset + base;
    let end = opts.base_offset + bytes.len().min(base + n_pages as usize * width);
    RenderedPart {
        image: img,
        start,
        end,
    }
}

/// Returns `bytes[offset..offset + len]`, or an error if out of range.
pub fn slice_region(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8]> {
    offset
        .checked_add(len)
        .and_then(|end| bytes.get(offset..end))
        .ok_or(Error::OutOfRange {
            offset,
            len,
            size: bytes.len(),
        })
}

/// Decodes a region as page-format data `width` columns wide. A trailing
/// partial page is zero-padded, so the frame height is always a multiple of 8.
pub fn region_frame(region: &[u8], width: u32) -> Result<Frame> {
    if width == 0 {
        return Err(Error::InvalidOption("width must be at least 1"));
    }
    if region.is_empty() {
        return Err(Error::InvalidOption("region is empty"));
    }
    let pages = u32::try_from(region.len().div_ceil(width as usize))
        .map_err(|_| Error::InvalidOption("region is too large"))?;
    let height = pages * 8;
    let mut padded = region.to_vec();
    padded.resize(ssd1306::encoded_len(width, height), 0);
    decode_ssd1306_pages(&padded, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn margin_left(opts: &RenderOptions, len: usize) -> u32 {
        let digits = label_digits(opts.base_offset + len);
        font::text_width(&"0".repeat(digits + 2)) + 2 * PAD + MINOR_TICK_LEN
    }

    #[test]
    fn label_digit_count() {
        assert_eq!(label_digits(0), 6);
        assert_eq!(label_digits(0xFF_FFFF), 6);
        assert_eq!(label_digits(0x100_0000), 7);
    }

    #[test]
    fn rejects_bad_options() {
        let mut o = RenderOptions::new(0);
        assert!(render_dump(&[0], &o).is_err());
        o.width = 8;
        o.scale = 0;
        assert!(render_dump(&[0], &o).is_err());
    }

    #[test]
    fn empty_input_renders_nothing() {
        assert!(
            render_dump(&[], &RenderOptions::new(128))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn pixels_follow_page_layout() {
        let bytes = [0x01, 0x00, 0x00, 0x80];
        let opts = RenderOptions::new(4);
        let parts = render_dump(&bytes, &opts).unwrap();
        assert_eq!(parts.len(), 1);
        let img = &parts[0].image;
        let m = margin_left(&opts, bytes.len());
        assert_eq!(img.dimensions(), (m + 4, 8));
        assert_eq!(*img.get_pixel(m, 0), COLOR_LIT);
        assert_eq!(*img.get_pixel(m + 1, 0), COLOR_OFF);
        assert_eq!(*img.get_pixel(m + 3, 7), COLOR_LIT);
        assert_eq!((parts[0].start, parts[0].end), (0, 4));
    }

    #[test]
    fn padding_is_marked() {
        let bytes = [0xFF; 5];
        let opts = RenderOptions::new(4);
        let parts = render_dump(&bytes, &opts).unwrap();
        let img = &parts[0].image;
        let m = margin_left(&opts, bytes.len());
        assert_eq!(img.height(), 16);
        assert_eq!(*img.get_pixel(m, 8), COLOR_LIT); // byte 4
        assert_eq!(*img.get_pixel(m + 1, 8), COLOR_PAD); // byte 5 doesn't exist
        assert_eq!(parts[0].end, 5);
    }

    #[test]
    fn splits_into_parts_aligned_to_labels() {
        let bytes = vec![0u8; 128 * 100];
        let mut opts = RenderOptions::new(128);
        opts.scale = 8; // 64 px per page -> 64 pages per 4096 px
        opts.base_offset = 0x1000;
        let parts = render_dump(&bytes, &opts).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].image.height(), 64 * 64);
        assert_eq!(parts[1].image.height(), 36 * 64);
        assert_eq!(parts[0].start, 0x1000);
        assert_eq!(parts[0].end, 0x1000 + 64 * 128);
        assert_eq!(parts[1].start, parts[0].end);
        assert_eq!(parts[1].end, 0x1000 + bytes.len());
    }

    #[test]
    fn rotation_90_puts_pages_on_horizontal_axis() {
        // 2 pages of 4 columns; page 0 fully lit, page 1 dark.
        let bytes = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
        let mut opts = RenderOptions::new(4);
        opts.rotation = Rotation::R90;
        let img = &render_dump(&bytes, &opts).unwrap()[0].image;
        let top = GLYPH_HEIGHT + 2 * PAD + MINOR_TICK_LEN;
        assert_eq!(img.dimensions(), (16, top + 4));
        // Clockwise: the top of the source (page 0) ends up on the right.
        assert_eq!(*img.get_pixel(15, top), COLOR_LIT);
        assert_eq!(*img.get_pixel(0, top), COLOR_OFF);
    }

    #[test]
    fn slice_region_bounds() {
        let data = [1, 2, 3, 4];
        assert_eq!(slice_region(&data, 1, 2).unwrap(), &[2, 3]);
        assert_eq!(slice_region(&data, 4, 0).unwrap(), &[] as &[u8]);
        assert!(slice_region(&data, 3, 2).is_err());
        assert!(slice_region(&data, usize::MAX, 2).is_err());
    }

    #[test]
    fn region_frame_pads_partial_page() {
        let f = region_frame(&[0xFF; 6], 4).unwrap();
        assert_eq!((f.width(), f.height()), (4, 16));
        assert_eq!(f.lit_count(), 6 * 8);
    }
}
