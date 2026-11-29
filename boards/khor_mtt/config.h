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

// No RP2040_BOOTLOADER_DOUBLE_TAP_RESET: the board's button is wired to
// BOOTSEL, not to RUN, so a double tap can never reset the MCU. Enter the
// bootloader by holding the button while plugging in USB.

// KeebScreen storage (images saved from the app): 36 KiB, 0x1F0000-0x1F8FFF.
// Header sector + 8 slot sectors. Below Vial's wear-leveling (emulated EEPROM)
// area at 0x1FE000-0x1FFFFF, far above the firmware image (~47 KiB from
// 0x000000). keebscreen_flash_rp2040.c checks both at build/run time.
#define KEEBSCREEN_STORAGE_OFFSET 0x1F0000
#define KEEBSCREEN_STORAGE_SIZE 0x9000
