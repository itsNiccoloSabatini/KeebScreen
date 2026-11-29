// SPDX-License-Identifier: GPL-2.0-or-later
//
// Definitions shared by the KeebScreen module's source files (not part of the
// keymap API, see keebscreen.h for that).

#pragma once

#include <stdint.h>

enum ks_status {
    KS_OK              = 0x00,
    KS_UNKNOWN_COMMAND = 0x01,
    KS_BAD_LENGTH      = 0x02,
    KS_BAD_SLOT        = 0x03,
    KS_OUT_OF_RANGE    = 0x04,
    KS_CRC_MISMATCH    = 0x05,
    KS_BUSY            = 0x06,
    KS_UNSUPPORTED     = 0x07,
    KS_STORAGE_ERROR   = 0x08,
    KS_EMPTY_SLOT      = 0x09,
};

enum ks_mode { KS_MODE_FIRMWARE = 0x00, KS_MODE_OFF = 0x01, KS_MODE_SLOT = 0x02 };

uint16_t ks_crc16_ccitt_false(const uint8_t *p, uint32_t n);
uint32_t ks_crc32_iso_hdlc(const uint8_t *p, uint32_t n);
