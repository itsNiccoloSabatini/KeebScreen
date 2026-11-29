# SPDX-License-Identifier: GPL-2.0-or-later
#
# Include from a keymap's rules.mk:
#
#     include path/to/firmware/modules/keebscreen/keebscreen.mk
#
# Needs VIA_ENABLE (Vial) and OLED_ENABLE.

KEEBSCREEN_DIR := $(patsubst %/,%,$(dir $(lastword $(MAKEFILE_LIST))))

VPATH += $(KEEBSCREEN_DIR)
SRC += keebscreen.c keebscreen_storage.c
# Compiles to nothing unless the board sets KEEBSCREEN_STORAGE_OFFSET (RP2040).
SRC += keebscreen_flash_rp2040.c

# vial-qmk (VIA protocol 9) forwards 0x07/0x08 packets to raw_hid_receive_kb()
# only with this defined. Note: it also stops via.c from enabling its own
# VIA_QMK_BACKLIGHT/RGBLIGHT/RGB_MATRIX handlers automatically; define those
# in config.h if the board has that lighting.
OPT_DEFS += -DKEEBSCREEN_ENABLE -DVIA_CUSTOM_LIGHTING_ENABLE
