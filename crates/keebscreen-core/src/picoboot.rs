// SPDX-License-Identifier: GPL-2.0-or-later

//! RP2040 BOOTSEL bootloader (PICOBOOT): read, and restore whole images.
//!
//! In BOOTSEL mode the RP2040 boot ROM exposes a vendor USB interface with
//! one bulk OUT and one bulk IN endpoint (RP2040 datasheet, section 2.8.5).
//! Every command is a 32-byte packet on OUT, an optional data phase, then a
//! zero-length "ack" packet in the opposite direction.
//!
//! Reading needs `EXCLUSIVE_ACCESS` (blocks mass-storage writes meanwhile),
//! `EXIT_XIP` (lets the boot ROM issue plain flash reads) and `READ`.
//! Restoring a backup adds `FLASH_ERASE`, `WRITE` and `REBOOT`; those are
//! only used by [`usb::Picoboot::restore_flash`], after the user confirms.
//! `EXEC` and `VECTORIZE_FLASH` are not encoded.
//!
//! Everything here is pure (no I/O) so it is tested without hardware; the
//! USB driver lives in [`usb`] (feature `picoboot`).

#[cfg(feature = "picoboot")]
pub mod usb;

use crate::{Error, Result};

/// Raspberry Pi USB vendor ID.
pub const RPI_VID: u16 = 0x2E8A;
/// RP2040 boot ROM (BOOTSEL mode) product ID.
pub const RP2040_BOOTSEL_PID: u16 = 0x0003;
/// Interface class of the PICOBOOT interface (vendor specific).
pub const INTERFACE_CLASS: u8 = 0xFF;

/// Start of the flash in the RP2040 address space (XIP window).
pub const FLASH_BASE: u32 = 0x1000_0000;
/// Size of the XIP window, i.e. the largest flash the RP2040 can address.
pub const FLASH_WINDOW: u32 = 16 * 1024 * 1024;
/// Flash program page.
pub const FLASH_PAGE: u32 = 256;

/// `dMagic` of every command packet.
pub const MAGIC: u32 = 0x431F_D10B;
/// Size of a command packet.
pub const COMMAND_SIZE: usize = 32;

/// Interface control requests (vendor, recipient interface).
pub mod request {
    /// Resets the PICOBOOT interface state and clears endpoint stalls.
    pub const RESET: u8 = 0x41;
    /// Returns the 16-byte status of the last command.
    pub const COMMAND_STATUS: u8 = 0x42;
    /// Length of the `COMMAND_STATUS` answer.
    pub const COMMAND_STATUS_LEN: u16 = 16;
}

/// Command IDs. Bit 7 set means the data phase goes device → host.
mod id {
    pub const EXCLUSIVE_ACCESS: u8 = 0x01;
    pub const REBOOT: u8 = 0x02;
    pub const FLASH_ERASE: u8 = 0x03;
    pub const READ: u8 = 0x84;
    pub const WRITE: u8 = 0x05;
    pub const EXIT_XIP: u8 = 0x06;
}

/// Flash erase sector: `FLASH_ERASE` works on whole sectors.
pub const FLASH_SECTOR: u32 = 4096;

/// `EXCLUSIVE_ACCESS` argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exclusive {
    /// No restriction on the mass-storage interface.
    No = 0,
    /// Mass-storage writes fail (the drive stays visible and readable).
    Yes = 1,
}

/// A read-side PICOBOOT command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    id: u8,
    args: [u8; 16],
    args_len: u8,
    transfer_len: u32,
}

/// One USB transfer of a command exchange, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Send the 32-byte command packet on bulk OUT.
    Command,
    /// Receive exactly this many data bytes on bulk IN.
    DataIn(usize),
    /// Send exactly this many data bytes on bulk OUT.
    DataOut(usize),
    /// Send a zero-length packet on bulk OUT (ack of an IN command).
    AckOut,
    /// Receive a zero-length packet on bulk IN (ack of an OUT command).
    AckIn,
}

