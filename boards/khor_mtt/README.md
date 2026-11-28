# KHOR x MTT Macropad

Board profile for the first KeebDisplay reference device. It is linked into
`firmware/vial-qmk/keyboards/khor_mtt` with `just link`.

> No source code or keyboard definition for this board is public. Everything
> here is reconstructed from the hardware and from the user's own firmware
> backup. Values marked **TODO** are unknown and must not be guessed.

## What we know

| Item               | Value                                     | Status                                       |
| ------------------ | ----------------------------------------- | -------------------------------------------- |
| Keys               | 12 × MX, hotswap                          | known                                        |
| Firmware           | Vial (QMK)                                | known                                        |
| Controller         | "ARM-based", Pro Micro form factor, USB-C | known                                        |
| MCU                | probably RP2040 (Pro Micro RP2040 clone)  | **TODO: verify** (`just info` in BOOTSEL)    |
| Display            | small OLED, probably SSD1306 over I2C     | **TODO: verify** (photo of the module / PCB) |
| Resolution         | unknown — 128×32? 64×32? 72×40?           | **TODO: verify**                             |
| USB VID/PID        | unknown                                   | **TODO** (`lsusb`)                           |
| Matrix / pinout    | unknown                                   | **TODO** (PCB photos, continuity)            |
| I2C pins / address | unknown (SSD1306 is usually 0x3C)         | **TODO**                                     |

## Plan

1. `just info` and `just backup` with the board in BOOTSEL mode.
2. `just render <width>` for a few candidate widths to locate the Khor logo in
   the dump, then `just extract <offset> <len> <width>` to save it to
   `assets/private/` (never committed — it is a trademark).
3. Reconstruct `keyboard.json`, `config.h`, `vial.json` and a `vial` keymap
   here, then build with `just fw`.

## Files

Nothing but this README yet. Expected later:

```text
khor_mtt/
├─ keyboard.json      # TODO: MCU, matrix pins, USB IDs, layout
├─ config.h           # TODO: OLED/I2C settings
└─ keymaps/vial/
   ├─ keymap.c
   ├─ rules.mk        # VIA_ENABLE / VIAL_ENABLE, KeebDisplay module
   ├─ config.h        # VIAL_KEYBOARD_UID, unlock combo
   └─ vial.json
```
