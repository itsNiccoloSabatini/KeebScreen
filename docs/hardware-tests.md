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
- [ ] **Restore default at startup.** Display → Restore default at startup
  (or `keebscreen display boot default`); replug: the logo (or placeholder)
  is back, Display still lists every saved slot with its thumbnail.
- [ ] **Saved images survive a firmware update.** With a saved startup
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

### Setting a layer key in Vial

The parity firmware has only `KC_TRNS` on layers 1–3, so give layer 0 a
key that reaches layer 1 (this is an edit made with Vial, saved by Vial in
its own EEPROM area, not by KeebScreen):

1. Open Vial; the macropad shows up as "MTT Macropad".
2. Tab **Keymap**, layer **0** selected (layer buttons above the keys).
3. Click the key to change, e.g. the bottom-right one (`Down`, matrix 2,3).
4. In the keycode area below, tab **Layers**: click **MO(1)** (layer 1
   while held) or **TG(1)** (press once to turn layer 1 on, again to turn
   it off: works here because that key is `KC_TRNS` on layer 1).
5. Vial saves the change right away. `keebscreen keymap show --layer 0`
   now lists `MO(1)` (or `TG(1)`) at that position.

To undo it, select the key again and pick **Down** in the **Basic** tab.

### Procedure

1. Back up; build (`just fw`), hold BOOTSEL while plugging in,
   `just flash` (**needs OK**). Devices shows `KeebScreen v0.3.0`; the
   images saved with 0.2 are still listed (phase 1b "survive a firmware
   update"). Vial's keymap is reset by the new build: set `MO(1)` again.
2. Save two different images to slots 0 and 1 (Display → Save, or
   `keebscreen display send a.png --save --slot 0 --keep-boot`).
3. **First write of the layer map (needs OK):**
   `keebscreen display layer 1 1`, or Display → Layer images → Layer 1 →
   Slot 1. The status line reports the flash write and its duration.
4. Hold `MO(1)`: slot 1's image appears; release: the startup image (or
   the logo) is back. `display info` shows `layers active 0, images: 1→1`;
   while holding, Keymap shows "Layer 1 (active)".
5. Replug: holding `MO(1)` still shows slot 1 (the map is in flash).
6. While holding `MO(1)`, Send a preview: the preview shows; release and
   hold again: slot 1 comes back (an explicit Send wins until the next
   layer change).
7. `keebscreen display layer 0 0`: slot 0 shows right away and at the next
   power-up, in place of the startup image (layer 0 is the base layer).
8. `keebscreen display layer 0 none` and `display layer 1 none`: back to
   the startup image on every layer. Display → Restore default at startup
   and Erase still work and leave no layer images behind.
9. Typing on layer 1 while changing the map: no key lost (one sector
   erase per change).