impl Command {
    #[must_use]
    pub fn exclusive_access(mode: Exclusive) -> Self {
        let mut args = [0; 16];
        args[0] = mode as u8;
        Self {
            id: id::EXCLUSIVE_ACCESS,
            args,
            args_len: 1,
            transfer_len: 0,
        }
    }

    #[must_use]
    pub fn exit_xip() -> Self {
        Self {
            id: id::EXIT_XIP,
            args: [0; 16],
            args_len: 0,
            transfer_len: 0,
        }
    }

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

    /// Reads `len` bytes at absolute address `addr`.
    pub fn read(addr: u32, len: u32) -> Result<Self> {
        if len == 0 {
            return Err(Error::InvalidOption(
                "PICOBOOT read length must be non-zero",
            ));
        }
        let mut args = [0; 16];
        args[..4].copy_from_slice(&addr.to_le_bytes());
        args[4..8].copy_from_slice(&len.to_le_bytes());
        Ok(Self {
            id: id::READ,
            args,
            args_len: 8,
            transfer_len: len,
        })
    }

    #[must_use]
    pub fn id(&self) -> u8 {
        self.id
    }

    /// Whether the data phase (if any) goes device → host.
    #[must_use]
    pub fn is_in(&self) -> bool {
        self.id & 0x80 != 0
    }

    #[must_use]
    pub fn transfer_len(&self) -> u32 {
        self.transfer_len
    }

    /// The 32-byte command packet.
    #[must_use]
    pub fn encode(&self, token: u32) -> [u8; COMMAND_SIZE] {
        let mut p = [0u8; COMMAND_SIZE];
        p[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        p[4..8].copy_from_slice(&token.to_le_bytes());
        p[8] = self.id;
        p[9] = self.args_len;
        p[12..16].copy_from_slice(&self.transfer_len.to_le_bytes());
        p[16..32].copy_from_slice(&self.args);
        p
    }

    /// The transfers that make up this command.
    #[must_use]
    pub fn steps(&self) -> Vec<Step> {
        let mut steps = vec![Step::Command];
        if self.is_in() {
            if self.transfer_len > 0 {
                steps.push(Step::DataIn(self.transfer_len as usize));
            }
            steps.push(Step::AckOut);
        } else {
            if self.transfer_len > 0 {
                steps.push(Step::DataOut(self.transfer_len as usize));
            }
            steps.push(Step::AckIn);
        }
        steps
    }
}

/// Answer of the `COMMAND_STATUS` control request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandStatus {
    pub token: u32,
    pub code: u32,
    pub cmd_id: u8,
    pub in_progress: bool,
}

impl CommandStatus {
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let word = |i: usize| -> Option<u32> {
            Some(u32::from_le_bytes(data.get(i..i + 4)?.try_into().ok()?))
        };
        Some(Self {
            token: word(0)?,
            code: word(4)?,
            cmd_id: *data.get(8)?,
            in_progress: *data.get(9)? != 0,
        })
    }

    /// Name of the status code, as in the datasheet.
    #[must_use]
    pub fn code_name(&self) -> &'static str {
        match self.code {
            0 => "OK",
            1 => "UNKNOWN_CMD",
            2 => "INVALID_CMD_LENGTH",
            3 => "INVALID_TRANSFER_LENGTH",
            4 => "INVALID_ADDRESS",
            5 => "BAD_ALIGNMENT",
            6 => "INTERLEAVED_WRITE",
            7 => "REBOOTED",
            _ => "UNKNOWN_ERROR",
        }
    }
}

/// How much flash to read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlashSize {
    /// Detect it from address mirroring, like `picotool save -a`.
    #[default]
    Auto,
    /// Exactly this many bytes from [`FLASH_BASE`].
    Bytes(u32),
}

