// SPDX-License-Identifier: GPL-2.0-or-later

//! Minimal 5x7 bitmap font for offset labels: hex digits and `x`.

pub const GLYPH_WIDTH: u32 = 5;
pub const GLYPH_HEIGHT: u32 = 7;
/// Horizontal advance per character, including 1 px spacing.
pub const ADVANCE: u32 = GLYPH_WIDTH + 1;

/// Rows top to bottom; bit 4 is the leftmost column.
fn glyph(c: char) -> Option<[u8; 7]> {
    Some(match c.to_ascii_uppercase() {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'X' => [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        _ => return None,
    })
}

/// Width in pixels of `text` when drawn with [`draw_text`].
pub fn text_width(text: &str) -> u32 {
    text.chars()
        .fold(0u32, |w, _| w + ADVANCE)
        .saturating_sub(1)
}

/// Calls `put(x, y)` for every set pixel of `text` drawn at `(x0, y0)`.
/// Unsupported characters are rendered as blanks.
pub fn draw_text(text: &str, x0: u32, y0: u32, mut put: impl FnMut(u32, u32)) {
    for (i, c) in (0u32..).zip(text.chars()) {
        let Some(rows) = glyph(c) else { continue };
        let cx = x0 + i * ADVANCE;
        for (dy, row) in (0u32..).zip(rows) {
            for dx in 0..GLYPH_WIDTH {
                if row & (0x10 >> dx) != 0 {
                    put(cx + dx, y0 + dy);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_and_pixels() {
        assert_eq!(text_width("0x1F"), 4 * ADVANCE - 1);
        let mut n = 0;
        draw_text("1", 0, 0, |x, y| {
            assert!(x < GLYPH_WIDTH && y < GLYPH_HEIGHT);
            n += 1;
        });
        // '1' glyph has 1+2+1+1+1+1+3 set pixels.
        assert_eq!(n, 10);
    }
}
