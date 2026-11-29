# KeebScreen QMK module

Generic QMK/Vial firmware module, named `keebscreen`, that receives display
frames over raw HID (see [`docs/protocol.md`](../../../docs/protocol.md)) and
draws them on a monochrome OLED driven by QMK's `oled_driver`
(SSD1306/SH1106).

**Status: 0.3.0, phase 2 — an image per layer.** `GET_INFO`, chunked
upload with CRC-16 per chunk and CRC-32 per image, show, reset to the
keymap's default image, blank, read back (`READ_CHUNK`), a layer → slot map
(`GET_LAYER_MAP`/`SET_LAYER_MAP`). With a storage region (RP2040): frames
saved to flash, the startup image, the layer map, erase. Without one: a
single RAM slot and a RAM layer map, nothing is ever written to flash. The EEPROM
(Vial's keymap) is never touched.

## Requirements

- vial-qmk (VIA protocol 9). Upstream QMK (VIA protocol 12+) routes custom
  values differently and is refused at compile time for now (TODO).
- `VIA_ENABLE = yes` (Vial) and `OLED_ENABLE = yes`.
- Storage: RP2040 only (pico-sdk flash routines); other MCUs build RAM-only.
- RAM: one frame per slot plus a staging frame (9 × 512 bytes on a 128×32
  panel with 8 slots).

## Adding it to a keymap

`rules.mk`:

```make
# Path as seen from the vial-qmk directory, where make runs.
include ../modules/keebscreen/keebscreen.mk
```

`keebscreen.mk` adds the module's sources and defines `KEEBSCREEN_ENABLE` and
`VIA_CUSTOM_LIGHTING_ENABLE` (needed on vial-qmk so `0x07`/`0x08` packets
reach the module; see the protocol's coexistence notes).

`keymap.c`:

```c
#include "keebscreen.h"

bool oled_task_user(void) {
    // false: the module is showing a frame (or OFF) and drew the screen.
    if (!keebscreen_oled_task()) return false;
    // ... your default image: logo, layer name, ...
    return false;
}
```

The module defines `raw_hid_receive_kb()`. If your keyboard or keymap
already has one, add `#define KEEBSCREEN_CUSTOM_RAW_HID_KB` to `config.h` and
call `keebscreen_raw_hid_receive(data, length)` from yours (it returns `true`
when it handled the packet).

## Options (`config.h`)

| Macro                          | Default                | Meaning                                                                 |
| ------------------------------ | ---------------------- | ----------------------------------------------------------------------- |
| `KEEBSCREEN_VIA_CHANNEL`       | `0x4B`                 | VIA value ID of KeebScreen packets                                      |
| `KEEBSCREEN_WIDTH`             | `OLED_DISPLAY_WIDTH`   | frame width; swap with height for `OLED_ROTATION_90/270`                |
| `KEEBSCREEN_HEIGHT`            | `OLED_DISPLAY_HEIGHT`  | frame height                                                            |
| `KEEBSCREEN_ROTATION`          | `0`                    | extra rotation reported to the host (QMK compensates its own)           |
| `KEEBSCREEN_CUSTOM_RAW_HID_KB` | undefined              | don't define `raw_hid_receive_kb()`; call the module from yours         |
| `KEEBSCREEN_STORAGE_OFFSET`    | undefined              | flash offset of the storage region (4 KiB aligned); undefined: RAM only |
| `KEEBSCREEN_STORAGE_SIZE`      | undefined              | its size: one 4 KiB header sector plus one sector per slot              |
| `KEEBSCREEN_SLOT_COUNT`        | 8 with storage, else 1 | slots (1..16)                                                           |

`KEEBSCREEN_WIDTH × ceil(KEEBSCREEN_HEIGHT / 8)` must equal QMK's
`OLED_MATRIX_SIZE` (checked at compile time).

### Choosing the storage region

The region belongs to KeebScreen alone: not the firmware image, not the
wear-leveling area where Vial keeps the keymap (by default the last 8 KiB of
the flash, `WEAR_LEVELING_RP2040_FLASH_BASE`). The build fails if the region
isn't 4 KiB aligned, runs past the flash or overlaps the wear-leveling area;
at run time the module checks that the firmware image (`__flash_binary_end`)
ends before it and otherwise disables storage (capability bit 0 clear).
Check the image size after building with
`arm-none-eabi-size .build/<keyboard>_<keymap>.elf` (text + data).

## Behaviour

- After power-up: saved slots are loaded into RAM and the saved startup
  choice is shown; without one (or if it doesn't validate) mode `FIRMWARE`,
  the keymap draws as usual.
- `COMMIT` with *show*, or `SET_MODE SLOT`: the module rewrites the OLED
  buffer with the frame on every `oled_task` (QMK only re-sends changed
  blocks) and the keymap's drawing code doesn't run.
- `SET_MODE FIRMWARE` (reset): the screen is cleared once and the keymap
  draws its default image again. The frame stays in RAM.
- Layer images: whenever the highest active layer
  (`get_highest_layer(layer_state | default_layer_state)`, so a `DF(n)`
  default layer counts) changes, the module shows the slot mapped to that
  layer. Layer 0, and any layer without a slot, shows the **base image**:
  the startup choice (`SET_MODE` *persist*), or the last Send/Reset. An
  explicit mode change (Send, Show, Reset) wins until the next layer change.
  The map covers layers 1–15; layer 0 has no entry of its own.
- Every mode change wakes the panel (`oled_on()`) if `OLED_TIMEOUT` blanked
  it.
- `SET_LAYER_MAP` without *persist* changes the map in RAM only; with it,
  only that layer's entry is saved (the header sector is rewritten with the
  startup choice and the map).
- *Persist* flags save to flash (format in the protocol's "Storage format")
  only on that explicit request, never on a preview; identical content is not
  rewritten. Without storage they are answered with `UNSUPPORTED`.

## Flash writes

`keebscreen_flash_rp2040.c` uses the same primitives as QMK's wear-leveling
driver (`platforms/chibios/drivers/wear_leveling/wear_leveling_rp2040_flash.c`):
pico-sdk's `flash_range_erase()`/`flash_range_program()`, which run from RAM,
call the boot ROM and re-enter XIP through their own copy of boot2, wrapped
in `save_and_disable_interrupts()`. Checked in the vial-qmk tree at
`dd43959a` and in the built ELF: both functions are linked in RAM (`.data`,
`0x200001f0`/`0x20000268`), core 1 is never started (`RP_CORE1_START FALSE`),
and the calls come from the main loop, like Vial's own EEPROM writes. Data
is programmed from a RAM page buffer.

While a sector is erased the keyboard is frozen: no key scan, USB answered
with NAKs. Typical datasheet figures are 45 ms per 4 KiB erase and 0.4 ms
per page; each write reports what it really took.

## Tests

`just fw-test` (or `make -C tests`) builds the module on the host against
stub QMK headers, a fake OLED and a fake NOR flash (programming only clears
bits, power can fail after any byte), with and without storage, under ASan
and UBSan: protocol errors, preview without flash writes, save and read
back, identical saves skipped, corrupted data/records/header, other format
versions or geometry, blank and garbage regions, power cuts at every point
of a save, a startup change, a layer-map change and an erase, worn-out
flash, a region that can't be used; layer changes with and without a slot,
an explicit mode over a layer image, a corrupted or foreign layer map, a
mapped slot that got corrupted, and a region written by module 0.2.

## Rules for this directory

- File names and public C symbols use the `keebscreen_` prefix, macros the
  `KEEBSCREEN_` prefix.
- Nothing board-specific: resolution, rotation and storage come from the
  board's `config.h` (see `boards/<name>/`).
- Only `keebscreen_flash_*.c` touches the flash; the format logic
  (`keebscreen_storage.c`) is platform independent and host-tested.
- Not a QMK *community module* (`qmk_module.json`): vial-qmk's module hooks
  have no raw HID or OLED entry points, so the keymap includes
  `keebscreen.mk` and calls the module explicitly.
