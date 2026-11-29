# KeebScreen

> One app for your QMK/Vial keyboard: upload images and animations to its
> display at runtime, and (later) configure its keymap, without reflashing.

KeebScreen talks to the keyboard over **raw HID**, the same USB channel used
by VIA and Vial. Display messages ride on the VIA "custom value" commands
under a dedicated channel, so **Vial keeps working** alongside it.

The app grows in phases — display, keymap reading, keymap editing, advanced
features — and only shows what the connected keyboard supports: a Vial board
without a screen gets the keymap section, a board with the `keebscreen`
firmware module gets the display section. See the [roadmap](docs/roadmap.md).

## Status

🚧 **Early work in progress** (`0.1.0-alpha.1`). The app can detect
keyboards, show images on the display of a keyboard running the
`keebscreen` firmware module (as a live preview, saved in its flash as the
base image shown at startup and on layer 0, or one per layer), read the keymap of Vial keyboards, and
back up and restore the flash of RP2040 boards; it doesn't change keymaps
yet. What exists today:

- the `keebscreen` **firmware module** (phases 1a–2): live preview over raw
  HID next to Vial, startup images saved in a dedicated flash region, an
  image per layer, `keebscreen display info|send [--save]|reset|boot|layer|erase`;
- **keymap reading** (read-only, VIA 9 / Vial 6): the keyboard's own
  definition and layout, every layer, QMK keycode names, a live key tester;
  `keebscreen keymap show|export` and the GUI Keymap section;
- a desktop and web **GUI** (`keebscreen-gui`): device detection with
  VIA/Vial/KeebScreen badges, image conversion with a live OLED preview,
  "Send to display", a Display section with saved-image slots and layer
  images, a read-only Keymap section (native and WebHID), and a firmware
  explorer for flash dumps;
- firmware-dump analysis (`keebscreen dump render|extract`) to find and recover
  the original bitmap from *your own* firmware backup; the GUI can also read
  the dump itself from an RP2040 in BOOTSEL mode;
- the core 1-bit frame model, SSD1306 page encoding and image dithering
  (`keebscreen convert`: Floyd–Steinberg, Atkinson or threshold);
- read-only capability probes (VIA protocol version, Vial keyboard ID,
  KeebScreen `GET_INFO`) and the draft [raw HID protocol](docs/protocol.md);
- a firmware for the reference board equivalent to the stock one, plus the
  KeebScreen module.

Scope for v1: monochrome 1-bit displays only (SSD1306, SH1106) on QMK/Vial.
No color LCDs, no ZMK/KMK.

## Architecture

KeebScreen has two halves:

1. **Firmware module** `keebscreen` (`firmware/modules/keebscreen/`, C) — a
   generic vial-qmk module you add to any keymap whose board has an
   SSD1306-like OLED. It answers the protocol, stores uploaded frames and
   draws them. See its [README](firmware/modules/keebscreen/README.md).
2. **Host tool** (`crates/`, Rust)
   - `keebscreen-core` — frames, SSD1306 format, dithering, raw HID
     transport, VIA/Vial and display protocols, capability detection;
   - `keebscreen-cli` — the `keebscreen` binary;
   - `keebscreen-gui` — egui app, native (`hidapi`) and in the browser
     (wasm + WebHID); UI only, all logic comes from the core.

Everything tied to a specific device lives in `boards/<name>/`; the core, the
protocol and the firmware module stay generic.

```text
crates/            Rust host tool (core, CLI, GUI)
firmware/modules/  QMK/Vial firmware module `keebscreen`
firmware/vial-qmk/ upstream vial-qmk, git submodule (untouched)
boards/<name>/     per-device QMK profiles, symlinked into vial-qmk/keyboards
docs/              roadmap, protocol specification and notes
```

## Reference device

The first target is the **KHOR x MTT Macropad** (12 keys, 128×32 OLED, Vial,
RP2040 Pro Micro). See [`boards/khor_mtt/`](boards/khor_mtt/README.md)
for what is known and what still needs verifying.

## GUI

<!-- TODO: replace with real screenshots -->
> 📷 *Screenshots coming soon: Devices, Image, Firmware explorer.*

