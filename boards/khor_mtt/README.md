# KHOR x MTT Macropad

Board profile for the first KeebScreen reference device. It is linked into
`firmware/vial-qmk/keyboards/khor_mtt` with `just link`.

> No source code or keyboard definition for this board is public. Everything
> here comes from the hardware and from **static analysis of the user's own
> flash backup** (`backups/khor_fw_full.bin`, base address `0x10000000`).
> Values marked **TODO** are still unknown and must not be guessed.

## Hardware (verified on the device)

| Item           | Value                                                                 |
| -------------- | --------------------------------------------------------------------- |
| USB            | `feed:0001`, "Khor" / "MoreThanChristmas", serial `vial:f64c2b3c`     |
| Firmware       | Vial (QMK), VIA protocol over raw HID                                 |
| MCU            | RP2040 B2, 2 MB flash, purple Pro Micro RP2040                        |
| USB interfaces | 0 boot keyboard, 1 raw HID (EP IN 0x82 / OUT 0x03, 32 B), 2 shared EP |
| Display        | 0.91" OLED, 128×32, SSD1306, I2C (GND/VCC/SCL/SDA), Corne-style mount |
| Keys / diodes  | 12 MX hotswap in 3 rows × 4 columns, 12 diodes                        |
| Button         | BOOTSEL: hold it while plugging in USB to enter the bootloader        |

## Firmware analysis results

Pro Micro names follow QMK's `promicro_to_rp2040_ce` converter
(`platforms/chibios/converters/promicro_to_rp2040_ce/_pin_defs.h`): QMK/AVR
name, then the Arduino-style silkscreen label.

### Matrix — verified, high confidence

| Signal | GPIO | Pro Micro   |
| ------ | ---- | ----------- |
| Row 0  | GP7  | E6 / pin 7  |
| Row 1  | GP6  | D7 / pin 6  |
| Row 2  | GP5  | C6 / pin 5  |
| Col 0  | GP27 | F6 / A1     |
| Col 1  | GP26 | F7 / A0     |
| Col 2  | GP22 | B1 / pin 15 |
| Col 3  | GP20 | B3 / pin 14 |

`DIODE_DIRECTION COL2ROW`.

Evidence:

- `0x9988`: `col_pins[4] = {27, 26, 22, 20}`, `0x9998`: `row_pins[3] = {7, 6, 5}`
  (`pin_t` is a `uint32` GPIO number).
- `0x10002698` is `matrix_read_cols_on_row()`: it loads `row_pins[row]` (literal
  `0x10009998`), drives it as output low (`SIO GPIO_OE_SET`, `GPIO_OUT_CLR`),
  then loops 4 times over `col_pins` (literal `0x10009988`) reading
  `SIO GPIO_IN`, counting a key as pressed when the bit is **low**; finally the
  row goes back to input pull-up (pad `0x4A`). Rows strobed, columns read:
  COL2ROW.
- `0x10002668` (matrix pin init) sets 7, 6, 5, 27, 26, 22, 20 to input pull-up.

### Display — verified, high confidence

| Item       | Value                                        |
| ---------- | -------------------------------------------- |
| Controller | I2C1 (`0x40048000`), ChibiOS driver `I2CD1`  |
| SDA        | GP2 — D1 / pin 2                             |
| SCL        | GP3 — D0 / pin 3                             |
| Address    | `0x3C`                                       |
| Rotation   | `OLED_ROTATION_180`                          |
| Content    | only the logo: `oled_write_raw_P(logo, 512)` |

Evidence:

- `0x10006144` is QMK's `i2c_init()`: it releases GP2/GP3 as plain inputs
  (`GPIO2_CTRL`/`GPIO3_CTRL` = SIO, pads `0x42`), waits 10 ms, then sets both
  to **funcsel 3 (I2C)** with pads `0x5B`. GP2/GP3 with funcsel 3 can only be
  I2C1 SDA/SCL.
- ChibiOS initialises both `I2CD0` (`0x20002F98`) and `I2CD1` (`0x20002F60`), but
  only `I2CD1` is referenced outside the driver (QMK `i2c_transmit` at
  `0x10006198`, `i2c_write_register` at `0x100061FC`).
