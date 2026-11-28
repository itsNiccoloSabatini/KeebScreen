// SPDX-License-Identifier: GPL-2.0-or-later

use std::fmt;

use image::{GrayImage, Luma};

use crate::{Error, Result};

/// Clockwise rotation in 90° steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    #[default]
    R0,
    R90,
    R180,
    R270,
}

impl Rotation {
    pub fn from_degrees(degrees: u32) -> Result<Self> {
        match degrees {
            0 => Ok(Self::R0),
            90 => Ok(Self::R90),
            180 => Ok(Self::R180),
            270 => Ok(Self::R270),
            other => Err(Error::InvalidRotation(other)),
        }
    }

    #[must_use]
    pub fn degrees(self) -> u32 {
        match self {
            Self::R0 => 0,
            Self::R90 => 90,
            Self::R180 => 180,
            Self::R270 => 270,
        }
    }

    /// Whether rotating swaps width and height.
    #[must_use]
    pub fn is_transposed(self) -> bool {
        matches!(self, Self::R90 | Self::R270)
    }

    /// Dimensions of a `width`x`height` area after rotation.
    #[must_use]
    pub fn rotated_dims(self, width: u32, height: u32) -> (u32, u32) {
        if self.is_transposed() {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// Maps a coordinate in the rotated output back to the source area of
    /// size `width`x`height` (the dimensions *before* rotation).
    #[must_use]
    pub fn source_coords(self, x: u32, y: u32, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::R0 => (x, y),
            Self::R90 => (y, height - 1 - x),
            Self::R180 => (width - 1 - x, height - 1 - y),
            Self::R270 => (width - 1 - y, x),
        }
    }
}

impl fmt::Display for Rotation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}°", self.degrees())
    }
}

/// A 1-bit image: `true` means the pixel is lit.
///
/// Pixels are stored row-major, top-left first.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    width: u32,
    height: u32,
    pixels: Vec<bool>,
}

impl Frame {
    /// A blank (all pixels off) frame.
    pub fn new(width: u32, height: u32) -> Result<Self> {
        Self::check_dims(width, height)?;
        Ok(Self {
            width,
            height,
            pixels: vec![false; width as usize * height as usize],
        })
    }

    /// Builds a frame from a row-major pixel buffer.
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<bool>) -> Result<Self> {
        Self::check_dims(width, height)?;
        let expected = width as usize * height as usize;
        if pixels.len() != expected {
            return Err(Error::PixelCountMismatch {
                expected,
                actual: pixels.len(),
            });
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    fn check_dims(width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Err(Error::EmptyFrame { width, height });
        }
        Ok(())
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[must_use]
    pub fn pixels(&self) -> &[bool] {
        &self.pixels
    }

    fn index(&self, x: u32, y: u32) -> usize {
        assert!(
            x < self.width && y < self.height,
            "pixel ({x}, {y}) outside {}x{} frame",
            self.width,
            self.height
        );
        y as usize * self.width as usize + x as usize
    }

    /// Panics if `(x, y)` is outside the frame.
    #[must_use]
    pub fn get(&self, x: u32, y: u32) -> bool {
        self.pixels[self.index(x, y)]
    }

    /// Panics if `(x, y)` is outside the frame.
    pub fn set(&mut self, x: u32, y: u32, on: bool) {
        let i = self.index(x, y);
        self.pixels[i] = on;
    }

    /// Number of lit pixels.
    #[must_use]
    pub fn lit_count(&self) -> usize {
        self.pixels.iter().filter(|&&p| p).count()
    }

    #[must_use]
    pub fn inverted(&self) -> Self {
        Self {
            pixels: self.pixels.iter().map(|p| !p).collect(),
            ..*self
        }
    }

    #[must_use]
    pub fn rotated(&self, rotation: Rotation) -> Self {
        let (w, h) = rotation.rotated_dims(self.width, self.height);
        let mut pixels = Vec::with_capacity(self.pixels.len());
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = rotation.source_coords(x, y, self.width, self.height);
                pixels.push(self.get(sx, sy));
            }
        }
        Self {
            width: w,
            height: h,
            pixels,
        }
    }

    /// Renders the frame as a grayscale image (lit = white), each pixel
    /// enlarged to a `scale`x`scale` block.
    #[must_use]
    pub fn to_luma_image(&self, scale: u32) -> GrayImage {
        let scale = scale.max(1);
        GrayImage::from_fn(self.width * scale, self.height * scale, |x, y| {
            Luma([if self.get(x / scale, y / scale) {
                255
            } else {
                0
            }])
        })
    }
}

impl fmt::Debug for Frame {
    /// ASCII-art dump, handy in test failure output.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Frame {}x{}", self.width, self.height)?;
        for row in self.pixels.chunks(self.width as usize) {
            let line: String = row.iter().map(|&p| if p { '#' } else { '.' }).collect();
            writeln!(f, "{line}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3x2 frame:
    /// ```text
    /// #..
    /// ##.
    /// ```
    fn sample() -> Frame {
        Frame::from_pixels(3, 2, vec![true, false, false, true, true, false]).unwrap()
    }

    #[test]
    fn rejects_bad_dimensions() {
        assert!(matches!(Frame::new(0, 8), Err(Error::EmptyFrame { .. })));
        assert_eq!(
            Frame::from_pixels(2, 2, vec![false; 3]),
            Err(Error::PixelCountMismatch {
                expected: 4,
                actual: 3
            })
        );
    }

    #[test]
    fn rotation_degrees_round_trip() {
        for d in [0, 90, 180, 270] {
            assert_eq!(Rotation::from_degrees(d).unwrap().degrees(), d);
        }
        assert_eq!(Rotation::from_degrees(45), Err(Error::InvalidRotation(45)));
    }

    #[test]
    fn rotate_90_is_clockwise() {
        let r = sample().rotated(Rotation::R90);
        // ##  <- original left column becomes the top row
        // #.
        // ..
        let expected =
            Frame::from_pixels(2, 3, vec![true, true, true, false, false, false]).unwrap();
        assert_eq!(r, expected);
    }

    #[test]
    fn rotate_180_and_270() {
        let f = sample();
        let r180 = Frame::from_pixels(3, 2, vec![false, true, true, false, false, true]).unwrap();
        assert_eq!(f.rotated(Rotation::R180), r180);
        assert_eq!(
            f.rotated(Rotation::R270),
            f.rotated(Rotation::R90).rotated(Rotation::R180)
        );
    }

    #[test]
    fn four_quarter_turns_are_identity() {
        let f = sample();
        let r = (0..4).fold(f.clone(), |acc, _| acc.rotated(Rotation::R90));
        assert_eq!(r, f);
    }

    #[test]
    fn invert_and_count() {
        let f = sample();
        assert_eq!(f.lit_count(), 3);
        assert_eq!(f.inverted().lit_count(), 3);
        assert_eq!(f.inverted().inverted(), f);
    }

    #[test]
    fn luma_image_scales() {
        let img = sample().to_luma_image(2);
        assert_eq!(img.dimensions(), (6, 4));
        assert_eq!(img.get_pixel(1, 1).0, [255]);
        assert_eq!(img.get_pixel(2, 0).0, [0]);
    }
}
