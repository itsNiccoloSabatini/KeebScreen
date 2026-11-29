// SPDX-License-Identifier: GPL-2.0-or-later

//! `keebscreen display`: talk to the `keebscreen` firmware module over raw
//! HID. `send` alone is a preview in the keyboard's RAM; only `send --save`,
//! `boot`, `layer` and `erase` write the keyboard's flash.

use std::io::{BufRead as _, Write as _};
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use keebscreen_core::display::client::DisplayClient;
use keebscreen_core::display::{Boot, DisplayInfo, WriteReport};
use keebscreen_core::transport::HidInterfaceInfo;
use keebscreen_core::transport::native::{HidapiTransport, api, list_raw_hid};
use keebscreen_core::{ConvertOptions, Error, convert_image};

use crate::convert::{DitherArg, ResizeArg};

#[derive(Subcommand)]
pub enum DisplayCommand {
    /// Show what the display module reports (read-only).
    Info(DeviceArgs),
    /// Convert an image to the display's size and show it (a preview in RAM;
    /// `--save` also stores it in flash as the base layer image, shown at
    /// startup).
    Send(SendArgs),
    /// Go back to the keymap's default image (until the next power-up).
    Reset(DeviceArgs),
    /// Choose the base layer image, also shown at startup: a saved slot,
    /// `default` (the keymap's image) or `off`. Layer 0, and every layer
    /// without an image of its own, shows it. Writes the keyboard's flash.
    Boot(BootArgs),
    /// Erase every saved image; the keyboard starts with its default image
    /// again. Writes the keyboard's flash.
    Erase(EraseArgs),
    /// Show a saved slot while a layer (1–15) is the highest active one,
    /// counting the default layer set with DF(n); `none`: that layer shows
    /// the base image (layer 0 always does: see `display boot`). Writes the
    /// keyboard's flash; firmware without storage keeps it in RAM until
    /// power-off.
    Layer(LayerArgs),
}

#[derive(Args)]
pub struct LayerArgs {
    /// Layer number (1–15).
    layer: u8,
    /// A saved slot number, or `none`.
    #[arg(value_parser = parse_layer_slot)]
    slot: LayerSlot,
    #[command(flatten)]
    device: DeviceArgs,
}

#[derive(Clone, Copy)]
pub struct LayerSlot(Option<u8>);

fn parse_layer_slot(s: &str) -> Result<LayerSlot, String> {
    match s {
        "none" => Ok(LayerSlot(None)),
        n => n
            .parse()
            .map(|n| LayerSlot(Some(n)))
            .map_err(|_| format!("expected a slot number or `none`, got `{n}`")),
    }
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
    /// Also store the image in the keyboard's flash as the base layer image
    /// (shown at startup).
    #[arg(long)]
    save: bool,
    /// Slot to use (0 to slot count − 1, see `display info`).
    #[arg(long, default_value_t = 0)]
    slot: u8,
    /// With `--save`: store the image but keep the current base image.
    #[arg(long, requires = "save")]
    keep_boot: bool,
    #[command(flatten)]
    device: DeviceArgs,
}

#[derive(Args)]
pub struct BootArgs {
    /// A saved slot number, `default` or `off`.
    #[arg(value_parser = parse_boot)]
    target: Boot,
    #[command(flatten)]
    device: DeviceArgs,
}

#[derive(Args)]
pub struct EraseArgs {
    /// Don't ask for confirmation (for scripts).
    #[arg(short, long)]
    yes: bool,
    #[command(flatten)]
    device: DeviceArgs,
}

