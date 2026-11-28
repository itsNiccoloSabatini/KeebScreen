# KeebDisplay QMK module

Generic QMK/Vial firmware module that receives display content over raw HID
(see [`docs/protocol.md`](../../docs/protocol.md)) and draws it on a
monochrome SSD1306/SH1106 OLED.

**Status: placeholder.** No firmware code yet.

Rules for this directory:

- Nothing board-specific: resolution, rotation, storage size and pins come
  from the board's `config.h` (see `boards/<name>/`).
- Licensed **GPL-2.0-or-later** (see [`LICENSE`](LICENSE)) because it links
  against and derives from QMK.
