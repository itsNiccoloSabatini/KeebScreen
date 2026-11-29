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
