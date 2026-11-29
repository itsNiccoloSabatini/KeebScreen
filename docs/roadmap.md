# Roadmap

KeebScreen grows in phases into an **all-in-one app** for QMK/Vial keyboards:
display management first, then keymap configuration as an alternative to the
Vial GUI. The architecture is laid out for all phases from the start.

## Principle: capability detection

The app probes the connected keyboard and shows only the sections it
supports:

| Device answers                        | Section shown |
| ------------------------------------- | ------------- |
| VIA / Vial protocol                   | Keymap        |
| `keebscreen` firmware module GET_INFO | Display       |

A plain Vial keyboard **without a display** is a fully supported device: it
gets the Keymap section and nothing else. A device that answers neither is
listed but not configurable.

Devices are always found by the raw HID **usage page `0xFF60` / usage
`0x61`**, never by VID/PID or interface number: many boards use the
placeholder ID `feed:0001`.

## Phases

### 1. Display

- `keebscreen` QMK firmware module (`firmware/modules/keebscreen/`):
  answers the [display protocol](protocol.md), stores frames, draws them.
- **1a — done, tested on the device:** live preview in RAM. `GET_INFO`,
  chunked upload with CRCs, show and reset to the keymap's default image;
  `keebscreen display info|send|reset`, the GUI's Display section and
  "Send to display" in Image, native and WebHID.
- **1b — implemented, hardware test pending:** startup image saved in a
  dedicated flash region (header + 8 slots with CRCs, power-loss safe),
  `READ_CHUNK` for thumbnails, `ERASE_STORAGE`; `display send --save`,
  `display boot`, `display erase`, GUI save/slots/restore default.
- **1c — next:** animations. Per-layer images and dynamic text come with
  phase 2.
- Reference board: [`boards/khor_mtt`](../boards/khor_mtt/README.md). First
  step: a parity firmware equivalent to the stock one, to validate the
  pinout before adding anything.

### 2. Keymap reading

- VIA/Vial protocol over raw HID: protocol version, Vial definition
  (xz-compressed JSON), layer count, keymap.
- Also feeds the display: per-layer images, key labels.
- Note: vial-qmk still uses **VIA protocol 9**; upstream QMK is at 12+.

### 3. Keymap editing

- Keycodes and layers.

### 4. Advanced

- Macros, tap dance, combos, key overrides, encoders.

## Code layout

`keebscreen-core` holds everything protocol-related, independent of the UI:

| Module                       | Role                                                            | State                                      |
| ---------------------------- | --------------------------------------------------------------- | ------------------------------------------ |
| `transport`                  | raw HID: select by usage page/usage, 32-byte reports            | hidapi backend (native); WebHID in the GUI |
| `via`                        | VIA/Vial protocol                                               | read-only probes; the rest is phase 2      |
| `display`                    | KeebScreen display protocol ([spec](protocol.md))               | preview, save, startup, read back; sans-IO |
| `device`                     | `Capabilities` probed from a device, drives which sections show | sans-IO probe                              |
| `convert`, `ssd1306`, `dump` | images → 1-bit frames, SSD1306 pages, dump analysis             | implemented                                |
| `export`                     | PNG previews and QMK C headers                                  | implemented                                |
| `picoboot`, `backups`        | RP2040 BOOTSEL flash dump and restore, dated backup store       | nusb: native and WebUSB                    |

The CLI and the GUI (`keebscreen-gui`: egui, native via `hidapi` and in the
browser via wasm + WebHID) are thin layers over the core: the GUI only moves
reports and draws, it never re-implements conversion, decoding or protocol
parsing.
