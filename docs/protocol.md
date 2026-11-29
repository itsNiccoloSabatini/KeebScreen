# KeebScreen raw HID protocol — draft v0.3

> **Status: draft.** The `keebscreen` firmware module 0.3.0
> (`firmware/modules/keebscreen/`) and `keebscreen_core::display` implement
> it. On `khor_mtt`: 8 slots of one 128×32 frame, with flash storage
> (capability bit 0) and layer images (bit 2). A board without a storage
> region gets one RAM slot and capabilities `0x0004`. Version 0.3 only adds
> to 0.2 (module 0.2.x): the layer map commands, capability bit 2 and the
> layer map record. Field layouts may change until protocol version 1.0;
> after that, the rules in [Versioning](#versioning) apply.

## Overview

| Host action             | Packets                                                          |
| ----------------------- | ---------------------------------------------------------------- |
| read the module         | `GET_INFO`                                                       |
| preview a frame (RAM)   | `WRITE_CHUNK` × n, then `COMMIT` with *show*                     |
| save it                 | `WRITE_CHUNK` × n, then `COMMIT` with *show* + *persist*         |
| base image (+ power-up) | `SET_MODE SLOT` with *persist* (the slot must be saved)          |
| show a slot again       | `SET_MODE SLOT`                                                  |
| reset to default        | `SET_MODE FIRMWARE`: the keymap's own image (logo, placeholder…) |
| default at power-up     | `SET_MODE FIRMWARE` with *persist* (saved slots are kept)        |
| blank                   | `SET_MODE OFF`                                                   |
| read a slot back        | `READ_CHUNK` × n (from RAM or from storage)                      |
| erase every saved image | `ERASE_STORAGE`                                                  |
| image per layer (1–15)  | `SET_LAYER_MAP` (with *persist*: kept in flash)                  |
| active layer, layer map | `GET_LAYER_MAP`                                                  |

After power-up the module loads every valid saved slot into RAM and shows
the saved startup choice (mode `FIRMWARE` if there is none, or if what it
points to doesn't validate). Without storage every slot starts empty.

**The flash is only written on an explicit request**: `COMMIT` with
*persist*, `SET_MODE` with *persist*, `SET_LAYER_MAP` with *persist*,
`ERASE_STORAGE`. A preview never
touches it, and identical content is not rewritten.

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
| 19..20 | `capabilities` (u16) | bit 0: persistent storage available; bit 1: animations; bit 2: layer map (0.3+); others 0       |
| 21..23 | `module_version`     | firmware module major, minor, patch                                                             |
| 24     | `mode`               | current mode (see SET_MODE)                                                                     |
| 25     | `active_slot`        | slot shown in `SLOT` mode                                                                       |
| 26     | `boot_mode`          | startup mode stored in flash (`FIRMWARE` without a valid header or without storage)             |
| 27     | `boot_slot`          | startup slot, for `boot_mode = SLOT`                                                            |
| 28..29 | `stored_slots` (u16) | bit n set: slot n holds a valid saved frame (so `slot_count` ≤ 16 with storage)                 |
| 30..31 | `last_write_ms`      | how long the last flash write since power-up blocked the keyboard, in ms; 0 if none             |

Bytes 5–6 keep their meaning in every protocol version, so a host can always
read the version before interpreting anything else. Bytes 26–31 are `0`
without the storage capability.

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

Validates the staging buffer and makes it the slot's RAM content. If that
slot is already on screen, the new content shows right away. With *persist*
the slot is also saved to flash ([Storage format](#storage-format)); if the
flash already holds exactly this frame in that slot, nothing is written.

| Byte  | Field          | Notes                                                                                  |
| ----- | -------------- | -------------------------------------------------------------------------------------- |
| 5     | `slot`         |                                                                                        |
| 6..8  | `length` (u24) | total bytes written; must be a non-zero multiple of the frame size                     |
| 9..12 | `crc32` (u32)  | CRC-32/ISO-HDLC (zlib's `crc32`) of bytes `0..length`                                  |
| 13    | `flags`        | bit 0: persist to non-volatile storage; bit 1: show this slot now (as `SET_MODE SLOT`) |

Errors: `BAD_SLOT`, `BAD_LENGTH`, `CRC_MISMATCH` (whole-image check),
`UNSUPPORTED` (persist requested but capability bit 0 is clear, or a flag bit
the firmware doesn't know), `STORAGE_ERROR` (the frame read back from flash
doesn't validate; the RAM copy is updated anyway and the slot counts as not
saved), `BUSY` (reserved: the current firmware writes synchronously and never
returns it).

Response of a request with *persist* (also `SET_MODE` with *persist* and
`ERASE_STORAGE`), the **write report**:

| Byte   | Field      | Notes                                                      |
| ------ | ---------- | ---------------------------------------------------------- |
| 26     | `written`  | 1: flash written; 0: it already held this, nothing written |
| 27..28 | `ms` (u16) | how long the keyboard was blocked by the write             |

The firmware answers only once the write is over, so these requests take
longer (one sector: tens of ms, see [Storage format](#storage-format)).

Firmware refuses unknown flag bits instead of ignoring them, so a newer host
never believes an option it relies on was applied.

### `0x04` SET_MODE (`via_cmd = 0x07`)

| Byte | Field            | Notes                                                                                                                                                           |
| ---- | ---------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 5    | `mode`           | `0x00` FIRMWARE: hand the display back to the keymap's own `oled_task_user()`. `0x01` OFF: blank. `0x02` SLOT: show `slot`. `0x03`–`0xFF` reserved (e.g. text). |
| 6    | `slot`           | used by `SLOT`                                                                                                                                                  |
| 7..8 | `frame_ms` (u16) | `SLOT` with several frames: delay between frames; 0 = show only the first. Ignored by firmware without the animations capability.                               |
| 9    | `flags`          | bit 0: persist: also store this mode (and slot) as the startup choice                                                                                           |

Errors: `BAD_SLOT`, `EMPTY_SLOT` (`SLOT` for a slot with no RAM content; with
*persist*, also a slot that isn't saved in flash), `UNSUPPORTED` (unknown
mode, persist without capability bit 0, unknown flag bit), `STORAGE_ERROR`.
On an error nothing changes, neither the screen nor the startup choice.

`FIRMWARE` is the **reset**: the module clears the screen once and lets the
keymap draw its default image again. Committed slots stay in RAM, so `SLOT`
can show them again without re-uploading. `FIRMWARE` with *persist* is
"restore default at startup": saved slots are kept. With *persist* the
response carries a write report (see COMMIT); storing `FIRMWARE` when there
is no valid header writes nothing.

### `0x05` READ_CHUNK (`via_cmd = 0x08`)

Reads part of a slot back, e.g. for thumbnails of the saved images.

| Byte | Field          | Notes                                                   |
| ---- | -------------- | ------------------------------------------------------- |
| 5    | `slot`         |                                                         |
| 6..8 | `offset` (u24) | byte offset inside the slot                             |
| 9    | `len`          | 1..=`max_chunk`                                         |
| 10   | `source`       | `0x00`: the RAM copy (what `SLOT` shows); `0x01`: flash |

Response: bytes 5–9 unchanged, then

| Byte   | Field         | Notes                                      |
| ------ | ------------- | ------------------------------------------ |
| 10..11 | `crc16` (u16) | CRC-16/CCITT-FALSE of the `len` data bytes |
| 12..31 | `data`        | `len` bytes, the rest zero                 |

The response overwrites the request's `source` byte with the CRC. Errors:
`BAD_SLOT`, `BAD_LENGTH`, `OUT_OF_RANGE`, `EMPTY_SLOT` (nothing in that
source), `UNSUPPORTED` (unknown source, or flash without capability bit 0).
A host that gets a CRC that doesn't match reads the chunk again.

### `0x08` ERASE_STORAGE (`via_cmd = 0x07`)

Erases the whole storage region: every saved slot and the startup choice.
The keyboard starts with the keymap's default image from then on. The screen
and the RAM copies don't change until the next mode change or power cycle.

| Byte | Field | Notes                                                           |
| ---- | ----- | --------------------------------------------------------------- |
| 5..8 | `key` | `"ERAS"` (`45 52 41 53`), so a stray packet can't wipe anything |

The header sector is erased first, then every slot sector that isn't
already blank. Response: write report (see COMMIT). Errors: `UNSUPPORTED`
(wrong key, or no capability bit 0), `STORAGE_ERROR` (a sector isn't blank
afterwards).

### `0x09` GET_LAYER_MAP (`via_cmd = 0x08`, protocol 0.3+)

Reads the layer → slot map and the active layer. Request payload: none.

| Byte  | Field          | Notes                                                                          |
| ----- | -------------- | ------------------------------------------------------------------------------ |
| 5     | `size`         | entries of the map (16: layers 0–15; layer 0's is always `0xFF`)               |
| 6     | `active_layer` | `get_highest_layer(layer_state \| default_layer_state)` right now              |
| 7     | `layer_slot`   | slot on screen because of the active layer, `0xFF` if none                     |
| 8..23 | `slots`        | slot of layer 0..15 (`0xFF`: none); the map in effect (RAM, loaded from flash) |

### `0x0A` SET_LAYER_MAP (`via_cmd = 0x07`, protocol 0.3+)

| Byte | Field   | Notes                                          |
| ---- | ------- | ---------------------------------------------- |
| 5    | `layer` | 1..`size`−1 (layer 0 shows the base image)     |
| 6    | `slot`  | slot to show on that layer, `0xFF`: none       |
| 7    | `flags` | bit 0: persist: also store this entry in flash |

Without *persist* only the RAM map changes (like a preview). With it, that
one entry is also stored (the other stored entries stay as they are) and
the response carries a write report (see COMMIT); storing what the flash
already holds writes nothing. If `layer` is the active layer the change
shows at once.

Errors: `OUT_OF_RANGE` (`layer` 0 or `≥ size`), `BAD_SLOT`, `EMPTY_SLOT` (the slot
has no RAM content; with *persist*, also a slot that isn't saved),
`UNSUPPORTED` (persist without capability bit 0, unknown flag bit),
`STORAGE_ERROR`. On an error nothing changes.

**What the screen shows.** The **base image** is what the mode says: the
startup choice stored with `SET_MODE` *persist* (so the base image is also
what shows at power-up), or the last `COMMIT` *show* / `SET_MODE`. The rule:

1. The active layer is the highest layer on in
   `layer_state | default_layer_state`: a default layer set with `DF(n)`
   counts as active, and a momentary layer below it doesn't change it.
2. Whenever the active layer changes: if it is layer 0, or a layer without
   a slot (or ≥ 16), the base image shows; otherwise that layer's slot.
3. An explicit `SET_MODE` or `COMMIT` with *show* wins until the next
   change of the active layer.

Layer 0 has no slot of its own: it always shows the base image, so "the
startup image" and "the base layer's image" are one setting. A slot that
holds nothing (e.g. its saved copy got corrupted) counts as no slot.

### Reserved command IDs

`0x06` TEXT, `0x07` BRIGHTNESS are reserved for later versions. `0x00` and
`0x80`–`0xFF` are never assigned.

## Status codes

| Code   | Name              | Meaning                                                            |
| ------ | ----------------- | ------------------------------------------------------------------ |
| `0x00` | `OK`              |                                                                    |
| `0x01` | `UNKNOWN_COMMAND` | `cmd` not implemented by this firmware                             |
| `0x02` | `BAD_LENGTH`      | a length field is zero, too large, or not a whole number of frames |
| `0x03` | `BAD_SLOT`        | `slot >= slot_count`                                               |
| `0x04` | `OUT_OF_RANGE`    | offset/length outside the slot                                     |
| `0x05` | `CRC_MISMATCH`    | chunk or image checksum wrong                                      |
| `0x06` | `BUSY`            | storage write in progress, retry later (not returned by 0.2.0)     |
| `0x07` | `UNSUPPORTED`     | valid request the firmware can't do (mode, flag, format)           |
| `0x08` | `STORAGE_ERROR`   | non-volatile write failed (read back doesn't validate)             |
| `0x09` | `EMPTY_SLOT`      | the slot (or its saved copy) holds nothing                         |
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

## Storage format

Only on firmware with capability bit 0. The board reserves a flash region
for KeebScreen alone (`KEEBSCREEN_STORAGE_OFFSET`, `KEEBSCREEN_STORAGE_SIZE`,
4 KiB aligned; on `khor_mtt` `0x1F0000`, 36 KiB, see its README), away from
the firmware image and from the wear-leveling area where Vial keeps the
keymap. Each part has its own 4 KiB sector, so writing one never touches
another:

| Sector | Content                                                                    |
| ------ | -------------------------------------------------------------------------- |
| 0      | header record (page 0), layer map record (page 1, only if a layer has one) |
| 1 + n  | slot n: slot record (page 0), frame data from page 1 (256)                 |

Records are 32 bytes, multi-byte fields little-endian, unused bytes zero:

| Byte   | Header record         | Slot record              |
| ------ | --------------------- | ------------------------ |
| 0..3   | magic `"KSHD"`        | magic `"KSSL"`           |
| 4      | format version (`1`)  | format version (`1`)     |
| 5      | record size (`32`)    | record size (`32`)       |
| 6..7   | `width` (u16)         | `width` (u16)            |
| 8..9   | `height` (u16)        | `height` (u16)           |
| 10     | `pixel_format`        | `pixel_format`           |
| 11     | `slot_count`          | slot index               |
| 12..13 | frame size (u16)      | frame size (u16)         |
| 14     | startup mode          | 0                        |
| 15     | startup slot          | 0                        |
| 16..19 | 0                     | CRC-32 of the frame data |
| 20..27 | 0                     | 0                        |
| 28..31 | CRC-32 of bytes 0..27 | CRC-32 of bytes 0..27    |

Layer map record (module 0.3+), same common fields:

| Byte   | Field                                                                 |
| ------ | --------------------------------------------------------------------- |
| 0..3   | magic `"KSLY"`                                                        |
| 4..10  | format version (`1`), record size (`32`), width, height, pixel format |
| 11     | `slot_count`                                                          |
| 12..13 | frame size (u16)                                                      |
| 14..15 | mask (u16): bit n set = layer n has a slot (bit 0 ignored)            |
| 16..23 | slot of layer n in nibble n (low nibble first: byte 16 = layers 0, 1) |
| 24..27 | 0                                                                     |
| 28..31 | CRC-32 of bytes 0..27                                                 |

A region written by module 0.2 has no layer map record (page 1 is erased):
module 0.3 reads it as "no layer has a slot" and keeps the startup choice
and the slots. Module 0.2 ignores page 1.

Rules that keep the display working whatever happens:

- **Validation at power-up.** A record counts only if magic, format version,
  record size, geometry (and `slot_count` or slot index) match this build and
  both CRCs check. Anything else, including an erased (`0xFF`) region, is
  ignored: the slot is empty, or the startup choice is `FIRMWARE`. A startup
  `SLOT` whose slot doesn't validate also falls back to `FIRMWARE`.
- **Data first, record last.** Saving a slot erases its sector, programs the
  frame, then the record page. Changing the startup choice erases sector 0
  and programs the header. A power cut at any point leaves a record that
  doesn't validate (or the previous one, if the erase hadn't started): the
  keyboard shows the default image or the previous one, never a broken one.
- **Header sector.** The startup choice and the layer map share sector 0:
  changing either rewrites both (erase, layer map record, header record),
  and only when what they mean changes. A power cut in between leaves the
  missing record invalid: default image at startup, or no layer images.
- **Firmware updates.** Flashing a new build doesn't touch the region, and a
  build with the same format version and geometry keeps using the saved
  images. A different format or geometry ignores them (the next save
  replaces them).
- **Wear and latency.** Writes only happen on explicit requests and are
  skipped when the flash already holds the same bytes. While a sector is
  erased or programmed, interrupts are off: the keyboard doesn't scan keys
  or serve USB. Datasheet figures for common 2 MB chips (e.g. W25Q16JV):
  4 KiB erase 45 ms typical / 400 ms max, 256-byte page 0.4 ms / 3 ms. Saving
  a slot is one erase plus three pages (~46 ms typical); "save as startup
  image" is two such requests, with the keyboard running in between. The
  actual time is reported in each write report and in `last_write_ms`.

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
- answer timeouts: 500 ms; 2 s for a request that writes one sector
  (`COMMIT`/`SET_MODE`/`SET_LAYER_MAP` with *persist*); 10 s for `ERASE_STORAGE`;
- retried up to 5 times: no answer in time, status still `0xFF` (Vial
  unlock in progress), `BUSY`, `CRC_MISMATCH` on `WRITE_CHUNK`, and a
  `READ_CHUNK` answer whose CRC doesn't match. Retrying a storage request is
  safe: the firmware skips writes of identical content;
- `CRC_MISMATCH` on `COMMIT` and every other error stop the operation;
- `id_unhandled` in byte 0 means the module is not installed;
- the host only talks to a module whose `proto_major.proto_minor` it knows
  (0.2 and 0.3, while the major is 0), with `pixel_format` 1 and `rotation`
  0; the layer map only with 0.3+ and capability bit 2;
- persist flags and `ERASE_STORAGE` are only sent on an explicit user action
  ("Save as startup image", `display send --save`, `display boot`, a
  layer's slot, `display layer`, `display erase`); the app refuses them
  when capability bit 0 is clear (layer images then stay in RAM);

## Example

GET_INFO, `seq = 0x01`, on `khor_mtt` with module 0.2.0 (module 0.3.0
answers `00 03` in bytes 5–6, `05 00` in 19–20 and `00 03 00` in 21–23), showing slot 3,
which is also the startup image; slots 0 and 3 are saved, the last write
took 48 ms:

```text
host → 08 4B 01 FF 01 00 00 … 00
dev  → 08 4B 01 00 01 00 02 80 00 20 00 00 01 08 00 02 00 00 14 01 00 00 02 00 02 03 02 03 09 00 30 00
```

| Bytes | Value            | Meaning                                            |
| ----- | ---------------- | -------------------------------------------------- |
| 0–4   | `08 4B 01 00 01` | get_value, channel `K`, GET_INFO, status OK, seq 1 |
| 5–6   | `00 02`          | protocol 0.2                                       |
| 7–10  | `80 00 20 00`    | 128 × 32                                           |
| 11–12 | `00 01`          | rotation 0°, SSD1306 pages                         |
| 13–17 | `08 00 02 00 00` | 8 slots of 512 bytes                               |
| 18    | `14`             | max chunk 20                                       |
| 19–20 | `01 00`          | persistent storage                                 |
| 21–23 | `00 02 00`       | module 0.2.0                                       |
| 24–25 | `02 03`          | mode SLOT, active slot 3                           |
| 26–27 | `02 03`          | at power-up: SLOT 3                                |
| 28–29 | `09 00`          | slots 0 and 3 saved                                |
| 30–31 | `30 00`          | last flash write: 48 ms                            |