/// Bytes read at each probe address while guessing the flash size.
pub const SIZE_PROBE_LEN: u32 = 2 * FLASH_PAGE;
const SIZE_PROBE_MIN: u32 = 16 * FLASH_PAGE;
const SIZE_PROBE_MAX: u32 = 8 * 1024 * 1024;

/// Offsets from [`FLASH_BASE`] to read [`SIZE_PROBE_LEN`] bytes at, largest
/// first, for [`guess_flash_size`].
pub fn size_probe_offsets() -> impl Iterator<Item = u32> {
    std::iter::successors(Some(SIZE_PROBE_MAX), |s| Some(s / 2))
        .take_while(|&s| s >= SIZE_PROBE_MIN)
}

/// Guesses the flash size from mirroring: a flash of size `n` shows up again
/// at offset `n` in the XIP window. `first` is the data at offset 0, `probes`
/// the data at each of [`size_probe_offsets`]. `None` if the start of the
/// flash is erased (no pattern to look for). Same method as picotool.
#[must_use]
pub fn guess_flash_size(first: &[u8], probes: &[(u32, Vec<u8>)]) -> Option<u32> {
    if first.iter().all(|&b| b == 0xFF) {
        return None;
    }
    for (offset, data) in probes {
        if data.as_slice() != first {
            return Some(offset * 2);
        }
    }
    Some(SIZE_PROBE_MIN)
}

/// Checks a requested dump size.
pub fn validate_size(size: u32) -> Result<u32> {
    if size == 0 || size > FLASH_WINDOW || !size.is_multiple_of(FLASH_PAGE) {
        return Err(Error::InvalidOption(
            "flash size must be a non-zero multiple of 256 bytes, at most 16 MB",
        ));
    }
    Ok(size)
}

/// Splits a dump of `size` bytes into `(address, length)` reads of at most
/// `chunk` bytes.
pub fn read_chunks(size: u32, chunk: u32) -> impl Iterator<Item = (u32, u32)> {
    let chunk = chunk.max(1);
    (0..size.div_ceil(chunk)).map(move |i| {
        let offset = i * chunk;
        (FLASH_BASE + offset, chunk.min(size - offset))
    })
}

/// One sector of a restore: erase it, then program `data` (if any).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectorWrite {
    /// Absolute sector address.
    pub addr: u32,
    /// Bytes to program from `addr`, padded with `0xFF` to whole pages.
    /// `None` when the image is blank (all `0xFF`) there: erasing is enough.
    pub data: Option<Vec<u8>>,
}

