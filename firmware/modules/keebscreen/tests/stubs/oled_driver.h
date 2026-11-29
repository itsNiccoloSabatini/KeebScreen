// SPDX-License-Identifier: GPL-2.0-or-later
// QMK OLED driver API used by keebscreen.c; tests/test_keebscreen.c fakes it.
#pragma once
#include <stdint.h>
void oled_on(void);
void oled_clear(void);
void oled_set_cursor(uint8_t col, uint8_t line);
void oled_write_raw(const char *data, uint16_t size);
