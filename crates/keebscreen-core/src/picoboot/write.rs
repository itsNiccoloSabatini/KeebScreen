// SPDX-License-Identifier: GPL-2.0-or-later

//! Write side of PICOBOOT: the commands that change the flash (`FLASH_ERASE`,
//! `WRITE`) or leave BOOTSEL (`REBOOT`), and the checks done before using
//! them. Kept apart from the read side on purpose; the USB code that sends
//! these is in `restore` (feature `picoboot-write`).

use super::{Command, FLASH_BASE, FLASH_PAGE, FLASH_WINDOW};
use crate::{Error, Result};

/// Write-side command IDs (bit 7 clear: data, if any, goes host → device).
mod id {
    pub const REBOOT: u8 = 0x02;
    pub const FLASH_ERASE: u8 = 0x03;
    pub const WRITE: u8 = 0x05;
}

/// Flash erase sector: `FLASH_ERASE` works on whole sectors.
pub const FLASH_SECTOR: u32 = 4096;

/// Size of the RP2040 second-stage bootloader at the start of the flash.
pub const BOOT2_SIZE: usize = 256;

impl Command {
    fn range(id: u8, addr: u32, len: u32, transfer_len: u32) -> Self {
        let mut args = [0; 16];
        args[..4].copy_from_slice(&addr.to_le_bytes());
        args[4..8].copy_from_slice(&len.to_le_bytes());
        Self {
            id,
            args,
            args_len: 8,
            transfer_len,
        }
    }

    /// Erases `len` bytes at `addr`; both must be [`FLASH_SECTOR`]-aligned.
    pub fn flash_erase(addr: u32, len: u32) -> Result<Self> {
        if len == 0 || !addr.is_multiple_of(FLASH_SECTOR) || !len.is_multiple_of(FLASH_SECTOR) {
            return Err(Error::InvalidOption(
                "flash erase must cover whole 4 KiB sectors",
            ));
        }
        Ok(Self::range(id::FLASH_ERASE, addr, len, 0))
    }

    /// Programs `len` bytes at `addr` (data follows on bulk OUT); both must be
    /// [`FLASH_PAGE`]-aligned and the range must be erased first.
    pub fn write(addr: u32, len: u32) -> Result<Self> {
        if len == 0 || !addr.is_multiple_of(FLASH_PAGE) || !len.is_multiple_of(FLASH_PAGE) {
            return Err(Error::InvalidOption(
                "flash write must cover whole 256-byte pages",
            ));
        }
        Ok(Self::range(id::WRITE, addr, len, len))
    }

    /// Reboots into the flashed firmware after `delay_ms` (PC/SP 0: normal boot).
    #[must_use]
    pub fn reboot(delay_ms: u32) -> Self {
        let mut args = [0; 16];
        args[8..12].copy_from_slice(&delay_ms.to_le_bytes());
        Self {
            id: id::REBOOT,
            args,
            args_len: 12,
            transfer_len: 0,
        }
    }
}