- Both OLED call sites (`0x10003982`, `0x100039A2`) pass address `0x78` = `0x3C << 1`.
- `oled_init_user()` at `0x100004F4` is `return 2;` (`OLED_ROTATION_180`); the
  init code picks the `A0 C0` segment/COM sequence at `0x9B70` instead of
  the default `A1 C8` at `0x9B75` because of bit 1.
- Init sequences at `0x9B7E` (`AE D5 80 A8 1F 40 8D 14 20 00`) and `0x9B89`
  (`DA 02 81 FF D9 F1 DB 20 A4 A6 2E AF`) are QMK's stock 128×32 setup.
- `oled_task_user()` at `0x100004F8` calls `oled_write_raw_P(0x10009712, 512)` and
  returns `false`.

### Vial — verified, high confidence

- Definition: xz stream at `0x99A4`, 220 bytes (`vial_get_size` returns `0xDC`),
  216 bytes of JSON once decompressed: name "MTT Macropad", manufacturer
  "KHOR", matrix 3 rows × 4 cols, plain 3×4 grid layout (`"r,c"` keys, no
  KLE offsets).
- The JSON declares `vendorId 0x6F6A`, `productId 0x5344`, which do **not**
  match the USB descriptor (`feed:0001`). Vial finds devices by the
  `vial:f64c2b3c` serial, so the mismatch is harmless.
- `VIAL_KEYBOARD_UID = {0x97, 0xF3, 0xEF, 0x50, 0x43, 0xF2, 0xBC, 0xFE}`, Vial
  protocol 6 (`vial_get_keyboard_id` at `0x10003060`, built from immediates).
- **`VIAL_INSECURE`**: `get_unlock_status` and `unlock_poll` contain no unlock
  combo or `matrix_is_on()` calls, so there is no unlock combo and the board
  is always unlocked.

### Keymap — verified

- Static `keymaps[1][3][4]` at `0x96FA`–`0x9711` (only layer 0; the accessor at
  `0x1000050C` returns `KC_TRNS` for any other layer).
- `DYNAMIC_KEYMAP_LAYER_COUNT = 4`: `dynamic_keymap_reset()` at `0x100048E8`
  loops layers < 4, rows < 3, cols < 4.

Layer 0 (layers 1–3 start as `KC_TRNS`):

| ·     | col 0  | col 1  | col 2   | col 3     |
| ----- | ------ | ------ | ------- | --------- |
| row 0 | `KC_1` | `KC_2` | `KC_3`  | `KC_4`    |
| row 1 | `KC_5` | `KC_6` | `KC_7`  | `KC_8`    |
| row 2 | `KC_9` | `KC_0` | `KC_UP` | `KC_DOWN` |

### Other

- Firmware image ends at `0xB2FF`.
- EEPROM: RP2040 wear-leveling, backing store at `0x101FE000` (referenced at
  `0x10002EF8`), i.e. the last 8 KiB of flash. The log at `0x1FF008` holds the
  changes made with Vial since flashing. Logical size presumably the default
  4 KiB — **inferred**.
- No encoder, RGB or audio code found (consistent with the hardware).

## Logo

The original logo is a Khor trademark and is **not** in this repository.
Recover it from your own backup:

```sh
just extract backups/khor_fw_full.bin 0x9712 512 128
# -> assets/private/khor_fw_full_0x9712_w128.{bin,png}
```

It is 512 bytes of SSD1306 page data (128×32) at offset `0x9712`, right
after the keymap and right before the HID system/consumer usage tables.

## Still unverified

| Item                                      | How to check on the device                                      |
| ----------------------------------------- | --------------------------------------------------------------- |
| Physical position of each matrix key      | GUI → Keymap → Key tester: press each key                       |
| Pro Micro silkscreen labels on this clone | photo, or continuity from row/col traces to the pins            |
| Logical EEPROM size                       | not needed if we keep the QMK defaults                          |
| Keymap currently stored in EEPROM         | `keebscreen keymap show` (read-only)                            |

## Reproducing the analysis

