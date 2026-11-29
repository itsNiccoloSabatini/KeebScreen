// SPDX-License-Identifier: GPL-2.0-or-later

//! `keebscreen keymap`: read the keymap of a Vial keyboard over raw HID.
//! Read-only: nothing on the keyboard changes.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use keebscreen_core::device::probe_blocking;
use keebscreen_core::display::client;
use keebscreen_core::transport::HidInterfaceInfo;
use keebscreen_core::transport::native::{HidapiTransport, api, list_raw_hid};
use keebscreen_core::via::keymap::{KeymapRead, KeymapSnapshot};

use crate::display::name;

#[derive(Subcommand)]
pub enum KeymapCommand {
    /// Print the keymap as one grid per layer (matrix rows × columns).
    Show(ShowArgs),
    /// Save the keymap as JSON (QMK names and raw keycodes per layer).
    Export(ExportArgs),
}

#[derive(Args)]
pub struct DeviceArgs {
    /// HID path of the raw HID interface (default: the first Vial keyboard).
    #[arg(long)]
    device: Option<String>,
}

#[derive(Args)]
pub struct ShowArgs {
    /// Only this layer.
    #[arg(short, long)]
    layer: Option<u8>,
    #[command(flatten)]
    device: DeviceArgs,
}

#[derive(Args)]
pub struct ExportArgs {
    /// Output file.
    output: PathBuf,
    #[command(flatten)]
    device: DeviceArgs,
}

pub fn run(cmd: KeymapCommand) -> Result<()> {
    match cmd {
        KeymapCommand::Show(args) => {
            let (iface, snap) = read(&args.device)?;
            if let Some(l) = args.layer
                && l >= snap.keymap.layers
            {
                bail!("layer {l} doesn't exist ({} layers)", snap.keymap.layers);
            }
            println!(
                "{} — {} layers, matrix {}×{}",
                snap.definition.name.as_deref().unwrap_or(&name(&iface)),
                snap.keymap.layers,
                snap.keymap.rows,
                snap.keymap.cols
            );
            for layer in 0..snap.keymap.layers {
                if args.layer.is_none_or(|l| l == layer) {
                    println!();
                    print!("{}", grid(&snap, layer));
                }
            }
            Ok(())
        }
        KeymapCommand::Export(args) => {
            let (iface, snap) = read(&args.device)?;
            let json = format!("{:#}\n", snap.to_json());
            std::fs::write(&args.output, json)
                .with_context(|| format!("writing {}", args.output.display()))?;
            println!(
                "{}: {} layers saved to {}",
                name(&iface),
                snap.keymap.layers,
                args.output.display()
            );
            Ok(())
        }
    }
}

/// One layer as a text grid, columns padded to their widest name.
fn grid(snap: &KeymapSnapshot, layer: u8) -> String {
    let k = &snap.keymap;
    let cells: Vec<Vec<String>> = (0..k.rows)
        .map(|r| (0..k.cols).map(|c| k.key(layer, r, c).name).collect())
        .collect();
    let widths: Vec<usize> = (0..usize::from(k.cols))
        .map(|c| cells.iter().map(|row| row[c].len()).max().unwrap_or(0))
        .collect();
    let mut out = format!("Layer {layer}\n");
    for row in &cells {
        let line: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, w)| format!("{cell:<w$}"))
            .collect();
        out.push_str("  ");
        out.push_str(line.join("  ").trim_end());
        out.push('\n');
    }
    out
}

/// Opens the requested interface, or the first Vial keyboard, and reads it.
fn read(args: &DeviceArgs) -> Result<(HidInterfaceInfo, KeymapSnapshot)> {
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
        let attempt = HidapiTransport::open(&api, &iface).and_then(|mut t| {
            let caps = probe_blocking(&mut t, Duration::from_millis(300))?;
            if !caps.has_keymap() {
                return Ok(None);
            }
            let mut op = KeymapRead::vial();
            client::run(&mut t, &mut op, client::DEFAULT_TIMEOUT, |_, _| {})?;
            op.snapshot().map(Some)
        });
        match attempt {
            Ok(Some(snap)) => return Ok((iface, snap)),
            Ok(None) => {
                last_err.get_or_insert_with(|| {
                    anyhow!(
                        "{}: no Vial answer (plain VIA keyboards don't carry their layout)",
                        name(&iface)
                    )
                });
            }
            Err(e) => last_err = Some(anyhow!("{}: {e}", name(&iface))),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("no keyboard answered")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use keebscreen_core::via::definition::Definition;
    use keebscreen_core::via::keymap::Keymap;

    #[test]
    fn grid_pads_columns() {
        let json =
            r#"{"matrix":{"rows":2,"cols":2},"layouts":{"keymap":[["0,0","0,1"],["1,0","1,1"]]}}"#;
        let buffer: Vec<u8> = [0x0004u16, 0x5221, 0x0001, 0x412C]
            .iter()
            .flat_map(|c| c.to_be_bytes())
            .collect();
        let snap = KeymapSnapshot {
            definition: Definition::from_json(json).unwrap(),
            keymap: Keymap::from_buffer(1, 2, 2, &buffer).unwrap(),
            layout_options: 0,
            unlock: None,
        };
        assert_eq!(
            grid(&snap, 0),
            "Layer 0\n  KC_A     MO(1)\n  KC_TRNS  LT(1, KC_SPC)\n"
        );
    }
}
