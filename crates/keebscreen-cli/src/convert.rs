// SPDX-License-Identifier: GPL-2.0-or-later

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};
use keebscreen_core::{
    ConvertOptions, Dither, Resize, Rotation, convert_image, encode_ssd1306_pages,
};

use crate::parse_rotation;

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum DitherArg {
    /// Floyd–Steinberg error diffusion.
    Fs,
    /// Atkinson error diffusion.
    Atkinson,
    /// Plain threshold.
    Threshold,
}

impl From<DitherArg> for Dither {
    fn from(d: DitherArg) -> Self {
        match d {
            DitherArg::Fs => Dither::FloydSteinberg,
            DitherArg::Atkinson => Dither::Atkinson,
            DitherArg::Threshold => Dither::Threshold,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum ResizeArg {
    /// Keep aspect ratio, letterbox.
    Fit,
    /// Keep aspect ratio, crop.
    Fill,
    /// Ignore aspect ratio.
    Stretch,
}

impl From<ResizeArg> for Resize {
    fn from(r: ResizeArg) -> Self {
        match r {
            ResizeArg::Fit => Resize::Fit,
            ResizeArg::Fill => Resize::Fill,
            ResizeArg::Stretch => Resize::Stretch,
        }
    }
}

#[derive(Args)]
pub struct ConvertArgs {
    /// Input image (PNG, JPEG, GIF, BMP).
    input: PathBuf,
    /// Display width in pixels.
    #[arg(short = 'W', long)]
    width: u32,
    /// Display height in pixels.
    #[arg(short = 'H', long)]
    height: u32,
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
    /// Clockwise rotation applied after conversion: 0, 90, 180 or 270
    /// (`--width`/`--height` are the size before rotating).
    #[arg(long, default_value = "0", value_parser = parse_rotation)]
    rotate: Rotation,
    /// Write an upscaled PNG preview here.
    #[arg(short, long)]
    preview: Option<PathBuf>,
    /// Upscaling factor of the preview.
    #[arg(short, long, default_value_t = 4)]
    scale: u32,
    /// Write the frame as raw SSD1306 page data here.
    #[arg(short, long)]
    bin: Option<PathBuf>,
}

pub fn run(args: &ConvertArgs) -> Result<()> {
    if args.preview.is_none() && args.bin.is_none() {
        bail!("nothing to do: pass --preview <png> and/or --bin <file>");
    }
    let image =
        image::open(&args.input).with_context(|| format!("reading {}", args.input.display()))?;
    let opts = ConvertOptions {
        dither: args.dither.into(),
        resize: args.resize.into(),
        threshold: args.threshold,
        invert: args.invert,
        ..ConvertOptions::new(args.width, args.height)
    };
    let frame = convert_image(&image, &opts)?.rotated(args.rotate);

    if let Some(path) = &args.preview {
        frame
            .to_luma_image(args.scale)
            .save(path)
            .with_context(|| format!("writing {}", path.display()))?;
        println!("preview: {}", path.display());
    }
    if let Some(path) = &args.bin {
        let bytes = encode_ssd1306_pages(&frame);
        fs::write(path, &bytes).with_context(|| format!("writing {}", path.display()))?;
        println!("ssd1306: {} ({} bytes)", path.display(), bytes.len());
    }
    println!(
        "frame {}x{}, {} of {} pixels lit",
        frame.width(),
        frame.height(),
        frame.lit_count(),
        frame.pixels().len()
    );
    Ok(())
}