/// Splits a full-flash image (starting at [`FLASH_BASE`]) into sector
/// erase + program steps. The last sector is padded with `0xFF`, which is
/// what erased flash reads as, so nothing past the image changes.
pub fn restore_plan(image: &[u8]) -> Result<Vec<SectorWrite>> {
    if image.is_empty() || image.len() > FLASH_WINDOW as usize {
        return Err(Error::InvalidOption(
            "image must be between 1 byte and 16 MB",
        ));
    }
    Ok(image
        .chunks(FLASH_SECTOR as usize)
        .zip((FLASH_BASE..).step_by(FLASH_SECTOR as usize))
        .map(|(chunk, addr)| {
            let data = if chunk.iter().all(|&b| b == 0xFF) {
                None
            } else {
                let mut page_data = chunk.to_vec();
                page_data.resize(
                    chunk.len().div_ceil(FLASH_PAGE as usize) * FLASH_PAGE as usize,
                    0xFF,
                );
                Some(page_data)
            };
            SectorWrite { addr, data }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_packet_layout() {
        let cmd = Command::read(0x1000_0100, 0x1000).unwrap();
        let p = cmd.encode(7);
        assert_eq!(&p[0..4], &[0x0B, 0xD1, 0x1F, 0x43]);
        assert_eq!(&p[4..8], &[7, 0, 0, 0]);
        assert_eq!(p[8], 0x84);
        assert_eq!(p[9], 8);
        assert_eq!(&p[10..12], &[0, 0]);
        assert_eq!(&p[12..16], &[0x00, 0x10, 0, 0]);
        assert_eq!(&p[16..24], &[0x00, 0x01, 0x00, 0x10, 0x00, 0x10, 0, 0]);
        assert!(p[24..].iter().all(|&b| b == 0));
        assert_eq!(
            cmd.steps(),
            [Step::Command, Step::DataIn(0x1000), Step::AckOut]
        );
        assert!(Command::read(FLASH_BASE, 0).is_err());
    }

    #[test]
    fn no_data_commands_ack_in() {
        let exit = Command::exit_xip();
        assert_eq!(exit.encode(1)[8..10], [0x06, 0]);
        assert_eq!(exit.steps(), [Step::Command, Step::AckIn]);

        let excl = Command::exclusive_access(Exclusive::Yes);
        let p = excl.encode(2);
        assert_eq!(p[8..10], [0x01, 1]);
        assert_eq!(p[16], 1);
        assert_eq!(excl.steps(), [Step::Command, Step::AckIn]);
    }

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
    fn restore_plan_pads_and_skips_blank_sectors() {
        let mut image = vec![0xFF; 3 * 4096 + 10];
        image[5] = 0x42;
        image[3 * 4096] = 0x01;
        let plan = restore_plan(&image).unwrap();
        assert_eq!(plan.len(), 4);
        assert_eq!(plan[0].addr, FLASH_BASE);
        assert_eq!(plan[0].data.as_ref().map(Vec::len), Some(4096));
        assert_eq!(plan[1].data, None);
        assert_eq!(plan[2].data, None);
        let last = plan[3].data.as_ref().unwrap();
        assert_eq!(plan[3].addr, FLASH_BASE + 3 * 4096);
        assert_eq!(last.len(), 256);
        assert_eq!(last[0], 0x01);
        assert!(last[10..].iter().all(|&b| b == 0xFF));
        assert!(restore_plan(&[]).is_err());
    }

    #[test]
    fn status_parsing() {
        let mut raw = [0u8; 16];
        raw[0] = 9;
        raw[4] = 4;
        raw[8] = 0x84;
        let s = CommandStatus::parse(&raw).unwrap();
        assert_eq!(s.token, 9);
        assert_eq!(s.code_name(), "INVALID_ADDRESS");
        assert_eq!(s.cmd_id, 0x84);
        assert!(!s.in_progress);
        assert!(CommandStatus::parse(&raw[..8]).is_none());
    }

    /// A fake flash of `size` bytes as the XIP window shows it (mirrored).
    fn mirrored(size: u32, offset: u32) -> Vec<u8> {
        (offset..offset + SIZE_PROBE_LEN)
            .map(|a| ((a % size) % 251) as u8)
            .collect()
    }

    #[test]
    fn size_guess_from_mirroring() {
        let offsets: Vec<u32> = size_probe_offsets().collect();
        assert_eq!(offsets.first(), Some(&(8 << 20)));
        assert_eq!(offsets.last(), Some(&4096));
        for size in [2u32 << 20, 4 << 20, 16 << 20] {
            let probes: Vec<_> = offsets.iter().map(|&o| (o, mirrored(size, o))).collect();
            assert_eq!(guess_flash_size(&mirrored(size, 0), &probes), Some(size));
        }
        let erased = vec![0xFF; SIZE_PROBE_LEN as usize];
        assert_eq!(guess_flash_size(&erased, &[]), None);
    }

    #[test]
    fn chunks_cover_the_flash() {
        let chunks: Vec<_> = read_chunks(10_000, 4096).collect();
        assert_eq!(
            chunks,
            [
                (FLASH_BASE, 4096),
                (FLASH_BASE + 4096, 4096),
                (FLASH_BASE + 8192, 1808)
            ]
        );
        assert!(validate_size(2 << 20).is_ok());
        assert!(validate_size(0).is_err());
        assert!(validate_size(100).is_err());
        assert!(validate_size(32 << 20).is_err());
    }
}