```sh
python3 tools/re/fwscan.py xz backups/khor_fw_full.bin backups/vial_definition.json
python3 tools/re/fwscan.py pins backups/khor_fw_full.bin
python3 tools/re/fwscan.py refs backups/khor_fw_full.bin 0x10009988 0x10009998
python3 tools/re/keymap.py backups/khor_fw_full.bin --offset 0x96fa --layers 1 --rows 3 --cols 4
arm-none-eabi-objdump -D -b binary -marm -Mforce-thumb --adjust-vma=0x10000000 \
  backups/khor_fw_full.bin > backups/khor_fw.dis
```

## Parity firmware

A from-scratch QMK/Vial definition meant to behave like the stock firmware,
to validate the pinout before KeebScreen adds anything of its own.

```sh
just submodules   # once, slow
just logo         # optional: logo from your backup -> keymaps/vial/logo_private.h
just fw           # -> firmware/vial-qmk/khor_mtt_vial.uf2
```

Without `logo_private.h` the display shows a "KeebScreen" placeholder drawn
with QMK's font. The header is git-ignored: the stock logo is a trademark.

### Differences from the stock firmware

| Item                | Stock                            | Parity firmware                                                     |
| ------------------- | -------------------------------- | ------------------------------------------------------------------- |
| `VIAL_KEYBOARD_UID` | `97 F3 EF 50 43 F2 BC FE`        | new, generated: `A8 17 64 EC 40 E2 CB 70`                           |
| Vial JSON VID/PID   | `0x6F6A` / `0x5344` (mismatched) | `0xFEED` / `0x0001`, same as the USB descriptor                     |
| Vial features       | TODO: not analysed               | vial-qmk defaults (QMK settings, tap dance, combos, key overrides…) |
| Logo                | built in                         | only if `logo_private.h` exists, otherwise placeholder              |
| KeebScreen module   | —                                | display preview over raw HID, startup images in flash, see below    |

Same as stock: USB `feed:0001` (existing udev rules keep working), USB
strings "Khor" / "MoreThanChristmas" (the Vial definition keeps the name
"MTT Macropad"), Vial serial `vial:f64c2b3c`, Vial protocol 6,
`VIAL_INSECURE`, matrix and diode direction, layer 0 keymap, 4 dynamic
layers, OLED on I2C1 GP2/GP3 at `0x3C`, rotation 180°, 8 KiB wear-leveling
EEPROM at `0x101FE000`.

Flashing **erases the keymap saved with Vial**: VIA's EEPROM magic is
derived from the build date, so a new build resets the EEPROM to the
defaults above. The old keymap is still in your full backup.

### KeebScreen module

The `vial` keymap includes the [`keebscreen` module](../../firmware/modules/keebscreen/README.md)
(`rules.mk` includes `keebscreen.mk`, `oled_task_user()` calls
`keebscreen_oled_task()` first). Module 0.3.0 answers `GET_INFO` with
128×32, rotation 0 (QMK's `OLED_ROTATION_180` is compensated by the
driver), 8 slots of 512 bytes, persistent storage and layer images. A frame
that is only *sent* replaces the logo until **Reset to default** or a power
cycle; a *saved* one stays in flash and can be the base image (shown at
startup, on layer 0 and on layers without their own) or the image of layer
1, 2 or 3.

#### Flash layout

| Range (flash offset)  | Size    | Content                                        |
| --------------------- | ------- | ---------------------------------------------- |
| `0x000000`–`0x00C3AB` | ~49 KiB | firmware image (boot2, code, initialised data) |
| …                     | free    |                                                |
| `0x1F0000`–`0x1F0FFF` | 4 KiB   | KeebScreen header (startup choice, layer map)  |
| `0x1F1000`–`0x1F8FFF` | 32 KiB  | KeebScreen slots 0–7, one sector each          |
| `0x1F9000`–`0x1FDFFF` | 20 KiB  | free (gap)                                     |
| `0x1FE000`–`0x1FFFFF` | 8 KiB   | wear-leveling EEPROM: Vial keymap and settings |

