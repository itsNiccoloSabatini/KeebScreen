// SPDX-License-Identifier: GPL-2.0-or-later
// vial-qmk's via.h (VIA protocol 9), only what keebscreen.c uses.
#pragma once
#include <stdint.h>
#define VIA_PROTOCOL_VERSION 0x0009
enum { id_lighting_set_value = 0x07, id_lighting_get_value = 0x08, id_lighting_save = 0x09, id_unhandled = 0xFF };
void raw_hid_receive_kb(uint8_t *data, uint8_t length);
