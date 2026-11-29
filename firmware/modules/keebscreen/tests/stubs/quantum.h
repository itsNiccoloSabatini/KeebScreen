// SPDX-License-Identifier: GPL-2.0-or-later
// Minimal stand-in for QMK's quantum.h: what keebscreen.c needs on the host.
#pragma once
#include <stdbool.h>
#include <stdint.h>
#define OLED_ENABLE
#define VIA_ENABLE
#define OLED_DISPLAY_WIDTH 128
#define OLED_DISPLAY_HEIGHT 32
#define OLED_MATRIX_SIZE 512
// action_layer.h (32-bit layer state).
typedef uint32_t layer_state_t;
extern layer_state_t layer_state;
extern layer_state_t default_layer_state;
uint8_t              get_highest_layer(layer_state_t state);