| Section           | What it does                                                                                                                                                                                                   |
| ----------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Devices           | lists raw HID interfaces (usage page `0xFF60` / usage `0x61`) and probes them read-only: `VIA v9`, `Vial v6`, `KeebScreen: not installed`                                                                      |
| Bootloader        | in Devices: dumps the flash of an RP2040 in BOOTSEL mode into dated backups, opens them in the explorer, restores one with read-back check                                                                     |
| Image             | open or drop a PNG/JPG/GIF, pick size, resize mode, dithering, inversion and rotation, export `.bin`, `.png` or a QMK C header; **Send to display** when a keyboard with the module is connected               |
| Firmware explorer | browse a flash dump as SSD1306 pages at any width, select a region with the mouse, see its hexdump, extract `.bin` + `.png`                                                                                    |
| Display           | enabled when a keyboard's `keebscreen` module answers: preview of the Image frame, **Send** (RAM), **Save as startup image** (flash), saved slots with thumbnails, restore default / erase, an image per layer |
| Keymap            | enabled for VIA + Vial keyboards, read-only: the real layout from the keyboard's definition, a tab per layer (the active one marked), labels with the QMK name and value on hover, key tester                  |

```sh
just gui                # native app (Linux, Windows, macOS)
just web                # web app on http://127.0.0.1:8080 (trunk; WebHID needs Chrome/Edge)
just web-build          # static build in crates/keebscreen-gui/dist/
```

On NixOS the dev shell sets `LD_LIBRARY_PATH` for Wayland/X11, Vulkan and
the host GPU driver. In the browser, WebHID only works on `localhost` or
HTTPS, and serial numbers are not exposed, so the Vial serial check is
native-only.

To read a board's firmware from the app, put it in BOOTSEL mode (usually:
hold the BOOTSEL button while plugging in USB), press **Refresh** in Devices
(in the browser: **Connect BOOTSEL…**, WebUSB) and **Dump flash**.

On the desktop every dump is also saved as
`backups/YYYY-MM-DD/HH-MM-SS_rp2040_<serial>.bin` (the repo's git-ignored
`backups/` with `just gui`; override with `KEEBSCREEN_BACKUPS`). The
**Backups** list shows those and any other `.bin` in that folder, such as the
original full backup. **Restore…** first checks that the file is an RP2040
image (boot2 CRC32) and warns if the serial in its name is not the connected
board's; after confirmation it compares each sector the image covers, skips
those already identical, erases, writes and reads back the others, then
restarts the board. The write code is a separate module behind the
`picoboot-write` feature, so the read path cannot erase anything. Restoring
a full dump also brings back, as they were at that time, the keymap saved
with VIA/Vial and the images, startup choice and layer images saved with
KeebScreen. On
Linux the user needs access to `2e8a:0003`, e.g.

```text
SUBSYSTEM=="usb", ATTRS{idVendor}=="2e8a", ATTRS{idProduct}=="0003", TAG+="uaccess"
```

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

Build the parity firmware for the reference board (details in
[`boards/khor_mtt`](boards/khor_mtt/README.md)):

```sh
just logo               # optional: stock logo from assets/private/ (git-ignored header)
just fw                 # -> firmware/vial-qmk/khor_mtt_vial.uf2
just restore backups/<file>.bin   # prints the commands to restore a full backup
```

Show an image on a keyboard running the `keebscreen` module. `send` alone
is a preview in RAM (`reset` or a power cycle brings back the default
image); `--save` stores it in the keyboard's flash and shows it at every
power-up:

```sh
keebscreen display info
keebscreen display send logo.png --dither atkinson         # preview
keebscreen display send logo.png --save --slot 1           # base image (also at startup)
keebscreen display boot default                            # keymap image as base again
keebscreen display layer 1 2                               # slot 2 while layer 1 is active
keebscreen display erase                                   # asks first; --yes for scripts
```

Read the keymap of a Vial keyboard (read-only):

```sh
keebscreen keymap show            # one grid per layer; --layer N for one
keebscreen keymap export km.json  # QMK names and raw keycodes
```

Manual tests on the device are tracked in
[docs/hardware-tests.md](docs/hardware-tests.md).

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

KeebScreen is licensed under the **GNU General Public License, version 2 or
(at your option) any later version** (`GPL-2.0-or-later`); see
[LICENSE](LICENSE). This covers the whole repository: the Rust crates, the
firmware module, the board profiles and the helper scripts.

Why one GPL license for everything:

- **Consistency with QMK and Vial.** The firmware module and the board
  profiles are compiled into QMK, which is GPL-2.0-or-later, so they must be
  GPL anyway. Using the same license for the host tool keeps the project
  simple to reason about.
- **Compatibility with vial-gui.** Vial's GUI is GPL; a GPL host tool can
  reuse or port its code (keycode tables, protocol handling) when the app
  grows into keymap editing.

`firmware/vial-qmk` is a git submodule under its own licenses.
