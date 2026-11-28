# KeebScreen

> Configure the display on your QMK/Vial keyboard at runtime — upload images,
> animations and text over USB, no reflashing needed.

KeebScreen talks to the keyboard over **raw HID**, the same USB channel used
by VIA and Vial. Its messages ride on the VIA "custom value" commands under a
dedicated channel, so **Vial keeps working** for keymaps and macros while
KeebScreen manages the screen.

## Status

🚧 **Early work in progress.** Nothing talks to a keyboard yet. What exists today:

- firmware-dump analysis (`keebscreen dump render|extract`) to find and recover
  the original bitmap from *your own* firmware backup;
- the core 1-bit frame model, SSD1306 page encoding and image dithering
  (`keebscreen convert`: Floyd–Steinberg, Atkinson or threshold);
- a draft of the [raw HID protocol](docs/protocol.md).

Scope for v1: monochrome 1-bit displays only (SSD1306, SH1106) on QMK/Vial.
No color LCDs, no ZMK/KMK.

## Architecture

KeebScreen has two halves:

1. **Firmware module** `keebscreen` (`firmware/modules/keebscreen/`, C) — a
   generic QMK/Vial community module you add to any keymap whose board has an
   SSD1306-like OLED. It answers the protocol, stores uploaded frames and
   draws them.
2. **Host tool** (`crates/`, Rust)
   - `keebscreen-core` — frames, SSD1306 format, dithering, protocol;
   - `keebscreen-cli` — the `keebscreen` binary;
   - `keebscreen-gui` — *planned*: egui app, native (`hidapi`) and in the
     browser (wasm + WebHID).

Everything tied to a specific device lives in `boards/<name>/`; the core, the
protocol and the firmware module stay generic.

```text
crates/            Rust host tool (core + CLI)
firmware/modules/  QMK community module `keebscreen` (GPL)
firmware/vial-qmk/ upstream vial-qmk, git submodule (untouched)
boards/<name>/     per-device QMK profiles, symlinked into vial-qmk/keyboards
docs/              protocol specification and notes
```

## Reference device

The first target is the **KHOR x MTT Macropad** (12 keys, small OLED, Vial,
probably an RP2040 Pro Micro). See [`boards/khor_mtt/`](boards/khor_mtt/README.md)
for what is known and what still needs verifying.

## Getting started

Requires Nix with [devenv](https://devenv.sh) and direnv.

```sh
direnv allow            # or: devenv shell
just test               # run the Rust tests
just submodules         # fetch vial-qmk's nested submodules (slow, only for firmware builds)
```

Recover the image shown by your keyboard's stock firmware:

```sh
just backup             # board in BOOTSEL mode -> backups/<timestamp>.bin
just render backups/<file>.bin 128   # PNGs of the dump as 128-px-wide SSD1306 pages
just extract backups/<file>.bin 0x1a2b0 512 128   # save a region into assets/private/
```

Convert an image for a 128×32 display:

```sh
keebscreen convert logo.png -W 128 -H 32 --dither atkinson --preview out.png --bin out.bin
```

`backups/` and `assets/private/` are git-ignored: logos found in vendor
firmware are usually trademarks and must not be committed or redistributed.

### udev

To access the keyboard without root, add a rule for its USB IDs to your system
configuration (NixOS: `services.udev.extraRules`), e.g.

```text
KERNEL=="hidraw*", ATTRS{idVendor}=="XXXX", ATTRS{idProduct}=="YYYY", MODE="0660", TAG+="uaccess"
```

## License

The project uses two licenses, split by directory:

- **Rust crates** (`crates/`) are dual-licensed under
  [MIT](LICENSE-MIT) **or** [Apache-2.0](LICENSE-APACHE), at your option.
  The host tool is independent of QMK and can be reused freely, including in
  the browser build.
- **Firmware module** (`firmware/modules/keebscreen/`) is licensed
  **GPL-2.0-or-later** ([LICENSE](firmware/modules/keebscreen/LICENSE)), because it is
  compiled into and derived from QMK, which is GPL.

Board profiles in `boards/` are QMK keyboard definitions and are likewise
GPL-2.0-or-later. `firmware/vial-qmk` is a submodule under its own licenses.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the Rust crates shall be dual-licensed as above,
without any additional terms or conditions.
