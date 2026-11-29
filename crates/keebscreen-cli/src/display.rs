// SPDX-License-Identifier: GPL-2.0-or-later

//! `keebscreen display`: talk to the `keebscreen` firmware module over raw
//! HID. Everything stays in the keyboard's RAM: a reboot brings back the
//! keymap's default image.

use std::io::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use keebscreen_core::display::DisplayInfo;
use keebscreen_core::display::client::DisplayClient;
use keebscreen_core::transport::HidInterfaceInfo;
use keebscreen_core::transport::native::{HidapiTransport, api, list_raw_hid};
use keebscreen_core::{ConvertOptions, Error, convert_image};

use crate::convert::{DitherArg, ResizeArg};

#[derive(Subcommand)]
pub enum DisplayCommand {
    /// Show what the display module reports (read-only).
    Info(DeviceArgs),
    /// Convert an image to the display's size and show it (RAM only).
    Send(SendArgs),
    /// Go back to the keymap's default image.
    Reset(DeviceArgs),
}

#[derive(Args)]
pub struct DeviceArgs {
    /// HID path of the raw HID interface (default: the first keyboard whose
    /// display module answers). Paths are listed by `display info`.
    #[arg(long)]
    device: Option<String>,
}

#[derive(Args)]
pub struct SendArgs {
    /// Input image (PNG, JPEG, GIF, BMP).
    input: PathBuf,
    #[arg(short, long, value_enum, default_value = "fs")]
    dither: DitherArg,
    #[arg(short, long, value_enum, default_value = "fit")]
    resize: ResizeArg,
    /// Luminance cut-off 0–255.
    #[arg(short, long, default_value_t = 128)]
    threshold: u8,
    /// Swap lit and unlit pixels.
    #[arg(short, long)]
    invert: bool,
    #[command(flatten)]
    device: DeviceArgs,
}

pub fn run(cmd: DisplayCommand) -> Result<()> {
    match cmd {
        DisplayCommand::Info(args) => {
            let (iface, _, info) = connect(&args)?;
            print_info(&iface, &info);
            Ok(())
        }
        DisplayCommand::Send(args) => send(&args),
        DisplayCommand::Reset(args) => {
            let (iface, mut client, _) = connect(&args)?;
            client.reset()?;
            println!("{}: back to the default image", name(&iface));
            Ok(())
        }
    }
}

fn send(args: &SendArgs) -> Result<()> {
    let image =
        image::open(&args.input).with_context(|| format!("reading {}", args.input.display()))?;
    let (iface, mut client, info) = connect(&args.device)?;
    info.check_supported()?;
    let opts = ConvertOptions {
        dither: args.dither.into(),
        resize: args.resize.into(),
        threshold: args.threshold,
        invert: args.invert,
        ..ConvertOptions::new(u32::from(info.width), u32::from(info.height))
    };
    let frame = convert_image(&image, &opts)?;
    client.send_frame(&info, &frame, |done, total| {
        print!("\rsending {done}/{total}");
        let _ = std::io::stdout().flush();
    })?;
    println!(
        "\r{}: showing {} ({}×{}, RAM only)",
        name(&iface),
        args.input.display(),
        info.width,
        info.height
    );
    Ok(())
}

fn name(iface: &HidInterfaceInfo) -> String {
    iface
        .product
        .clone()
        .unwrap_or_else(|| format!("{:04x}:{:04x}", iface.vendor_id, iface.product_id))
}

/// Opens the requested interface, or the first one whose module answers.
fn connect(
    args: &DeviceArgs,
) -> Result<(
    HidInterfaceInfo,
    DisplayClient<HidapiTransport>,
    DisplayInfo,
)> {
    let mut api = api()?;
    let ifaces = list_raw_hid(&mut api)?;
    if ifaces.is_empty() {
        bail!("no QMK raw HID interface found (usage page 0xFF60, usage 0x61)");
    }
    let candidates: Vec<_> = match &args.device {
        Some(path) => ifaces.into_iter().filter(|i| &i.path == path).collect(),
        None => ifaces,
    };
    if candidates.is_empty() {
        bail!("no raw HID interface at that path");
    }
    let mut last_err = None;
    for iface in candidates {
        let attempt = HidapiTransport::open(&api, &iface).and_then(|t| {
            let mut client = DisplayClient::new(t);
            client.info().map(|info| (client, info))
        });
        match attempt {
            Ok((client, info)) => return Ok((iface, client, info)),
            Err(e) => last_err = Some((name(&iface), e)),
        }
    }
    match last_err {
        Some((dev, Error::DisplayNotInstalled)) => Err(anyhow!(
            "{dev}: the KeebScreen firmware module is not installed (see firmware/modules/keebscreen)"
        )),
        Some((dev, e)) => Err(anyhow!("{dev}: {e}")),
        None => bail!("no keyboard answered"),
    }
}

fn print_info(iface: &HidInterfaceInfo, info: &DisplayInfo) {
    let (maj, min, patch) = info.module_version;
    println!("device      {} ({})", name(iface), iface.path);
    println!(
        "module      KeebScreen v{maj}.{min}.{patch}, protocol {}.{}",
        info.proto_major, info.proto_minor
    );
    println!(
        "display     {}×{}, rotation {}, pixel format 0x{:02X}",
        info.width, info.height, info.rotation, info.pixel_format
    );
    println!(
        "slots       {} × {} bytes, max chunk {}",
        info.slot_count, info.slot_size, info.max_chunk
    );
    println!(
        "storage     {}",
        if info.has_persistent_storage() {
            "persistent"
        } else {
            "RAM only (lost on reboot)"
        }
    );
    let mode = match info.mode {
        0 => "FIRMWARE (default image)".to_owned(),
        1 => "OFF".to_owned(),
        2 => format!("SLOT {}", info.active_slot),
        m => format!("0x{m:02X}"),
    };
    println!("mode        {mode}");
    if let Err(e) = info.check_supported() {
        println!("warning     {e}");
    }
}
