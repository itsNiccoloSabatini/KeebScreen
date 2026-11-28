# KeebScreen QMK module

Generic QMK/Vial firmware module, named `keebscreen`, that receives display
content over raw HID (see [`docs/protocol.md`](../../../docs/protocol.md)) and
draws it on a monochrome SSD1306/SH1106 OLED.

**Status: placeholder.** No firmware code yet.

Rules for this directory:

- Laid out as a QMK community module (`qmk_module.json` + sources), so it can
  be linked into `vial-qmk/modules/keebscreen` and enabled from a keymap.
- File names and public C symbols use the `keebscreen_` prefix, macros the
  `KEEBSCREEN_` prefix (e.g. `keebscreen_raw_hid_receive()`,
  `KEEBSCREEN_VIA_CHANNEL`).
- Nothing board-specific: resolution, rotation, storage size and pins come
  from the board's `config.h` (see `boards/<name>/`).
