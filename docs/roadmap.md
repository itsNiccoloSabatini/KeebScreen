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

- `keebscreen` QMK community module (`firmware/modules/keebscreen/`):
  answers the [display protocol](protocol.md), stores frames, draws them.
- Upload of images and animations from the CLI (`keebscreen`) and the GUI.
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
| `display`                    | KeebScreen display protocol ([spec](protocol.md))               | `GET_INFO`; uploads TODO                   |
| `device`                     | `Capabilities` probed from a device, drives which sections show | sans-IO probe                              |
| `convert`, `ssd1306`, `dump` | images → 1-bit frames, SSD1306 pages, dump analysis             | implemented                                |
| `export`                     | PNG previews and QMK C headers                                  | implemented                                |
| `picoboot`                   | RP2040 BOOTSEL flash reading (read commands only)               | nusb: native and WebUSB                    |

The CLI and the GUI (`keebscreen-gui`: egui, native via `hidapi` and in the
browser via wasm + WebHID) are thin layers over the core: the GUI only moves
reports and draws, it never re-implements conversion, decoding or protocol
parsing.
