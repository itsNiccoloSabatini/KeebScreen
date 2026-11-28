// SPDX-License-Identifier: GPL-2.0-or-later

//! SSD1306/SH1106 "page" buffer format.
//!
//! The display RAM is split into horizontal *pages* 8 pixels tall. Each byte
//! is one 8-pixel vertical column slice of a page, least significant bit at
//! the top. Bytes run left to right across `width` columns, then continue
//! with the next page down:
//!
//! ```text
//!          col 0    col 1         col w-1
//! page 0   byte 0   byte 1   ...  byte w-1      bit 0 = row 0 ... bit 7 = row 7
//! page 1   byte w   byte w+1 ...  byte 2w-1     bit 0 = row 8 ...
//! ```
//!
//! This is also the layout QMK's `oled_write_raw()` expects.

use crate::{Error, Frame, Result};

/// Number of 8-pixel pages needed for `height` rows.
#[must_use]
pub fn page_count(height: u32) -> u32 {
    height.div_ceil(8)
}

/// Size in bytes of a `width`x`height` frame in page format.
#[must_use]
pub fn encoded_len(width: u32, height: u32) -> usize {
    width as usize * page_count(height) as usize
}

/// Encodes a frame into page format. If the height is not a multiple of 8,
/// the unused bits of the last page are zero.
#[must_use]
pub fn encode_ssd1306_pages(frame: &Frame) -> Vec<u8> {
    let width = frame.width() as usize;
    let mut out = vec![0u8; encoded_len(frame.width(), frame.height())];
    for (i, &on) in frame.pixels().iter().enumerate() {
        if on {
            let (x, y) = (i % width, i / width);
            out[(y / 8) * width + x] |= 1 << (y % 8);
        }
    }
    out
}

/// Decodes a page-format buffer into a `width`x`height` frame.
///
/// `bytes` must be exactly [`encoded_len`] long. If `height` is not a
/// multiple of 8, the unused bits of the last page are ignored.
pub fn decode_ssd1306_pages(bytes: &[u8], width: u32, height: u32) -> Result<Frame> {
    let mut frame = Frame::new(width, height)?;
    let expected = encoded_len(width, height);
    if bytes.len() != expected {
        return Err(Error::BufferLengthMismatch {
            width,
            height,
            expected,
            actual: bytes.len(),
        });
    }
    for (page, row) in (0u32..).zip(bytes.chunks(width as usize)) {
        for (x, &byte) in (0u32..).zip(row) {
            for bit in 0..8 {
                let y = page * 8 + bit;
                if y < height && byte & (1 << bit) != 0 {
                    frame.set(x, y, true);
                }
            }
        }
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!(page_count(32), 4);
        assert_eq!(page_count(40), 5);
        assert_eq!(page_count(30), 4);
        assert_eq!(encoded_len(128, 32), 512);
        assert_eq!(encoded_len(72, 40), 360);
        assert_eq!(encoded_len(64, 30), 256);
    }

    #[test]
    fn lsb_is_top_pixel() {
        // One column, one page: only bit 0 set -> only the top pixel lit.
        let f = decode_ssd1306_pages(&[0b0000_0001], 1, 8).unwrap();
        assert!(f.get(0, 0));
        assert_eq!(f.lit_count(), 1);

        let f = decode_ssd1306_pages(&[0b1000_0000], 1, 8).unwrap();
        assert!(f.get(0, 7));
        assert_eq!(f.lit_count(), 1);
    }

    #[test]
    fn bytes_run_across_then_down() {
        // 2 columns x 2 pages. Byte order: (p0,c0) (p0,c1) (p1,c0) (p1,c1).
        let f = decode_ssd1306_pages(&[0x01, 0x02, 0x04, 0x80], 2, 16).unwrap();
        assert!(f.get(0, 0));
        assert!(f.get(1, 1));
        assert!(f.get(0, 10));
        assert!(f.get(1, 15));
        assert_eq!(f.lit_count(), 4);
    }

    #[test]
    fn partial_last_page_ignores_extra_bits() {
        let f = decode_ssd1306_pages(&[0xFF], 1, 5).unwrap();
        assert_eq!(f.height(), 5);
        assert_eq!(f.lit_count(), 5);
    }

    #[test]
    fn rejects_wrong_length() {
        assert_eq!(
            decode_ssd1306_pages(&[0; 511], 128, 32),
            Err(Error::BufferLengthMismatch {
                width: 128,
                height: 32,
                expected: 512,
                actual: 511
            })
        );
    }

    /// Deterministic pseudo-random bytes (xorshift), no extra dev-dependency.
    fn noise(len: usize, mut seed: u32) -> Vec<u8> {
        (0..len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed.to_le_bytes()[0]
            })
            .collect()
    }

    #[test]
    fn encode_sets_lsb_for_top_pixel() {
        let mut f = Frame::new(2, 8).unwrap();
        f.set(0, 0, true);
        f.set(1, 7, true);
        assert_eq!(encode_ssd1306_pages(&f), vec![0x01, 0x80]);
    }

    #[test]
    fn bytes_round_trip() {
        for (w, h) in [(128, 32), (128, 64), (72, 40), (64, 32), (1, 8)] {
            let bytes = noise(encoded_len(w, h), w * 31 + h);
            let frame = decode_ssd1306_pages(&bytes, w, h).unwrap();
            assert_eq!(encode_ssd1306_pages(&frame), bytes, "{w}x{h}");
        }
    }

    #[test]
    fn frame_round_trip_including_partial_pages() {
        for (w, h) in [(128, 32), (72, 40), (64, 30), (5, 3), (17, 9)] {
            let pixels = noise((w * h) as usize, w + h)
                .into_iter()
                .map(|b| b & 1 == 1)
                .collect();
            let frame = Frame::from_pixels(w, h, pixels).unwrap();
            let bytes = encode_ssd1306_pages(&frame);
            assert_eq!(bytes.len(), encoded_len(w, h));
            assert_eq!(
                decode_ssd1306_pages(&bytes, w, h).unwrap(),
                frame,
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn partial_page_padding_bits_are_zero() {
        let mut f = Frame::new(1, 3).unwrap();
        for y in 0..3 {
            f.set(0, y, true);
        }
        assert_eq!(encode_ssd1306_pages(&f), vec![0b0000_0111]);
    }
}
