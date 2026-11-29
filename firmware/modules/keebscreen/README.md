# KeebScreen QMK module

Generic QMK/Vial firmware module, named `keebscreen`, that receives display
frames over raw HID (see [`docs/protocol.md`](../../../docs/protocol.md)) and
draws them on a monochrome OLED driven by QMK's `oled_driver`
(SSD1306/SH1106).

**Status: 0.1.0, phase 1a — live preview in RAM.** `GET_INFO`, chunked
upload with CRC-16 per chunk and CRC-32 per image, show, reset to the
keymap's default image, blank. One slot holding one frame. **Nothing is
written to flash or EEPROM**: after a reboot the display shows the keymap's
default image again.

## Requirements

- vial-qmk (VIA protocol 9). Upstream QMK (VIA protocol 12+) routes custom
  values differently and is refused at compile time for now (TODO).
- `VIA_ENABLE = yes` (Vial) and `OLED_ENABLE = yes`.
- RAM: two frame buffers (2 × 512 bytes on a 128×32 panel).

## Adding it to a keymap

`rules.mk`:

```make
# Path as seen from the vial-qmk directory, where make runs.
include ../modules/keebscreen/keebscreen.mk
```

`keebscreen.mk` adds `keebscreen.c` and defines `KEEBSCREEN_ENABLE` and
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

| Macro                          | Default               | Meaning                                                         |
| ------------------------------ | --------------------- | --------------------------------------------------------------- |
| `KEEBSCREEN_VIA_CHANNEL`       | `0x4B`                | VIA value ID of KeebScreen packets                              |
| `KEEBSCREEN_WIDTH`             | `OLED_DISPLAY_WIDTH`  | frame width; swap with height for `OLED_ROTATION_90/270`        |
| `KEEBSCREEN_HEIGHT`            | `OLED_DISPLAY_HEIGHT` | frame height                                                    |
| `KEEBSCREEN_ROTATION`          | `0`                   | extra rotation reported to the host (QMK compensates its own)   |
| `KEEBSCREEN_CUSTOM_RAW_HID_KB` | undefined             | don't define `raw_hid_receive_kb()`; call the module from yours |

`KEEBSCREEN_WIDTH × ceil(KEEBSCREEN_HEIGHT / 8)` must equal QMK's
`OLED_MATRIX_SIZE` (checked at compile time).

## Behaviour

- After power-up: mode `FIRMWARE`, the keymap draws as usual.
- `COMMIT` with *show*, or `SET_MODE SLOT`: the module rewrites the OLED
  buffer with the frame on every `oled_task` (QMK only re-sends changed
  blocks) and the keymap's drawing code doesn't run.
- `SET_MODE FIRMWARE` (reset): the screen is cleared once and the keymap
  draws its default image again. The frame stays in RAM.
- Every mode change wakes the panel (`oled_on()`) if `OLED_TIMEOUT` blanked
  it.
- Persist flags are answered with `UNSUPPORTED`; capabilities are `0`.

## Rules for this directory

- File names and public C symbols use the `keebscreen_` prefix, macros the
  `KEEBSCREEN_` prefix.
- Nothing board-specific: resolution, rotation and storage come from the
  board's `config.h` (see `boards/<name>/`).
- Not a QMK *community module* (`qmk_module.json`): vial-qmk's module hooks
  have no raw HID or OLED entry points, so the keymap includes
  `keebscreen.mk` and calls the module explicitly.
