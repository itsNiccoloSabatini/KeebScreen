// SPDX-License-Identifier: GPL-2.0-or-later

//! Converting regular images into 1-bit [`Frame`]s: resize, then dither.

use image::imageops::{self, FilterType};
use image::{DynamicImage, RgbaImage};

use crate::{Error, Frame, Result};

/// How grayscale is reduced to on/off pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dither {
    /// Error diffusion to 4 neighbours; smooth gradients, good for photos.
    #[default]
    FloydSteinberg,
    /// Diffuses only 3/4 of the error; higher contrast, crisper on tiny OLEDs.
    Atkinson,
    /// Plain cut-off, no diffusion; best for line art and logos.
    Threshold,
}

/// How the source is fitted into the target size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Resize {
    /// Keep the aspect ratio, letterbox with unlit pixels.
    #[default]
    Fit,
    /// Keep the aspect ratio, crop what overflows.
    Fill,
    /// Ignore the aspect ratio.
    Stretch,
}

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    pub width: u32,
    pub height: u32,
    pub dither: Dither,
    pub resize: Resize,
    /// Luminance cut-off (0–255): pixels at or above it are lit.
    pub threshold: u8,
    /// Light pixels become unlit and vice versa.
    pub invert: bool,
}

impl ConvertOptions {
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            dither: Dither::default(),
            resize: Resize::default(),
            threshold: 128,
            invert: false,
        }
    }
}

/// Converts an image to a `width`x`height` frame.
///
/// Transparent areas count as unlit (the image is composited on black, the
/// colour of an OLED that is off). If the image already has the target size
/// it is not resampled, so pixel art stays pixel-exact.
pub fn convert_image(image: &DynamicImage, opts: &ConvertOptions) -> Result<Frame> {
    if opts.width == 0 || opts.height == 0 {
        return Err(Error::EmptyFrame {
            width: opts.width,
            height: opts.height,
        });
    }
    let resized = resize(image, opts);
    let mut lum = luminance(&resized);
    if opts.invert {
        for v in &mut lum {
            *v = 255.0 - *v;
        }
    }
    let pixels = match opts.dither {
        Dither::Threshold => {
            let t = f32::from(opts.threshold);
            lum.iter().map(|&v| v >= t).collect()
        }
        Dither::FloydSteinberg => diffuse(&mut lum, opts, FLOYD_STEINBERG),
        Dither::Atkinson => diffuse(&mut lum, opts, ATKINSON),
    };
    Frame::from_pixels(opts.width, opts.height, pixels)
}

fn resize(image: &DynamicImage, opts: &ConvertOptions) -> RgbaImage {
    let (w, h) = (opts.width, opts.height);
    if image.width() == w && image.height() == h {
        return image.to_rgba8();
    }
    let filter = FilterType::Lanczos3;
    match opts.resize {
        Resize::Stretch => image.resize_exact(w, h, filter).to_rgba8(),
        Resize::Fill => image.resize_to_fill(w, h, filter).to_rgba8(),
        Resize::Fit => {
            let scaled = image.resize(w, h, filter).to_rgba8();
            let mut canvas = RgbaImage::new(w, h); // transparent = unlit
            let x = (w - scaled.width()) / 2;
            let y = (h - scaled.height()) / 2;
            imageops::overlay(&mut canvas, &scaled, i64::from(x), i64::from(y));
            canvas
        }
    }
}

/// Rec. 709 luma (0–255) premultiplied by alpha, row-major.
fn luminance(image: &RgbaImage) -> Vec<f32> {
    image
        .pixels()
        .map(|p| {
            let [r, g, b, a] = p.0.map(f32::from);
            (0.2126 * r + 0.7152 * g + 0.0722 * b) * a / 255.0
        })
        .collect()
}

/// Error-diffusion kernel: `(dx, dy, weight)` relative to the current pixel.
type Kernel = &'static [(isize, usize, f32)];

const FLOYD_STEINBERG: Kernel = &[
    (1, 0, 7.0 / 16.0),
    (-1, 1, 3.0 / 16.0),
    (0, 1, 5.0 / 16.0),
    (1, 1, 1.0 / 16.0),
];

const ATKINSON: Kernel = &[
    (1, 0, 1.0 / 8.0),
    (2, 0, 1.0 / 8.0),
    (-1, 1, 1.0 / 8.0),
    (0, 1, 1.0 / 8.0),
    (1, 1, 1.0 / 8.0),
    (0, 2, 1.0 / 8.0),
];

