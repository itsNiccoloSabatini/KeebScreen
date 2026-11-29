# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0-alpha.1] — Unreleased

First development snapshot.

### Added

- **Phase 2 — keymap reading and an image per layer**:
  - core `via`: read-only VIA 9 / Vial 6 operations (sans-IO, tested
    against a fake vial-qmk keyboard): Vial definition (xz + JSON, KLE
    layout with kle-serial's legend rules, layout options as vial-gui
    reads them), layer count, keymap buffer, unlock status, matrix state;
    keycode names from a table generated from the vial-qmk submodule
    (`tools/gen_keycodes.py`, QMK keycodes 0.0.7), composite keycodes
    (`MO`/`TG`/`TO`/`LT`/`LM`/`OSL`/`TT`/`DF`/`PDF`, mod-tap, modifiers,
    one-shot mods, tap dance) decoded, hex for unknown ones; JSON export;
    the device probe reads the layer count;
  - firmware module 0.3.0, protocol 0.3: `GET_LAYER_MAP`/`SET_LAYER_MAP`,
    layer map record in page 1 of the storage header sector (regions
    written by 0.2 keep working), the slot of the highest active layer
    (counting `DF(n)`) shown when it changes; layer 0 and layers without a
    slot show the base image, which is the startup choice (one setting);
    capability bit 2; C tests for layer changes, a `DF(2)` default layer,
    corrupted or foreign maps and power cuts while writing the map;
  - core `display`: layer map exchanges and client calls, still drives
    0.2 modules;
  - CLI: `keymap show [--layer N]`, `keymap export <file>`,
    `display layer <layer> <slot|none>`, layer map in `display info`;
  - GUI: Keymap section (real layout, layer tabs, labels, tooltip with
    QMK name and value, key tester, active layer, "Read-only" banner),
    Display with one "Base layer image (also shown at startup)" setting
    and an image per layer for the layers the keyboard has, with
    thumbnails, native and WebHID;
  - `docs/hardware-tests.md`: manual test checklist per phase.