`KEEBSCREEN_STORAGE_OFFSET 0x1F0000` and `KEEBSCREEN_STORAGE_SIZE 0x9000`
are set in `config.h`. Checked on the build: `__flash_binary_end` is
`0x1000C3AC` (`arm-none-eabi-nm`; `arm-none-eabi-size`: text 50092, data
included), so the region starts ~1.9 MiB after the image; the wear-leveling
base comes from `wear_leveling_rp2040_flash_config.h` (2 MiB − 8 KiB, as
`PICO_FLASH_SIZE_BYTES` is 2 MiB) and a `_Static_assert` stops the build if
the two overlap. `picotool load` only writes the sectors the UF2 covers, so
flashing a new build keeps the saved images (TODO: confirm on the device,
step 8 below), while `just restore` of a full backup brings back the images
and the Vial keymap of that backup.

Saving a slot erases one sector: the keyboard is frozen for one sector erase
(datasheet: 45 ms typical, 400 ms max on a W25Q16JV; the flash chip on this
board is TODO, not identified). `display info` shows the measured time.

#### Test procedure

Rule 1 of `CLAUDE.md` applies: the first save from the running firmware
needs the maintainer's OK. The checklist with what is done and what is
left, including layer images and the keymap reading, is
[`docs/hardware-tests.md`](../../docs/hardware-tests.md).

1. Back up first: Devices → Bootloader (BOOTSEL mode) → dump, or `just backup`.
2. Hold BOOTSEL while plugging USB in, then `just flash`. The logo (or the
   placeholder) appears at boot; Devices shows `VIA v9`, `Vial v6`,
   `KeebScreen v0.3.0 · 128×32` and `saved 0/8 slots`.
3. Send and save: GUI Image → open a picture → Display → **Save as base
   image** (or `keebscreen display send pic.png --save --slot 0`). The status
   line reports "flash written, keyboard busy N ms"; `display info` shows
   slot 0 saved, base image slot 0, last write N ms.
4. Unplug and replug: the saved image shows instead of the logo. The slot
   list shows its thumbnail, read from the keyboard, marked "base".
5. Typing while saving: open a text editor, keep typing on the macropad and
   save a few times (different images, so the flash is really written): no
   key lost or stuck.
6. Vial: the Vial GUI still opens the keymap; change a key and save it
   there, replug: the image is still there; save another image, replug: the
   Vial change is still there.
7. Display → Layer images → **Base layer image** → the keymap's default
   image (or `keebscreen display boot default`), replug: the logo is back;
   the saved slots are still listed. Optionally `keebscreen display erase`:
   no saved slot left.
8. Save an image again, rebuild (`just fw`) and flash the new build: after
   boot the saved image is still shown (the Vial keymap resets, as with any
   new build).

### Static check of the build

`fwscan.py pins` on the built image (`arm-none-eabi-objcopy -O binary` of
`.build/khor_mtt_vial.elf`) finds `[27, 26, 22, 20, 7, 6, 5]`, the column
array directly followed by the row array, like the stock image at `0x9988`.
`keymap.py` on the `keymaps` symbol decodes the layer table above, and
`fwscan.py xz` recovers our `vial.json`.

### Build notes

- `firmware/vial-qmk` is a shallow submodule without tags, so `git describe`
  falls back to the abbreviated commit: the build reports
  `QMK_VERSION "dd4395"`. Harmless; no fix needed.
- `just link` symlinks this directory into `vial-qmk/keyboards/`; the
  submodule is configured with `ignore = untracked`, so it stays clean.

## Files

```text
khor_mtt/
├─ keyboard.json      # RP2040, matrix pins, COL2ROW, USB feed:0001, LAYOUT 3x4
├─ config.h           # I2C1 on GP2/GP3, OLED 128x32 @ 0x3C, 4 layers, KeebScreen storage
├─ halconf.h          # HAL_USE_I2C
├─ mcuconf.h          # RP_I2C_USE_I2C1
└─ keymaps/vial/
   ├─ keymap.c        # layer 0 as above, OLED rotation 180, KeebScreen, logo or placeholder
   ├─ rules.mk        # VIA_ENABLE, VIAL_ENABLE, VIAL_INSECURE (as stock), keebscreen.mk
   ├─ config.h        # VIAL_KEYBOARD_UID
   ├─ vial.json       # 3x4 grid, written from scratch
   └─ logo_private.h  # generated by `just logo`, git-ignored
```
