# KHOR x MTT Macropad

Board profile for the first KeebDisplay reference device. It is linked into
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
| Keys / diodes  | 12 MX hotswap in 3 rows × 4 columns, 12 diodes, reset button          |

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
| Physical position of each matrix key      | press each key with a CircuitPython matrix scan                 |
| Pro Micro silkscreen labels on this clone | photo, or continuity from row/col traces to the pins            |
| Logical EEPROM size                       | not needed if we keep the QMK defaults                          |
| Keymap currently stored in EEPROM         | replay the wear-leveling log (`0x1FF008`), or read it with Vial |

## Reproducing the analysis

```sh
python3 tools/re/fwscan.py xz backups/khor_fw_full.bin backups/vial_definition.json
python3 tools/re/fwscan.py pins backups/khor_fw_full.bin
python3 tools/re/fwscan.py refs backups/khor_fw_full.bin 0x10009988 0x10009998
python3 tools/re/keymap.py backups/khor_fw_full.bin --offset 0x96fa --layers 1 --rows 3 --cols 4
arm-none-eabi-objdump -D -b binary -marm -Mforce-thumb --adjust-vma=0x10000000 \
  backups/khor_fw_full.bin > backups/khor_fw.dis
```

## Files

Nothing but this README yet. Expected next:

```text
khor_mtt/
├─ keyboard.json      # RP2040, matrix pins above, COL2ROW, USB feed:0001
├─ config.h           # I2C1 on GP2/GP3, OLED 128x32 @ 0x3C
└─ keymaps/vial/
   ├─ keymap.c        # layer 0 as above, oled rotation 180
   ├─ rules.mk        # VIA_ENABLE / VIAL_ENABLE, OLED_ENABLE
   ├─ config.h        # VIAL_KEYBOARD_UID, VIAL_INSECURE (as stock)
   └─ vial.json       # rebuilt from the extracted definition
```
