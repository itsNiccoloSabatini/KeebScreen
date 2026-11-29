# Hardware tests

Manual checks on the reference board,
[`boards/khor_mtt`](../boards/khor_mtt/README.md), that host tests (fake
firmware in Rust, fake flash in C) can't cover. Tick a box with the date
when it passes; write down what happened when it doesn't.

Rule 1 of `CLAUDE.md` applies: **flashing a build, restoring a backup and
the first test of every command that writes the keyboard's flash need the
maintainer's explicit OK.** Read-only steps can always be run. Back up first
(Devices → Bootloader → dump, or `just backup` in BOOTSEL mode).

> Restoring a **full backup** brings the whole flash back to the moment it
> was taken: the firmware, the keymap saved with Vial **and** the images,
> startup choice and layer map saved with KeebScreen.

## Phase 1a — live preview

- [x] `display info`, `display send`, `display reset`, GUI Send to display
  (native and WebHID). Verified on the device.

## Phase 1b — startup image in flash

- [x] Save to a slot (the write report said 62 ms) and use it as the
  startup image: it survives a replug. 2026-11-29.
- [ ] **Vial and images are independent.** In Vial change a key and save
  it; replug: the startup image is still shown and every saved slot is
  listed. Then save another image in KeebScreen; replug: the Vial change is
  still there (Vial → the key, or `keebscreen keymap show`).
- [ ] **Default image as base again.** Display → Layer images → Base
  layer image → the keymap's default image (or
  `keebscreen display boot default`); replug: the logo (or placeholder) is
  back, Display still lists every saved slot with its thumbnail.
- [x] **Saved images survive a firmware update.** 2026-11-29 (module 0.2
  → 0.3, phase 2 step 1). With a saved startup
  image: `just fw`, hold BOOTSEL while plugging in, `just flash`. After
  boot the saved image is shown and `display info` lists the same saved
  slots (the Vial keymap resets, as with any new build). Done together with
  the first flash of module 0.3 below.
- [ ] **Typing while saving.** Open a text editor and keep typing on the
  macropad while saving a few *different* images (identical ones aren't
  written): no key lost, repeated or stuck. Note the reported write times.

## Phase 2 — keymap reading (read-only)

- [x] `keebscreen keymap show` on the parity firmware (module 0.2): the
  definition is read and decompressed, 4 layers, layer 0 as stock
  (`KC_1`…`KC_DOWN`), layers 1–3 `KC_TRNS`. 2026-11-29.
- [x] `keebscreen keymap export km.json`: JSON with names and raw values.
  2026-11-29.
- [ ] GUI → Keymap (native): 3×4 layout, layer tabs, labels, tooltip with
  the QMK name, the hex value and the matrix position.
- [ ] Same in the browser (`just web`, Chromium): Devices → Connect, then
  Keymap.
- [ ] **Key tester.** Keymap → Key tester, press each key: the matching
  key lights up. Write down the physical position of each matrix key
  (fills the "physical position" line of the board README's open points).
- [ ] Vial open at the same time: the Keymap section and Vial both work.

## Phase 2 — an image per layer

Needs module 0.3 on the keyboard and a key that changes layer.

**The rule** (docs/protocol.md, SET_LAYER_MAP): the display follows the
highest active layer, counting the default layer set with `DF(n)`. If that
layer is 0 or has no slot, it shows the **base image** — the one chosen as
"Base layer image (also shown at startup)", i.e. the startup choice. Layer
0 has no slot of its own.

### Setting a layer key in Vial

The parity firmware has only `KC_TRNS` on layers 1–3, so give layer 0 a
key that reaches layer 1 (an edit made with Vial and saved by Vial in its
own EEPROM area, not by KeebScreen):

1. Open Vial; the macropad shows up as "MTT Macropad".
2. Tab **Keymap**, layer **0** selected (layer buttons above the keys).
3. Click the key to change, e.g. the bottom-right one (`Down`, matrix 2,3).
4. In the keycode area below, tab **Layers**: click **MO(1)** (layer 1
   while held) or **TG(1)** (press once to turn layer 1 on, again to turn
   it off: works because that key is `KC_TRNS` on layer 1).
5. Vial saves the change right away. `keebscreen keymap show --layer 0`
   now lists `MO(1)` (or `TG(1)`) at that position.

For the default-layer check, also put **DF(1)** on another key (e.g. `Up`,
matrix 2,2) and **DF(0)** on a third one (e.g. `0`, matrix 2,1): layer 1
is all `KC_TRNS`, so layer 0's keys keep working while layer 1 is the
default. To undo, pick the original keys again in the **Basic** tab.

### Procedure

- [x] 1. **Flash module 0.3** (OK given 2026-11-29). The maintainer puts
  the board in BOOTSEL; `just backup`; `just flash`. After boot:
  Devices shows `KeebScreen v0.3.0`, `display info` still lists slot 0 as
  saved and as the base image, and slot 0's image is on screen (also ticks
  phase 1b "saved images survive a firmware update"). Done 2026-11-29:
  backup `backups/20261129-140250.bin`, slot 0 kept and shown at boot. The new build resets
  Vial's keymap: set `MO(1)` (and `DF(1)`/`DF(0)`) as above.
- [x] 2. Save a different image to slot 1 without changing the base:
  `keebscreen display send b.png --save --slot 1 --keep-boot`.
- [x] 3. **First write of the layer map** (OK given 2026-11-29):
  `keebscreen display layer 1 1`. It reports the flash write and its
  duration; `display info` shows `layers active 0, images: 1→1`.
  2026-11-29: slot 1 saved in 35 ms, layer map written in 34 ms.
- [x] 4. Hold `MO(1)`: slot 1's image; release: the base image (slot 0).
  While holding, Keymap shows "Layer 1 (active)" and Display marks layer 1
  "active".
- [x] 5. Replug, hold `MO(1)`: still slot 1 (the map is in flash).
- [x] 6. While holding `MO(1)`, Send a preview: the preview shows; release
  and hold again: slot 1 is back (Send wins until the next layer change).
  2026-11-29, done with `DF(1)` held as the active layer: the preview
  showed on layer 1, `DF(0)` kept the preview (it is the base image until a
  reset), `DF(1)` and `MO(1)` brought slot 1 back.
- [x] 7. **Default layer:** press `DF(1)`: slot 1 shows without holding
  anything, Keymap marks layer 1 active; press `DF(0)`: the base image.
- [x] 8. **Layer 0 is the base:** `keebscreen display layer 0 1` is refused
  with a hint to use `display boot`; Display has no layer 0 row. Set Base
  layer image → the keymap's default image: layer 0 shows the logo,
  holding `MO(1)` still shows slot 1; replug: logo at startup.
  2026-11-29: done from the GUI selector (35 ms); the layer map survived
  the header rewrite.
- [x] 9. Display shows only layers 1–3 (the board has 4 layers), each with
  a selector and a thumbnail; "same as base" on layer 1 (or
  `display layer 1 none`): holding `MO(1)` shows the base image.
- [ ] 10. *Deferred (2026-11-29: the saved images are kept for now).*
  Erase saved images: no slots, no layer images, default image at
  startup.
- [ ] 11. *Deferred (2026-11-29).* Typing on layer 1 while changing the
  map: no key lost (one sector erase per change).