fn parse_boot(s: &str) -> Result<Boot, String> {
    match s {
        "default" => Ok(Boot::Default),
        "off" => Ok(Boot::Off),
        n => n
            .parse()
            .map(Boot::Slot)
            .map_err(|_| format!("expected a slot number, `default` or `off`, got `{n}`")),
    }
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
        DisplayCommand::Boot(args) => {
            let (iface, mut client, info) = connect(&args.device)?;
            let report = client.set_boot(&info, args.target)?;
            println!(
                "{}: base layer image (also at startup): {}{}",
                name(&iface),
                args.target,
                describe_write(report)
            );
            Ok(())
        }
        DisplayCommand::Erase(args) => erase(&args),
        DisplayCommand::Layer(args) => {
            if args.layer == 0 {
                bail!(
                    "layer 0 always shows the base image: choose it with `keebscreen display boot`"
                );
            }
            let (iface, mut client, info) = connect(&args.device)?;
            let persist = info.has_persistent_storage();
            let report = client.set_layer(&info, args.layer, args.slot.0, persist)?;
            let what = match args.slot.0 {
                Some(s) => format!("slot {s}"),
                None => "the base image".to_owned(),
            };
            let saved = if persist {
                describe_write(report)
            } else {
                " (RAM only: no storage on this firmware)".to_owned()
            };
            println!("{}: layer {}: {what}{saved}", name(&iface), args.layer);
            Ok(())
        }
    }
}

fn erase(args: &EraseArgs) -> Result<()> {
    let (iface, mut client, info) = connect(&args.device)?;
    let (used, _) = info.storage_usage();
    if !args.yes {
        print!(
            "Erase {} saved image(s) ({used} bytes) from {}? The keyboard will start with its default image. [y/N] ",
            info.stored_slots.count_ones(),
            name(&iface)
        );
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            println!("Nothing erased.");
            return Ok(());
        }
    }
    let report = client.erase_storage(&info)?;
    println!(
        "{}: saved images erased{}",
        name(&iface),
        describe_write(report)
    );
    Ok(())
}

fn describe_write(report: WriteReport) -> String {
    if report.written {
        format!(" (flash written, keyboard busy {} ms)", report.ms)
    } else {
        " (already so: nothing written)".to_owned()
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
    let progress = |done, total| {
        print!("\rsending {done}/{total}");
        let _ = std::io::stdout().flush();
    };
    let what = format!(
        "{}: showing {} ({}×{}) from slot {}",
        name(&iface),
        args.input.display(),
        info.width,
        info.height,
        args.slot
    );
    if args.save {
        let report = client.save_frame(&info, &frame, args.slot, !args.keep_boot, progress)?;
        let boot = if args.keep_boot {
            ""
        } else {
            ", base layer image"
        };
        println!("\r{what}, saved{boot}{}", describe_write(report));
    } else {
        client.send_frame(&info, &frame, args.slot, progress)?;
        println!("\r{what} (preview: until reset or power-off)");
    }
    Ok(())
}

pub(crate) fn name(iface: &HidInterfaceInfo) -> String {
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

fn client_layer_map(
    iface: &HidInterfaceInfo,
    info: &DisplayInfo,
) -> keebscreen_core::Result<keebscreen_core::display::LayerMap> {
    let api = api()?;
    let mut client = DisplayClient::new(HidapiTransport::open(&api, iface)?);
    client.layer_map(info)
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
    if info.has_persistent_storage() {
        let (used, total) = info.storage_usage();
        let stored: Vec<String> = (0..info.slot_count)
            .filter(|&s| info.is_stored(s))
            .map(|s| s.to_string())
            .collect();
        println!(
            "storage     flash, {used}/{total} bytes used, saved slots: {}",
            if stored.is_empty() {
                "none".to_owned()
            } else {
                stored.join(", ")
            }
        );
        println!("base image  {} (layer 0, also at startup)", info.boot());
        if info.last_write_ms > 0 {
            println!("last write  {} ms (keyboard busy)", info.last_write_ms);
        }
    } else {
        println!("storage     RAM only (lost on reboot)");
    }
    if info.has_layer_map() {
        match client_layer_map(iface, info) {
            Ok(map) => {
                let entries: Vec<String> = map
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(l, s)| s.map(|s| format!("{l}→{s}")))
                    .collect();
                println!(
                    "layers      active {}, images: {}",
                    map.active_layer,
                    if entries.is_empty() {
                        "none".to_owned()
                    } else {
                        entries.join(", ")
                    }
                );
            }
            Err(e) => println!("layers      can't read the layer map: {e}"),
        }
    }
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
