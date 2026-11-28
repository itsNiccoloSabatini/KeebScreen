// SPDX-License-Identifier: GPL-2.0-or-later
//
// KHOR x MTT Macropad. Values from static analysis of the stock firmware,
// see README.md.

#pragma once

// OLED: SSD1306 128x32 on I2C1, SDA = GP2, SCL = GP3, address 0x3C.
#define I2C_DRIVER I2CD1
#define I2C1_SDA_PIN GP2
#define I2C1_SCL_PIN GP3
#define OLED_DISPLAY_128X32
#define OLED_DISPLAY_ADDRESS 0x3C

// Same as stock: dynamic_keymap_reset() loops over 4 layers.
#define DYNAMIC_KEYMAP_LAYER_COUNT 4

// Not in the stock firmware (intentional difference): double-tap the reset
// button to enter the RP2040 BOOTSEL bootloader, no need to open the case.
#define RP2040_BOOTLOADER_DOUBLE_TAP_RESET
#define RP2040_BOOTLOADER_DOUBLE_TAP_RESET_TIMEOUT 500U
