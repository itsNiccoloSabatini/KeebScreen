// SPDX-License-Identifier: GPL-2.0-or-later

//! PICOBOOT over USB with `nusb`: native (no `libusb`) and `WebUSB` in the
//! browser, same code. Async so it runs in the browser; natively, drive it
//! with any executor (e.g. `pollster::block_on`) on a worker thread.
//!
//! Only the read-side commands of [`super::Command`] can be sent.

pub use nusb::DeviceInfo;
use nusb::descriptors::TransferType;
use nusb::transfer::{
    Buffer, Bulk, ControlIn, ControlOut, ControlType, Direction, In, Out, Recipient,
};
use nusb::{DeviceSelector, Endpoint, Interface};

use super::{
    Command, CommandStatus, Exclusive, FLASH_BASE, FLASH_SECTOR, FlashSize, INTERFACE_CLASS,
    RP2040_BOOTSEL_PID, RPI_VID, SIZE_PROBE_LEN, Step, guess_flash_size, read_chunks, request,
    restore_plan, size_probe_offsets, validate_size,
};
use crate::{Error, Result};

/// Bytes per `READ` command while dumping.
pub const READ_CHUNK: u32 = 16 * 1024;

/// Delay before the board leaves BOOTSEL after a restore.
pub const REBOOT_DELAY_MS: u32 = 500;

/// Stage of [`Picoboot::restore_flash`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestorePhase {
    /// Erasing and programming sectors.
    Writing,
    /// Reading back and comparing with the image.
    Verifying,
}

/// Per-transfer timeout natively. `WebUSB` has no timeouts; nusb ignores it there.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Completes an nusb operation: blocking natively (nusb has no runtime of its
/// own there unless built with `smol`/`tokio`), awaited in the browser.
macro_rules! complete {
    ($op:expr) => {{
        #[cfg(not(target_arch = "wasm32"))]
        let output = nusb::MaybeFuture::wait($op);
        #[cfg(target_arch = "wasm32")]
        let output = $op.await;
        output
    }};
}

fn usb_err(e: impl std::fmt::Display) -> Error {
    Error::Usb(e.to_string())
}

/// Selector for an RP2040 in BOOTSEL mode.
#[must_use]
pub fn bootsel_selector() -> DeviceSelector {
    DeviceSelector::all().with_vid_pid(RPI_VID, RP2040_BOOTSEL_PID)
}

/// RP2040 boards currently in BOOTSEL mode.
#[cfg(not(target_arch = "wasm32"))]
pub fn list_bootsel() -> Result<Vec<DeviceInfo>> {
    use nusb::MaybeFuture as _;
    let selector = bootsel_selector();
    Ok(nusb::list_devices()
        .wait()
        .map_err(usb_err)?
        .filter(|d| d.matches(&selector))
        .collect())
}

/// Asks the browser for an RP2040 in BOOTSEL mode (`WebUSB` chooser). Must be
/// called from a user gesture. `None` if the user cancelled.
#[cfg(target_arch = "wasm32")]
pub async fn request_bootsel() -> Result<Option<DeviceInfo>> {
    let selectors = [bootsel_selector()];
    nusb::request_device(&selectors).await.map_err(usb_err)
}

/// An open PICOBOOT interface.
pub struct Picoboot {
    interface: Interface,
    ep_out: Endpoint<Bulk, Out>,
    ep_in: Endpoint<Bulk, In>,
    token: u32,
}