fn diffuse(lum: &mut [f32], opts: &ConvertOptions, kernel: Kernel) -> Vec<bool> {
    let (w, h) = (opts.width as usize, opts.height as usize);
    let t = f32::from(opts.threshold);
    let mut out = Vec::with_capacity(lum.len());
    for y in 0..h {
        for x in 0..w {
            let old = lum[y * w + x];
            let on = old >= t;
            out.push(on);
            let err = old - if on { 255.0 } else { 0.0 };
            for &(dx, dy, weight) in kernel {
                let ny = y + dy;
                if let Some(nx) = x.checked_add_signed(dx)
                    && nx < w
                    && ny < h
                {
                    lum[ny * w + nx] += err * weight;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use image::{GrayImage, Luma, Rgba};

    use super::*;

    const ALL: [Dither; 3] = [Dither::FloydSteinberg, Dither::Atkinson, Dither::Threshold];

    fn gray(w: u32, h: u32, v: u8) -> DynamicImage {
        DynamicImage::ImageLuma8(GrayImage::from_pixel(w, h, Luma([v])))
    }

    fn opts(w: u32, h: u32, dither: Dither) -> ConvertOptions {
        ConvertOptions {
            dither,
            ..ConvertOptions::new(w, h)
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn lit_ratio(f: &Frame) -> f32 {
        f.lit_count() as f32 / f.pixels().len() as f32
    }

    #[test]
    fn black_and_white_are_exact_for_all_methods() {
        for d in ALL {
            let black = convert_image(&gray(16, 16, 0), &opts(16, 16, d)).unwrap();
            assert_eq!(black.lit_count(), 0, "{d:?}");
            let white = convert_image(&gray(16, 16, 255), &opts(16, 16, d)).unwrap();
            assert_eq!(white.lit_count(), 256, "{d:?}");
        }
    }

    #[test]
    fn threshold_splits_gradient() {
        let img = DynamicImage::ImageLuma8(GrayImage::from_fn(256, 1, |x, _| {
            Luma([u8::try_from(x).unwrap()])
        }));
        let mut o = opts(256, 1, Dither::Threshold);
        o.threshold = 100;
        let f = convert_image(&img, &o).unwrap();
        assert!(!f.get(99, 0));
        assert!(f.get(100, 0));
        assert_eq!(f.lit_count(), 156);
    }

    #[test]
    fn diffusion_preserves_mid_gray_density() {
        let img = gray(64, 64, 128);
        let fs = convert_image(&img, &opts(64, 64, Dither::FloydSteinberg)).unwrap();
        assert!((lit_ratio(&fs) - 0.5).abs() < 0.03, "{}", lit_ratio(&fs));
        let at = convert_image(&img, &opts(64, 64, Dither::Atkinson)).unwrap();
        assert!((lit_ratio(&at) - 0.5).abs() < 0.1, "{}", lit_ratio(&at));
        // Threshold, by contrast, turns the whole thing on.
        let th = convert_image(&img, &opts(64, 64, Dither::Threshold)).unwrap();
        assert_eq!(th.lit_count(), 64 * 64);
    }

    #[test]
    fn diffusion_tracks_light_gray() {
        let img = gray(64, 64, 64); // ~25 %
        let fs = convert_image(&img, &opts(64, 64, Dither::FloydSteinberg)).unwrap();
        assert!((lit_ratio(&fs) - 0.25).abs() < 0.03, "{}", lit_ratio(&fs));
    }

    #[test]
    fn same_size_is_not_resampled() {
        let checker =
            GrayImage::from_fn(8, 8, |x, y| Luma([if (x + y) % 2 == 0 { 255 } else { 0 }]));
        let f = convert_image(
            &DynamicImage::ImageLuma8(checker),
            &opts(8, 8, Dither::Threshold),
        )
        .unwrap();
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(f.get(x, y), (x + y) % 2 == 0);
            }
        }
    }

    #[test]
    fn fit_letterboxes() {
        let f = convert_image(&gray(10, 10, 255), &opts(30, 10, Dither::Threshold)).unwrap();
        assert!(!f.get(0, 5) && !f.get(29, 5));
        assert!(f.get(15, 5));
        assert_eq!(f.lit_count(), 100);
    }

    #[test]
    fn stretch_and_fill_cover_everything() {
        for resize in [Resize::Stretch, Resize::Fill] {
            let mut o = opts(30, 10, Dither::Threshold);
            o.resize = resize;
            let f = convert_image(&gray(10, 10, 255), &o).unwrap();
            assert_eq!(f.lit_count(), 300, "{resize:?}");
        }
    }

    #[test]
    fn transparent_is_unlit_and_invert_flips() {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, Rgba([255, 255, 255, 0])));
        let mut o = opts(4, 4, Dither::Threshold);
        assert_eq!(convert_image(&img, &o).unwrap().lit_count(), 0);
        o.invert = true;
        assert_eq!(convert_image(&img, &o).unwrap().lit_count(), 16);
    }

    #[test]
    fn rejects_empty_target() {
        assert!(convert_image(&gray(4, 4, 0), &opts(0, 4, Dither::Threshold)).is_err());
    }
}
