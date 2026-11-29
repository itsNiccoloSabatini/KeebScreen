// SPDX-License-Identifier: GPL-2.0-or-later

//! RP2040 BOOTSEL bootloader (PICOBOOT), read side.
//!
//! In BOOTSEL mode the RP2040 boot ROM exposes a vendor USB interface with
//! one bulk OUT and one bulk IN endpoint (RP2040 datasheet, section 2.8.5).
//! Every command is a 32-byte packet on OUT, an optional data phase, then a
//! zero-length "ack" packet in the opposite direction.
//!
//! Reading needs `EXCLUSIVE_ACCESS` (blocks mass-storage writes meanwhile),
//! `EXIT_XIP` (lets the boot ROM issue plain flash reads) and `READ`; this
//! module and [`usb`] only encode those. Everything that changes the flash
//! (`FLASH_ERASE`, `WRITE`, `REBOOT`) lives in [`write`] and, for USB, in
//! `restore` behind the separate `picoboot-write` feature, so the read path
//! has no way to build a write command. `EXEC` and `VECTORIZE_FLASH` are not
//! encoded anywhere.
//!
//! Everything here is pure (no I/O) so it is tested without hardware; the
//! USB driver lives in [`usb`] (feature `picoboot`).

#[cfg(feature = "picoboot-write")]
pub mod restore;
#[cfg(feature = "picoboot")]
pub mod usb;
pub mod write;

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
    pub const READ: u8 = 0x84;
    pub const EXIT_XIP: u8 = 0x06;
}

/// `EXCLUSIVE_ACCESS` argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exclusive {
    /// No restriction on the mass-storage interface.
    No = 0,
    /// Mass-storage writes fail (the drive stays visible and readable).
    Yes = 1,
}

/// A PICOBOOT command. Constructors here are read-side only; the write-side
/// ones are in [`write`].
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
