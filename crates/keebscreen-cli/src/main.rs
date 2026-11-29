// SPDX-License-Identifier: GPL-2.0-or-later

mod convert;
mod display;
mod dump;
mod keymap;

use clap::{Parser, Subcommand};

/// Configure the display on your QMK/Vial keyboard at runtime.
#[derive(Parser)]
#[command(name = "keebscreen", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Convert an image into a 1-bit frame (PNG preview and/or SSD1306 .bin).
    Convert(convert::ConvertArgs),
    /// Show images on the keyboard's display (needs the KeebScreen firmware module).
    #[command(subcommand)]
    Display(display::DisplayCommand),
    /// Read the keymap of a Vial keyboard (read-only).
    #[command(subcommand)]
    Keymap(keymap::KeymapCommand),
    /// Analyse firmware dumps to find and recover bitmaps.
    #[command(subcommand)]
    Dump(dump::DumpCommand),
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Convert(args) => convert::run(&args),
        Command::Display(cmd) => display::run(cmd),
        Command::Dump(cmd) => dump::run(cmd),
        Command::Keymap(cmd) => keymap::run(cmd),
    }
}

/// Parses a byte offset or length: decimal or `0x`-prefixed hex, `_` allowed.
pub(crate) fn parse_offset(s: &str) -> Result<usize, String> {
    let clean = s.replace('_', "");
    let parsed = match clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        Some(hex) => usize::from_str_radix(hex, 16),
        None => clean.parse(),
    };
    parsed.map_err(|e| format!("invalid number '{s}': {e}"))
}

pub(crate) fn parse_rotation(s: &str) -> Result<keebscreen_core::Rotation, String> {
    let degrees: u32 = s.parse().map_err(|_| format!("invalid rotation '{s}'"))?;
    keebscreen_core::Rotation::from_degrees(degrees).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn offsets() {
        assert_eq!(parse_offset("1234"), Ok(1234));
        assert_eq!(parse_offset("0x1A2b"), Ok(0x1a2b));
        assert_eq!(parse_offset("0x10_0000"), Ok(0x10_0000));
        assert!(parse_offset("0xZZ").is_err());
        assert!(parse_offset("-1").is_err());
    }

    #[test]
    fn rotations() {
        assert!(parse_rotation("90").is_ok());
        assert!(parse_rotation("45").is_err());
    }
}
