// SPDX-License-Identifier: GPL-2.0-or-later

//! **Writes the flash** over PICOBOOT: restores a full image (feature
//! `picoboot-write`). The read side ([`super::usb`]) cannot reach any of this.
//!
//! Per sector: read what is there, skip it if it already matches, otherwise
//! erase it, program it and read it back. So every sector of the image ends
//! up either confirmed identical or written and verified, and untouched
//! sectors cost no erase cycles.

use super::usb::Picoboot;
use super::write::{FLASH_SECTOR, check_rp2040_image, sector_target, sectors};
use super::{Command, FLASH_BASE};
use crate::{Error, Result};

/// Delay before the board leaves BOOTSEL after a restore.
pub const REBOOT_DELAY_MS: u32 = 500;

/// What a restore did, in sectors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    /// Erased, programmed and read back.
    pub written: u32,
    /// Already identical to the image: left alone.
    pub skipped: u32,
}

/// Restores `image` (a flash image starting at [`FLASH_BASE`]).
///
/// Before erasing anything it checks that the image is a plausible RP2040
/// image (boot2 CRC32) and fits the board's flash. Flash past the end of the
/// image is kept, including the tail of the last partial sector.
/// `progress(done, total)` is called after every sector.
pub async fn restore_flash(
    picoboot: &mut Picoboot,
    image: &[u8],
    mut progress: impl FnMut(u32, u32),
) -> Result<RestoreReport> {
    check_rp2040_image(image)?;
    let total = u32::try_from(image.len()).map_err(|_| Error::InvalidOption("image too large"))?;
    picoboot.prepare().await?;
    if let Some(size) = picoboot.guess_size().await?
        && total > size
    {
        return Err(Error::Usb(format!(
            "the image ({total} bytes) is larger than this board's flash ({size} bytes)"
        )));
    }

    let mut report = RestoreReport::default();
    progress(0, total);
    for (addr, part) in sectors(image) {
        let current = picoboot.read(addr, FLASH_SECTOR).await?;
        let target = sector_target(&current, part);
        if target == current {
            report.skipped += 1;
        } else {
            write_sector(picoboot, addr, &target).await?;
            report.written += 1;
        }
        let done = addr - FLASH_BASE + u32::try_from(part.len()).unwrap_or(FLASH_SECTOR);
        progress(done, total);
    }
    Ok(report)
}

/// Erases one sector, programs `target` (unless it is blank) and reads it back.
async fn write_sector(picoboot: &mut Picoboot, addr: u32, target: &[u8]) -> Result<()> {
    picoboot
        .transact(&Command::flash_erase(addr, FLASH_SECTOR)?, &[])
        .await?;
    if target.iter().any(|&b| b != 0xFF) {
        picoboot
            .transact(&Command::write(addr, FLASH_SECTOR)?, target)
            .await?;
    }
    let back = picoboot.read(addr, FLASH_SECTOR).await?;
    if let Some(i) = back.iter().zip(target).position(|(a, b)| a != b) {
        return Err(Error::Usb(format!(
            "verify failed at offset {:#x}: wrote {:#04x}, read {:#04x}",
            addr - FLASH_BASE + u32::try_from(i).unwrap_or(0),
            target[i],
            back[i]
        )));
    }
    Ok(())
}

/// Leaves BOOTSEL and starts the flashed firmware after `delay_ms`.
pub async fn reboot(picoboot: &mut Picoboot, delay_ms: u32) -> Result<()> {
    picoboot
        .transact(&Command::reboot(delay_ms), &[])
        .await
        .map(|_| ())
}