/// CRC-32/MPEG-2 (poly `0x04C11DB7`, init `0xFFFFFFFF`, no reflection, no
/// final XOR): the checksum the RP2040 boot ROM uses for boot2.
#[must_use]
pub fn crc32_mpeg2(data: &[u8]) -> u32 {
    data.iter().fold(0xFFFF_FFFF_u32, |mut crc, &byte| {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// Checks that `image` looks like an RP2040 flash image before anything is
/// erased: it fits the XIP window and starts with a boot2 whose CRC32 (last
/// 4 bytes of the first 256, little-endian) is valid, which is what the
/// boot ROM checks before running it.
pub fn check_rp2040_image(image: &[u8]) -> Result<()> {
    if image.len() < BOOT2_SIZE {
        return Err(Error::InvalidOption(
            "image is shorter than the 256-byte RP2040 boot2",
        ));
    }
    if image.len() > FLASH_WINDOW as usize {
        return Err(Error::InvalidOption("image is larger than 16 MB"));
    }
    let (code, stored) = image[..BOOT2_SIZE].split_at(BOOT2_SIZE - 4);
    let stored = u32::from_le_bytes([stored[0], stored[1], stored[2], stored[3]]);
    if crc32_mpeg2(code) != stored {
        return Err(Error::InvalidOption(
            "not an RP2040 flash image: the boot2 CRC32 in the first 256 bytes is wrong",
        ));
    }
    Ok(())
}

/// Splits an image starting at [`FLASH_BASE`] into `(sector address, bytes)`
/// pairs; the last chunk may be shorter than a sector.
pub fn sectors(image: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    image
        .chunks(FLASH_SECTOR as usize)
        .zip((FLASH_BASE..).step_by(FLASH_SECTOR as usize))
        .map(|(chunk, addr)| (addr, chunk))
}

/// What a sector must contain after the restore: the image bytes, followed
/// by whatever is currently in the sector past the end of the image, so a
/// partial image never clobbers the flash after it.
#[must_use]
pub fn sector_target(current: &[u8], image_part: &[u8]) -> Vec<u8> {
    let mut target = current.to_vec();
    let n = image_part.len().min(target.len());
    target[..n].copy_from_slice(&image_part[..n]);
    target
}

#[cfg(test)]
mod tests {
    use super::super::Step;
    use super::*;

    #[test]
    fn write_side_commands() {
        let erase = Command::flash_erase(FLASH_BASE + 0x1000, 0x2000).unwrap();
        let p = erase.encode(3);
        assert_eq!(p[8..10], [0x03, 8]);
        assert_eq!(&p[12..16], &[0, 0, 0, 0]);
        assert_eq!(&p[16..24], &[0x00, 0x10, 0x00, 0x10, 0x00, 0x20, 0, 0]);
        assert_eq!(erase.steps(), [Step::Command, Step::AckIn]);
        assert!(Command::flash_erase(FLASH_BASE + 0x100, 0x1000).is_err());
        assert!(Command::flash_erase(FLASH_BASE, 0x800).is_err());

        let write = Command::write(FLASH_BASE + 0x100, 0x200).unwrap();
        let p = write.encode(4);
        assert_eq!(p[8..10], [0x05, 8]);
        assert_eq!(&p[12..16], &[0x00, 0x02, 0, 0]);
        assert_eq!(
            write.steps(),
            [Step::Command, Step::DataOut(0x200), Step::AckIn]
        );
        assert!(Command::write(FLASH_BASE + 1, 0x100).is_err());
        assert!(Command::write(FLASH_BASE, 0x80).is_err());

        let reboot = Command::reboot(500);
        let p = reboot.encode(5);
        assert_eq!(p[8..10], [0x02, 12]);
        assert_eq!(&p[16..28], &[0, 0, 0, 0, 0, 0, 0, 0, 0xF4, 0x01, 0, 0]);
        assert_eq!(reboot.steps(), [Step::Command, Step::AckIn]);
    }

    #[test]
    fn crc_known_answer() {
        assert_eq!(crc32_mpeg2(b"123456789"), 0x0376_E6E7);
    }

    fn image_with_boot2(len: usize) -> Vec<u8> {
        let mut image: Vec<u8> = (0..len)
            .map(|i| u8::try_from(i % 253).unwrap_or(0))
            .collect();
        let crc = crc32_mpeg2(&image[..BOOT2_SIZE - 4]);
        image[BOOT2_SIZE - 4..BOOT2_SIZE].copy_from_slice(&crc.to_le_bytes());
        image
    }

    #[test]
    fn boot2_check() {
        let mut image = image_with_boot2(8192);
        assert!(check_rp2040_image(&image).is_ok());
        image[10] ^= 1;
        assert!(check_rp2040_image(&image).is_err());
        assert!(check_rp2040_image(&[0xFF; 100]).is_err());
        assert!(
            check_rp2040_image(&[0xFF; 4096]).is_err(),
            "erased flash is not an image"
        );
    }

    #[test]
    fn sectors_and_targets() {
        let image = vec![0xAB; 2 * 4096 + 10];
        let s: Vec<_> = sectors(&image).map(|(a, c)| (a, c.len())).collect();
        assert_eq!(
            s,
            [
                (FLASH_BASE, 4096),
                (FLASH_BASE + 4096, 4096),
                (FLASH_BASE + 8192, 10)
            ]
        );
        let current = vec![0x11; 4096];
        let target = sector_target(&current, &[0xAB; 10]);
        assert_eq!(&target[..10], &[0xAB; 10]);
        assert!(target[10..].iter().all(|&b| b == 0x11), "tail is kept");
        assert_eq!(sector_target(&current, &[0x22; 4096]), vec![0x22; 4096]);
    }
}