- **Display, phase 1b — startup image saved in flash** (protocol 0.2,
  module 0.2.0):
  - firmware: dedicated storage region set by the board
    (`KEEBSCREEN_STORAGE_OFFSET`/`SIZE`; `khor_mtt`: `0x1F0000`, 36 KiB,
    below Vial's wear-leveling area, checked at build and run time); header
    plus one sector per slot, each record with CRC-32, data written before its
    record, invalid or foreign records ignored; `COMMIT`/`SET_MODE` persist
    flags, `READ_CHUNK`, `ERASE_STORAGE`; writes only on explicit request,
    skipped when the content is identical, duration reported; flash access
    with pico-sdk's RAM-resident routines and interrupts off, as QMK's
    wear-leveling driver; host tests with a fake flash (`just fw-test`),
    including power cuts at every point of a write;
  - core: save, startup choice, erase and read back in `display::exchange`
    and `display::client`, longer timeouts for flash writes, tests against
    the fake firmware with transport faults, lost answers and unplugging;
  - CLI: `display send --save [--slot N] [--keep-boot]`,
    `display boot <slot|default|off>`, `display erase [--yes]`, storage in
    `display info`;
  - GUI: Send (preview) and Save as startup image, saved slots with
    thumbnails read from the keyboard and the startup slot highlighted,
    Use at startup, Restore default at startup and Erase (with
    confirmation); storage badge in Devices.
- **Display, phase 1a — live preview in RAM** (nothing is written to flash):
  - firmware module `keebscreen` 0.1.0 (`firmware/modules/keebscreen/`) for
    vial-qmk: `GET_INFO`, `WRITE_CHUNK` (CRC-16), `COMMIT` (CRC-32, show),
    `SET_MODE` (FIRMWARE = reset to the keymap's default image, OFF, SLOT),
    one RAM slot; coexists with VIA/Vial on VIA value ID `0x4B`; included in
    the `khor_mtt` `vial` keymap;
  - core: request builders, sans-IO `display::exchange` with retries (shared
    by hidapi and WebHID), blocking `display::client`, CRC module, tests
    against a fake firmware;
  - CLI: `keebscreen display info|send|reset`;
  - GUI: `KeebScreen vX.Y.Z` badge in Devices, Display section (preview,
    Send to display, Reset to default) and "Send to display" in Image,
    native and in the browser.

- **CLI** (`keebscreen`):
  - `dump render`: render a firmware dump as SSD1306 pages (PNG strips with
    an offset ruler), to find bitmaps in your own backup;
  - `dump extract`: save a region of a dump as `.bin` plus a PNG preview;
  - `convert`: turn an image into a 1-bit frame (PNG preview and/or raw
    SSD1306 `.bin`) with fit/fill/stretch resizing, Floyd–Steinberg,
    Atkinson or threshold dithering, inversion and rotation.
- **GUI** (`keebscreen-gui`, egui, native and web via trunk):
  - Devices: raw HID discovery by usage page `0xFF60` / usage `0x61`
    (hidapi natively, WebHID in the browser) with VIA, Vial and KeebScreen
    badges from read-only probes; flash dump of RP2040 boards in BOOTSEL
    mode (native and WebUSB), opened straight in the firmware explorer;
    on the desktop, dumps are kept as dated backups
    (`backups/YYYY-MM-DD/HH-MM-SS_*.bin`) that can be restored to the board
    after a confirmation that checks the boot2 CRC32 and warns when the
    backup's serial is another board's; identical sectors are skipped and
    rewritten ones read back;
  - Image: open or drag & drop, resize, dithering, inversion, rotation, live
    pixel-perfect OLED preview with zoom and grid, export to `.bin`, `.png`
    and QMK C header;
  - Firmware explorer: virtualized page view of flash dumps (2 MB and up)
    with selectable width, offset ruler, hover offsets, mouse selection,
    hexdump and extraction;
  - Keymap section shown as not yet available;
  - light and dark theme.
- **Core** (`keebscreen-core`): 1-bit frame model with rotation, SSD1306
  page encoding/decoding, image conversion and dithering, dump rendering,
  PNG and C header export; raw HID transport with an optional hidapi
  backend; read-only probes (VIA protocol version, Vial keyboard ID, display
  `GET_INFO`) and capability detection; PICOBOOT client for the RP2040
  boot ROM (flash size detection, read; full-image restore with boot2 CRC32
  check, identical-sector skipping, per-sector read-back and reboot, in a
  separate module behind the `picoboot-write` feature) over nusb natively and WebUSB in the
  browser; dated backup store.
- **Reverse-engineering tools** (`tools/re/`): find `pin_t` arrays and
  literal references, decompress the Vial definition and decode keymaps in
  RP2040 firmware dumps.
- **Board `khor_mtt`** (KHOR x MTT Macropad): pinout, display and Vial
  configuration recovered by static analysis, and a parity firmware
  equivalent to the stock one (`just fw`), with the stock logo kept out of
  git (`just logo`).
- **Protocol**: draft v0.1 of the KeebScreen raw HID display protocol
  (`docs/protocol.md`) and the project [roadmap](docs/roadmap.md).
- Dev environment: devenv, `just` recipes (`check`, `fw`, `backup`,
  `restore`, …), git hooks and lints.

### Changed

- Devices: the serial label is hidden when empty, "no answer" badges say
  how long the keyboard had to answer, the layer count is shown.
- The restore confirmation (and the docs) say that a full backup also
  brings back the saved images and the Vial keymap of that moment.
- Core: one `transport::Operation` trait and runner for display exchanges
  and VIA reads; the GUI runs every device job through it.

- Project renamed from KeebDisplay to **KeebScreen**.
- Whole repository licensed under **GPL-2.0-or-later** (previously
  MIT/Apache-2.0 for the Rust crates).

[0.1.0-alpha.1]: https://github.com/itsNiccoloSabatini/KeebScreen/commits/main
