# SPDX-License-Identifier: GPL-2.0-or-later
VIA_ENABLE = yes
VIAL_ENABLE = yes
# As stock: no unlock combo, the keyboard is always unlocked for Vial.
VIAL_INSECURE = yes

# KeebScreen display module (live preview over raw HID, RAM only).
# Path relative to firmware/vial-qmk, where `just fw` runs make.
KEEBSCREEN_MODULE_DIR ?= ../modules/keebscreen
include $(KEEBSCREEN_MODULE_DIR)/keebscreen.mk
