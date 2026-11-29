// SPDX-License-Identifier: GPL-2.0-or-later
//
// KeebScreen firmware module: receives display frames over raw HID and draws
// them on a monochrome QMK OLED. Protocol: docs/protocol.md.
//
// Frames live in RAM; with a storage region (KEEBSCREEN_STORAGE_OFFSET/SIZE,
// see README.md) the host can also save them to flash and pick the image
// shown at startup, and give each layer its own image (shown while it is the
// highest active layer). The flash is only written on an explicit save request,
// never on a preview, and never in the EEPROM/wear-leveling area.

#pragma once

#include <stdbool.h>
#include <stdint.h>

// Protocol version reported by GET_INFO (draft while the major is 0).
#define KEEBSCREEN_PROTO_MAJOR 0
#define KEEBSCREEN_PROTO_MINOR 3

// Version of this firmware module.
#define KEEBSCREEN_VERSION_MAJOR 0
#define KEEBSCREEN_VERSION_MINOR 3
#define KEEBSCREEN_VERSION_PATCH 0

// VIA value ID that carries KeebScreen packets ('K').
#ifndef KEEBSCREEN_VIA_CHANNEL
#    define KEEBSCREEN_VIA_CHANNEL 0x4B
#endif

// Handles a raw HID report if it is a KeebScreen packet, filling in the
// response in place. Returns false (and leaves `data` untouched) otherwise.
//
// The module defines raw_hid_receive_kb() itself and calls this. If your
// keyboard or keymap already has a raw_hid_receive_kb(), define
// KEEBSCREEN_CUSTOM_RAW_HID_KB and call this function from yours.
bool keebscreen_raw_hid_receive(uint8_t *data, uint8_t length);

// Call first thing in oled_task_user(). Returns true when the keymap should
// draw its own content (mode FIRMWARE), false when the module drew the
// screen and oled_task_user() should return false right away:
//
//     bool oled_task_user(void) {
//         if (!keebscreen_oled_task()) return false;
//         ... default image ...
//     }
bool keebscreen_oled_task(void);
