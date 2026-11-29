// SPDX-License-Identifier: GPL-2.0-or-later
//
// Keymap for the KHOR x MTT Macropad: same layer 0, layer count and default
// display image as the stock firmware, plus the KeebScreen display module.

#include QMK_KEYBOARD_H

#ifdef KEEBSCREEN_ENABLE
#    include "keebscreen.h"
#endif

// clang-format off
const uint16_t PROGMEM keymaps[][MATRIX_ROWS][MATRIX_COLS] = {
    [0] = LAYOUT(
        KC_1, KC_2, KC_3,  KC_4,
        KC_5, KC_6, KC_7,  KC_8,
        KC_9, KC_0, KC_UP, KC_DOWN
    ),
    [1] = LAYOUT(
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS,
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS,
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS
    ),
    [2] = LAYOUT(
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS,
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS,
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS
    ),
    [3] = LAYOUT(
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS,
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS,
        KC_TRNS, KC_TRNS, KC_TRNS, KC_TRNS
    ),
};
// clang-format on

#ifdef OLED_ENABLE

// The stock logo is a trademark and stays out of git: `just logo` generates
// logo_private.h (git-ignored) from your own firmware backup. Without it,
// the keymap shows a placeholder drawn with QMK's font.
#    if __has_include("logo_private.h")
#        include "logo_private.h"
#        define KEEBSCREEN_HAS_LOGO
#    endif

oled_rotation_t oled_init_user(oled_rotation_t rotation) {
    return OLED_ROTATION_180;
}

bool oled_task_user(void) {
#    ifdef KEEBSCREEN_ENABLE
    // A frame sent from KeebScreen replaces the default image until a reset
    // or a reboot.
    if (!keebscreen_oled_task()) return false;
#    endif
#    ifdef KEEBSCREEN_HAS_LOGO
    oled_write_raw_P(keebscreen_logo, sizeof(keebscreen_logo));
#    else
    // 21 columns x 4 lines with the default 6x8 font.
    oled_set_cursor(0, 1);
    oled_write_P(PSTR("     KeebScreen"), false);
    oled_set_cursor(0, 2);
    oled_write_P(PSTR("      khor_mtt"), false);
#    endif
    return false;
}

#endif
