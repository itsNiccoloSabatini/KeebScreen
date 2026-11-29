// SPDX-License-Identifier: GPL-2.0-or-later

//! Checksums of the display protocol (`docs/protocol.md`, "Checksums").
//! Bitwise implementations, like the firmware's: frames are small.

/// CRC-16/CCITT-FALSE: poly `0x1021`, init `0xFFFF`, no reflection, xorout 0.
#[must_use]
pub fn crc16_ccitt_false(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// CRC-32/ISO-HDLC (zlib's `crc32`): reflected poly `0xEDB88320`, init and
/// xorout `0xFFFFFFFF`.
#[must_use]
pub fn crc32_iso_hdlc(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_values() {
        assert_eq!(crc16_ccitt_false(b"123456789"), 0x29B1);
        assert_eq!(crc32_iso_hdlc(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc16_ccitt_false(b""), 0xFFFF);
        assert_eq!(crc32_iso_hdlc(b""), 0);
    }
}
