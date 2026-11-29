# KeebScreen raw HID protocol — draft v0.1

> **Status: draft, first implementation.** The `keebscreen` firmware module
> 0.1.0 (`firmware/modules/keebscreen/`) and `keebscreen_core::display`
> implement it with **RAM-only** storage: one slot holding one frame,
> capabilities `0`. Field layouts may change until protocol version 1.0;
> after that, the rules in [Versioning](#versioning) apply.

## Overview

| Host action      | Packets                                                          |
| ---------------- | ---------------------------------------------------------------- |
| read the module  | `GET_INFO`                                                       |
| send a frame     | `WRITE_CHUNK` × n, then `COMMIT` with *show* (and no *persist*)  |
| show it again    | `SET_MODE SLOT`                                                  |
| reset to default | `SET_MODE FIRMWARE`: the keymap's own image (logo, placeholder…) |
| blank            | `SET_MODE OFF`                                                   |

After power-up the module is in mode `FIRMWARE` with every slot empty.

KeebScreen uses QMK's raw HID interface, the same one VIA and Vial use. Its
messages are framed as VIA **custom value** commands on a dedicated channel,
so they pass through the VIA/Vial dispatcher without disturbing it.

## Transport

| Item          | Value                                                                                                                 |
| ------------- | --------------------------------------------------------------------------------------------------------------------- |
| Interface     | QMK raw HID: usage page `0xFF60`, usage `0x61`                                                                        |
| Report size   | 32 bytes in each direction (`RAW_EPSIZE`), no report ID                                                               |
| Host → device | hidapi: write 33 bytes, the first being report ID `0x00`. WebHID: `sendReport(0, data32)`                             |
| Model         | strict request/response: firmware answers each report by echoing the same 32-byte buffer with result fields filled in |
| Byte order    | multi-byte fields are **little-endian** (unlike VIA's own big-endian fields)                                          |

Other programs (Vial GUI, VIA) may have the same device open and also receive
our responses. A host must match responses by command, channel and sequence
number, and ignore anything else.

## Packet layout

Offsets as seen by the firmware in `raw_hid_receive(data, 32)`.

| Byte  | Field     | Description                                                                                                                                                                                             |
| ----- | --------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 0     | `via_cmd` | `0x08` (`id_custom_get_value`) for queries, `0x07` (`id_custom_set_value`) for anything that changes state. If the response has `0xFF` (`id_unhandled`) here, nothing on the device handled the packet. |
| 1     | `channel` | KeebScreen channel, default `0x4B` (`'K'`). Configurable in firmware with `KEEBSCREEN_VIA_CHANNEL`; the host can be told a different value.                                                             |
| 2     | `cmd`     | KeebScreen command (below).                                                                                                                                                                             |
| 3     | `status`  | Host sends `0xFF` (*pending*). Firmware **always** overwrites it with a [status code](#status-codes). A response that still says `0xFF` was never processed.                                            |
| 4     | `seq`     | Sequence number chosen by the host, echoed back unchanged.                                                                                                                                              |
| 5..31 | payload   | 27 bytes, command-specific. Unused bytes are zero.                                                                                                                                                      |

## Commands

### `0x01` GET_INFO (`via_cmd = 0x08`)

Request payload: none.

Response payload:

| Byte   | Field                | Notes                                                                                           |
| ------ | -------------------- | ----------------------------------------------------------------------------------------------- |
| 5      | `proto_major`        |                                                                                                 |
| 6      | `proto_minor`        |                                                                                                 |
| 7..8   | `width` (u16)        | pixels, in the buffer layout the module stores (see [Frame data](#frame-data))                  |
| 9..10  | `height` (u16)       | pixels                                                                                          |
| 11     | `rotation`           | how the panel is mounted relative to that layout: 0 = 0°, 1 = 90°, 2 = 180°, 3 = 270° clockwise |
| 12     | `pixel_format`       | `0x01` = 1-bit SSD1306 pages. Others reserved.                                                  |
| 13     | `slot_count`         | number of image/animation slots                                                                 |
| 14..17 | `slot_size` (u32)    | bytes per slot                                                                                  |
| 18     | `max_chunk`          | max data bytes per WRITE_CHUNK (20 for 32-byte reports)                                         |
| 19..20 | `capabilities` (u16) | bit 0: persistent storage available; bit 1: animations; others reserved, 0                      |
| 21..23 | `module_version`     | firmware module major, minor, patch                                                             |
| 24     | `mode`               | current mode (see SET_MODE)                                                                     |
| 25     | `active_slot`        | slot shown in `SLOT` mode                                                                       |

Bytes 5–6 keep their meaning in every protocol version, so a host can always
read the version before interpreting anything else.

### `0x02` WRITE_CHUNK (`via_cmd = 0x07`)

Writes data into the **staging buffer** of a slot (in RAM). The visible slot
does not change until COMMIT. The module doesn't track which bytes were
written: COMMIT's CRC-32 covers the whole image.

| Byte   | Field          | Notes                                      |
| ------ | -------------- | ------------------------------------------ |
| 5      | `slot`         |                                            |
| 6..8   | `offset` (u24) | byte offset inside the slot                |
| 9      | `len`          | 1..=`max_chunk`                            |
| 10..11 | `crc16` (u16)  | CRC-16/CCITT-FALSE of the `len` data bytes |
| 12..31 | `data`         | up to 20 bytes                             |

Errors: `BAD_SLOT`, `BAD_LENGTH`, `OUT_OF_RANGE` (`offset + len > slot_size`),
`CRC_MISMATCH`, `BUSY`.

A host that gets `CRC_MISMATCH` or no response retries the same chunk;
rewriting a chunk is idempotent.

### `0x03` COMMIT (`via_cmd = 0x07`)

Validates the staging buffer and makes it the slot's content. If that slot is
already on screen, the new content shows right away.

| Byte  | Field          | Notes                                                                                  |
| ----- | -------------- | -------------------------------------------------------------------------------------- |
| 5     | `slot`         |                                                                                        |
| 6..8  | `length` (u24) | total bytes written; must be a non-zero multiple of the frame size                     |
| 9..12 | `crc32` (u32)  | CRC-32/ISO-HDLC (zlib's `crc32`) of bytes `0..length`                                  |
| 13    | `flags`        | bit 0: persist to non-volatile storage; bit 1: show this slot now (as `SET_MODE SLOT`) |

Errors: `BAD_SLOT`, `BAD_LENGTH`, `CRC_MISMATCH` (whole-image check),
`UNSUPPORTED` (persist requested but capability bit 0 is clear, or a flag bit
the firmware doesn't know), `STORAGE_ERROR`, `BUSY`.

Firmware refuses unknown flag bits instead of ignoring them, so a newer host
never believes an option it relies on was applied.

### `0x04` SET_MODE (`via_cmd = 0x07`)

| Byte | Field            | Notes                                                                                                                                                           |
| ---- | ---------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 5    | `mode`           | `0x00` FIRMWARE: hand the display back to the keymap's own `oled_task_user()`. `0x01` OFF: blank. `0x02` SLOT: show `slot`. `0x03`–`0xFF` reserved (e.g. text). |
| 6    | `slot`           | used by `SLOT`                                                                                                                                                  |
| 7..8 | `frame_ms` (u16) | `SLOT` with several frames: delay between frames; 0 = show only the first. Ignored by firmware without the animations capability.                               |
| 9    | `flags`          | bit 0: persist this mode across power cycles                                                                                                                    |

Errors: `BAD_SLOT`, `EMPTY_SLOT` (`SLOT` for a slot nothing was committed to
since power-up), `UNSUPPORTED` (unknown mode, persist without capability bit
0, unknown flag bit), `STORAGE_ERROR`.

`FIRMWARE` is the **reset**: the module clears the screen once and lets the
keymap draw its default image again. Committed slots stay in RAM, so `SLOT`
can show them again without re-uploading.

### Reserved command IDs

`0x05` READ_CHUNK, `0x06` TEXT, `0x07` BRIGHTNESS are reserved for later
versions. `0x00` and `0x80`–`0xFF` are never assigned.

## Status codes

| Code   | Name              | Meaning                                                            |
| ------ | ----------------- | ------------------------------------------------------------------ |
| `0x00` | `OK`              |                                                                    |
| `0x01` | `UNKNOWN_COMMAND` | `cmd` not implemented by this firmware                             |
| `0x02` | `BAD_LENGTH`      | a length field is zero, too large, or not a whole number of frames |
| `0x03` | `BAD_SLOT`        | `slot >= slot_count`                                               |
| `0x04` | `OUT_OF_RANGE`    | offset/length outside the slot                                     |
| `0x05` | `CRC_MISMATCH`    | chunk or image checksum wrong                                      |
| `0x06` | `BUSY`            | storage write in progress, retry later                             |
| `0x07` | `UNSUPPORTED`     | valid request the firmware can't do (mode, flag, format)           |
| `0x08` | `STORAGE_ERROR`   | non-volatile write failed                                          |
| `0x09` | `EMPTY_SLOT`      | `SET_MODE SLOT` for a slot that holds nothing                      |
| `0xFF` | *pending*         | sent by the host; never returned by working firmware               |

## Frame data

A slot holds one or more frames back to back. Each frame is
`width × ceil(height / 8)` bytes in **SSD1306 page format**: one byte per
8-pixel vertical column slice, LSB at the top, columns left to right, then the
next page (the layout of QMK's `oled_write_raw()`). See
`keebscreen_core::ssd1306`.

`width`/`height` describe that buffer as the module writes it with
`oled_write_raw()`: QMK's **logical** buffer, after `OLED_ROTATION_*`. QMK's
driver compensates its rotation itself (180° in the panel's segment/COM
remap, 90°/270° by rotating blocks in `oled_render()`, checked in
`drivers/oled/oled_driver.c` at `dd43959a`), so a frame in that layout
appears upright to the user. For `OLED_ROTATION_90`/`270` the board sets
`KEEBSCREEN_WIDTH`/`KEEBSCREEN_HEIGHT` to the swapped panel size (untested:
no such board yet).

`rotation` is an *extra* rotation the host would have to apply for panels the
driver doesn't compensate. The module reports `KEEBSCREEN_ROTATION`, 0 by
default. TODO: fix the direction of a non-zero `rotation`; until then hosts
refuse it.

## Checksums

- **CRC-16/CCITT-FALSE**: poly `0x1021`, init `0xFFFF`, no reflection,
  xorout `0x0000`. Check value for `"123456789"`: `0x29B1`.
- **CRC-32/ISO-HDLC**: poly `0x04C11DB7` reflected, init `0xFFFFFFFF`,
  xorout `0xFFFFFFFF`. Check value: `0xCBF43926`.

## Versioning

- `proto_major.proto_minor` is reported by GET_INFO.
- A host refuses to talk (beyond GET_INFO) to a device with a different
  `proto_major`.
- Minor versions only add things: new commands, new fields in bytes that used
  to be zero, new flag bits. Old hosts ignore them; new hosts check
  `proto_minor` before relying on them, and firmware answers unknown commands
  with `UNKNOWN_COMMAND`.
- While the protocol is a draft, `proto_major` is `0` and anything may change.

## Coexistence with VIA and Vial

The packets are VIA custom-value commands (`0x07`/`0x08`) on a channel no
other feature uses. How they reach the module depends on the VIA protocol
version the firmware is built on:

**Upstream QMK, VIA protocol 12+.** `0x07`/`0x08`/`0x09` carry
`[cmd, channel_id, value_id, …]`. Channels `0`–`5` are taken (custom, backlight,
rgblight, rgb_matrix, audio, led_matrix); others go to
`via_custom_value_command_kb()`, where the module hooks in.
*TODO: verify against current upstream `quantum/via.c`.*

**vial-qmk (VIA protocol 9)** — checked in `firmware/vial-qmk` at `dd43959a`.
Here `0x07`/`0x08`/`0x09` are the older *lighting* commands: `data[1]` is a
value ID, the built-in handlers run first and the packet is forwarded to
`raw_hid_receive_kb()` **only if `VIA_CUSTOM_LIGHTING_ENABLE` is defined**.
The built-in value IDs are backlight `0x09`–`0x0A`, rgblight `0x80`–`0x83`,
rgb_matrix `0x01`–`0x04`, VialRGB `0x40`–`0x44`; `0x4B` is none of them, so
they leave our packets alone. To use the module on vial-qmk:

- define `VIA_CUSTOM_LIGHTING_ENABLE` (`keebscreen.mk` adds it);
- the module implements `raw_hid_receive_kb()`, or, if the keyboard or keymap
  already has one, define `KEEBSCREEN_CUSTOM_RAW_HID_KB` and call
  `keebscreen_raw_hid_receive(data, length)` from it (returns `true` if it
  handled the packet).

With `VIA_CUSTOM_LIGHTING_ENABLE`, via.c no longer answers `id_unhandled`
itself for `0x07`/`0x08`/`0x09`, and no longer enables its
`VIA_QMK_BACKLIGHT/RGBLIGHT/RGB_MATRIX` handlers on its own. The module's
`raw_hid_receive_kb()` answers `id_unhandled` for packets that aren't ours,
except lighting commands when one of those handlers (or VialRGB) is enabled
and already answered them.

If the module isn't there, the firmware answers `id_unhandled` (`0xFF` in byte
0) and the host reports that the module is missing.

Further rules:

- **Never use `0x09`** (`custom_save`/`lighting_save`): on vial-qmk with VialRGB
  it triggers an EEPROM write. Persistence goes through COMMIT and SET_MODE
  flags.
- **Vial unlock.** While a Vial unlock is in progress, vial-qmk ignores every
  non-Vial command and echoes the buffer unchanged. That's why the host sends
  `status = 0xFF`: an unchanged echo is recognisable as "not processed", and
  the host retries later.
- **Vial lock.** KeebScreen commands only touch the display, so they don't
  need the keyboard to be unlocked. A firmware option
  `KEEBSCREEN_REQUIRE_UNLOCK` may add the check later.
- The module never calls `raw_hid_send()` itself; VIA sends the response once
  the handler returns.

## Host behaviour

Implemented in `keebscreen_core::display::exchange`, shared by every backend:

- each request gets a new `seq`; a report is an answer only if VIA command
  (or `id_unhandled`), channel, command and `seq` match;
- retried up to 5 times: no answer within 500 ms, status still `0xFF`
  (Vial unlock in progress), `BUSY`, and `CRC_MISMATCH` on `WRITE_CHUNK`;
- `CRC_MISMATCH` on `COMMIT` and every other error stop the operation;
- `id_unhandled` in byte 0 means the module is not installed;
- the host only talks to a module whose `proto_major.proto_minor` it knows
  (exactly, while the major is 0), with `pixel_format` 1 and `rotation` 0;
- the persist flags are never set (phase 1a).

## Example

GET_INFO, `seq = 0x01`, on a hypothetical 128×32 panel with 4 slots of 2 KiB
(module 0.1.0 on `khor_mtt` answers 1 slot of 512 bytes, capabilities 0):

```text
host → 08 4B 01 FF 01 00 00 … 00
dev  → 08 4B 01 00 01 00 01 80 00 20 00 00 01 04 00 08 00 00 14 03 00 00 01 00 00 00 … 00
```

| Bytes | Value            | Meaning                                            |
| ----- | ---------------- | -------------------------------------------------- |
| 0–4   | `08 4B 01 00 01` | get_value, channel `K`, GET_INFO, status OK, seq 1 |
| 5–6   | `00 01`          | protocol 0.1                                       |
| 7–10  | `80 00 20 00`    | 128 × 32                                           |
| 11–12 | `00 01`          | rotation 0°, SSD1306 pages                         |
| 13–17 | `04 00 08 00 00` | 4 slots of 2048 bytes                              |
| 18    | `14`             | max chunk 20                                       |
| 19–20 | `03 00`          | persistent storage + animations                    |
| 21–23 | `00 01 00`       | module 0.1.0                                       |
| 24–25 | `00 00`          | mode FIRMWARE, active slot 0                       |