impl Picoboot {
    /// Opens the device, claims its PICOBOOT interface and resets its state.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(clippy::unused_async, clippy::unused_async_trait_impl)
    )]
    pub async fn open(info: &DeviceInfo) -> Result<Self> {
        let device = complete!(info.open()).map_err(usb_err)?;
        let (number, in_addr, out_addr) = {
            let config = device.active_configuration().map_err(usb_err)?;
            config
                .interface_alt_settings()
                .filter(|alt| alt.class() == INTERFACE_CLASS)
                .find_map(|alt| {
                    let bulk = |dir: Direction| {
                        alt.endpoints()
                            .find(|ep| {
                                ep.transfer_type() == TransferType::Bulk && ep.direction() == dir
                            })
                            .map(|ep| ep.address())
                    };
                    Some((
                        alt.interface_number(),
                        bulk(Direction::In)?,
                        bulk(Direction::Out)?,
                    ))
                })
                .ok_or_else(|| Error::Usb("no PICOBOOT interface on this device".into()))?
        };
        let interface = complete!(device.claim_interface(number)).map_err(usb_err)?;
        let ep_out = interface.endpoint::<Bulk, Out>(out_addr).map_err(usb_err)?;
        let ep_in = interface.endpoint::<Bulk, In>(in_addr).map_err(usb_err)?;
        let mut picoboot = Self {
            interface,
            ep_out,
            ep_in,
            token: 0,
        };
        picoboot.reset().await?;
        Ok(picoboot)
    }

    /// Interface reset: aborts any half-done command, clears stalls.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(clippy::unused_async, clippy::unused_async_trait_impl)
    )]
    async fn reset(&mut self) -> Result<()> {
        let data = ControlOut {
            control_type: ControlType::Vendor,
            recipient: Recipient::Interface,
            request: request::RESET,
            value: 0,
            index: u16::from(self.interface.interface_number()),
            data: &[],
        };
        complete!(self.interface.control_out(data, TIMEOUT)).map_err(usb_err)
    }

    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(clippy::unused_async, clippy::unused_async_trait_impl)
    )]
    async fn status(&self) -> Option<CommandStatus> {
        let data = ControlIn {
            control_type: ControlType::Vendor,
            recipient: Recipient::Interface,
            request: request::COMMAND_STATUS,
            value: 0,
            index: u16::from(self.interface.interface_number()),
            length: request::COMMAND_STATUS_LEN,
        };
        let raw = complete!(self.interface.control_in(data, TIMEOUT));
        CommandStatus::parse(&raw.ok()?)
    }

    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(clippy::unused_async, clippy::unused_async_trait_impl)
    )]
    async fn bulk_out(&mut self, data: &[u8]) -> Result<()> {
        let mut buf = Buffer::new(data.len());
        buf.extend_from_slice(data);
        #[cfg(not(target_arch = "wasm32"))]
        let done = self.ep_out.transfer_blocking(buf, TIMEOUT);
        #[cfg(target_arch = "wasm32")]
        let done = {
            self.ep_out.submit(buf);
            self.ep_out.next_complete().await
        };
        done.status.map_err(usb_err)
    }

    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(clippy::unused_async, clippy::unused_async_trait_impl)
    )]
    async fn bulk_in(&mut self, len: usize) -> Result<Vec<u8>> {
        // IN requests must be a non-zero multiple of the packet size.
        let mps = self.ep_in.max_packet_size().max(1);
        let request = len.max(1).div_ceil(mps) * mps;
        let buf = Buffer::new(request);
        #[cfg(not(target_arch = "wasm32"))]
        let done = self.ep_in.transfer_blocking(buf, TIMEOUT);
        #[cfg(target_arch = "wasm32")]
        let done = {
            self.ep_in.submit(buf);
            self.ep_in.next_complete().await
        };
        done.status.map_err(usb_err)?;
        let mut data = done.buffer.into_vec();
        data.truncate(done.actual_len);
        Ok(data)
    }

    /// Runs a command without OUT data and returns its IN data (empty for
    /// no-data commands).
    pub async fn command(&mut self, cmd: &Command) -> Result<Vec<u8>> {
        self.command_with_data(cmd, &[]).await
    }

    /// Runs one command; `out` is the OUT data phase (`WRITE` only).
    async fn command_with_data(&mut self, cmd: &Command, out: &[u8]) -> Result<Vec<u8>> {
        self.token = self.token.wrapping_add(1);
        let packet = cmd.encode(self.token);
        let mut data = Vec::new();
        for step in cmd.steps() {
            let result = match step {
                Step::Command => self.bulk_out(&packet).await,
                Step::AckOut => self.bulk_out(&[]).await,
                Step::DataIn(len) => self.bulk_in(len).await.and_then(|d| {
                    if d.len() == len {
                        data = d;
                        Ok(())
                    } else {
                        Err(Error::Usb(format!(
                            "short read: {} of {len} bytes",
                            d.len()
                        )))
                    }
                }),
                Step::DataOut(len) if len == out.len() => self.bulk_out(out).await,
                Step::DataOut(len) => Err(Error::Usb(format!(
                    "data phase needs {len} bytes, got {}",
                    out.len()
                ))),
                Step::AckIn => self.bulk_in(0).await.map(|_| ()),
            };
            if let Err(e) = result {
                let status = self.status().await;
                let _ = self.reset().await;
                let detail = status.map_or_else(String::new, |s| {
                    format!(", device status {}", s.code_name())
                });
                return Err(Error::Usb(format!(
                    "PICOBOOT command 0x{:02X} failed: {e}{detail}",
                    cmd.id()
                )));
            }
        }
        Ok(data)
    }

    /// Reads `len` bytes at absolute address `addr`.
    pub async fn read(&mut self, addr: u32, len: u32) -> Result<Vec<u8>> {
        self.command(&Command::read(addr, len)?).await
    }

    /// Reads the whole flash. `progress(done, total)` is called after every
    /// chunk. Sends only `EXCLUSIVE_ACCESS`, `EXIT_XIP` and `READ`.
    pub async fn dump_flash(
        &mut self,
        size: FlashSize,
        mut progress: impl FnMut(u32, u32),
    ) -> Result<Vec<u8>> {
        self.prepare().await?;
        let size = match size {
            FlashSize::Bytes(n) => validate_size(n)?,
            FlashSize::Auto => self.guess_size().await?.ok_or_else(|| {
                Error::Usb("the flash looks erased: pick a size instead of Auto".into())
            })?,
        };
        let mut out = Vec::with_capacity(size as usize);
        let mut done = 0;
        progress(done, size);
        for (addr, len) in read_chunks(size, READ_CHUNK) {
            out.extend(self.read(addr, len).await?);
            done += len;
            progress(done, size);
        }
        Ok(out)
    }

    /// Blocks mass-storage writes and leaves XIP so the boot ROM can access
    /// the flash directly.
    async fn prepare(&mut self) -> Result<()> {
        self.command(&Command::exclusive_access(Exclusive::Yes))
            .await?;
        self.command(&Command::exit_xip()).await?;
        Ok(())
    }

    /// Flash size from address mirroring; `None` if the flash start is erased.
    async fn guess_size(&mut self) -> Result<Option<u32>> {
        let first = self.read(FLASH_BASE, SIZE_PROBE_LEN).await?;
        let mut probes = Vec::new();
        for offset in size_probe_offsets() {
            probes.push((
                offset,
                self.read(FLASH_BASE + offset, SIZE_PROBE_LEN).await?,
            ));
        }
        Ok(guess_flash_size(&first, &probes))
    }

    /// **Writes** `image` to the flash from [`FLASH_BASE`]: erases every
    /// sector the image covers, programs it, then reads everything back and
    /// compares. Flash past the end of the image is left untouched. Fails
    /// before erasing anything if the image is larger than the flash.
    pub async fn restore_flash(
        &mut self,
        image: &[u8],
        mut progress: impl FnMut(RestorePhase, u32, u32),
    ) -> Result<()> {
        let plan = restore_plan(image)?;
        let total =
            u32::try_from(image.len()).map_err(|_| Error::InvalidOption("image too large"))?;
        self.prepare().await?;
        if let Some(size) = self.guess_size().await?
            && total > size
        {
            return Err(Error::Usb(format!(
                "the image ({total} bytes) is larger than this board's flash ({size} bytes)"
            )));
        }

        progress(RestorePhase::Writing, 0, total);
        for sector in &plan {
            self.command(&Command::flash_erase(sector.addr, FLASH_SECTOR)?)
                .await?;
            if let Some(data) = &sector.data {
                let len = u32::try_from(data.len())
                    .map_err(|_| Error::InvalidOption("sector too large"))?;
                self.command_with_data(&Command::write(sector.addr, len)?, data)
                    .await?;
            }
            let done = (sector.addr - FLASH_BASE + FLASH_SECTOR).min(total);
            progress(RestorePhase::Writing, done, total);
        }

        progress(RestorePhase::Verifying, 0, total);
        for (addr, len) in read_chunks(total, READ_CHUNK) {
            let start = (addr - FLASH_BASE) as usize;
            let expected = &image[start..start + len as usize];
            let actual = self.read(addr, len).await?;
            if let Some(i) = actual.iter().zip(expected).position(|(a, e)| a != e) {
                return Err(Error::Usb(format!(
                    "verify failed at offset {:#x}: wrote {:#04x}, read {:#04x}",
                    start + i,
                    expected[i],
                    actual[i]
                )));
            }
            progress(RestorePhase::Verifying, addr - FLASH_BASE + len, total);
        }
        Ok(())
    }

    /// Leaves BOOTSEL and starts the flashed firmware after `delay_ms`.
    pub async fn reboot(&mut self, delay_ms: u32) -> Result<()> {
        self.command(&Command::reboot(delay_ms)).await.map(|_| ())
    }
}
