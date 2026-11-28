// SPDX-License-Identifier: GPL-2.0-or-later

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use keebscreen_core::Rotation;
use keebscreen_core::dump::{RenderOptions, region_frame, render_dump, slice_region};

use crate::{parse_offset, parse_rotation};

#[derive(Subcommand)]
pub enum DumpCommand {
    /// Render a binary as SSD1306 page data, split into PNGs with an offset ruler.
    Render(RenderArgs),
    /// Save a region of a binary (raw .bin + enlarged PNG preview).
    Extract(ExtractArgs),
}

#[derive(Args)]
pub struct RenderArgs {
    /// Firmware dump (e.g. from `picotool save`).
    file: PathBuf,
    /// Display width in pixels (bytes per page).
    #[arg(short, long)]
    width: u32,
    /// Integer upscaling factor.
    #[arg(short, long, default_value_t = 1)]
    scale: u32,
    /// Clockwise rotation: 0, 90, 180 or 270.
    #[arg(short, long, default_value = "0", value_parser = parse_rotation)]
    rotate: Rotation,
    /// Start at this byte offset (shifts the column alignment).
    #[arg(long, default_value = "0", value_parser = parse_offset)]
    start: usize,
    /// Only render this many bytes.
    #[arg(long, value_parser = parse_offset)]
    len: Option<usize>,
    /// Offset label every N pages.
    #[arg(long, default_value_t = 8)]
    label_every: u32,
    /// Split into a new PNG past this many pixels along the page axis.
    #[arg(long, default_value_t = 4096)]
    max_height: u32,
    /// Output directory [default: <file dir>/<file stem>.w<width>/].
    #[arg(short, long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
pub struct ExtractArgs {
    /// Firmware dump.
    file: PathBuf,
    /// Start offset in bytes (decimal or 0x-hex).
    #[arg(long, value_parser = parse_offset)]
    offset: usize,
    /// Length in bytes (decimal or 0x-hex).
    #[arg(long, value_parser = parse_offset)]
    len: usize,
    /// Display width in pixels (bytes per page).
    #[arg(short, long)]
    width: u32,
    /// Upscaling factor of the preview PNG.
    #[arg(short, long, default_value_t = 8)]
    scale: u32,
    /// Output directory (git-ignored by default).
    #[arg(short, long, default_value = "assets/private")]
    out: PathBuf,
    /// Base name of the output files [default: <stem>_<offset>_w<width>].
    #[arg(short, long)]
    name: Option<String>,
}

pub fn run(cmd: DumpCommand) -> Result<()> {
    match cmd {
        DumpCommand::Render(args) => render(args),
        DumpCommand::Extract(args) => extract(args),
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).with_context(|| format!("reading {}", path.display()))
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "dump".into(), |s| s.to_string_lossy().into_owned())
}

fn render(args: RenderArgs) -> Result<()> {
    let data = read(&args.file)?;
    let len = args.len.unwrap_or(data.len().saturating_sub(args.start));
    let bytes = slice_region(&data, args.start, len)?;
    if bytes.is_empty() {
        bail!("nothing to render: selected range is empty");
    }

    let opts = RenderOptions {
        scale: args.scale,
        rotation: args.rotate,
        label_every: args.label_every,
        max_extent: args.max_height,
        base_offset: args.start,
        ..RenderOptions::new(args.width)
    };
    let parts = render_dump(bytes, &opts)?;

    let out = args.out.unwrap_or_else(|| {
        let dir = args.file.parent().unwrap_or(Path::new("."));
        dir.join(format!("{}.w{}", stem(&args.file), args.width))
    });
    fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;

    for (i, part) in parts.iter().enumerate() {
        let path = out.join(format!(
            "part-{i:03}_{:#08x}-{:#08x}.png",
            part.start, part.end
        ));
        part.image
            .save(&path)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    println!(
        "rendered {} bytes ({:#x}..{:#x}) at width {} into {} PNG(s) in {}",
        bytes.len(),
        args.start,
        args.start + bytes.len(),
        args.width,
        parts.len(),
        out.display()
    );
    Ok(())
}

fn extract(args: ExtractArgs) -> Result<()> {
    let data = read(&args.file)?;
    let region = slice_region(&data, args.offset, args.len)?;
    let frame = region_frame(region, args.width)?;

    let name = args
        .name
        .unwrap_or_else(|| format!("{}_{:#x}_w{}", stem(&args.file), args.offset, args.width));
    fs::create_dir_all(&args.out).with_context(|| format!("creating {}", args.out.display()))?;

    let bin = args.out.join(format!("{name}.bin"));
    fs::write(&bin, region).with_context(|| format!("writing {}", bin.display()))?;
    let png = args.out.join(format!("{name}.png"));
    frame
        .to_luma_image(args.scale)
        .save(&png)
        .with_context(|| format!("writing {}", png.display()))?;

    println!("wrote {} and {}", bin.display(), png.display());
    println!("frame: {}x{}", frame.width(), frame.height());
    if !args.len.is_multiple_of(args.width as usize) {
        println!(
            "note: length {} is not a multiple of width {}; last page zero-padded",
            args.len, args.width
        );
    }
    Ok(())
}
