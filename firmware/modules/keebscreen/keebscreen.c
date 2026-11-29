// SPDX-License-Identifier: GPL-2.0-or-later
//
// KeebScreen firmware module, see keebscreen.h and docs/protocol.md.

#include <string.h>

#include "quantum.h"
#include "oled_driver.h"
#include "raw_hid.h"
#include "via.h"

#include "keebscreen.h"

#ifndef OLED_ENABLE
#    error "keebscreen needs OLED_ENABLE = yes"
#endif
#ifndef VIA_ENABLE
#    error "keebscreen needs VIA_ENABLE = yes"
#endif
#if VIA_PROTOCOL_VERSION >= 0x000C
// Upstream QMK routes custom values through via_custom_value_command_kb().
#    error "keebscreen only supports vial-qmk (VIA protocol 9) for now"
#endif

// Buffer layout the module writes with oled_write_raw(): QMK's logical
// buffer, after OLED_ROTATION_*. With OLED_ROTATION_90/270, set these to the
// panel's height/width (swapped).
#ifndef KEEBSCREEN_WIDTH
#    define KEEBSCREEN_WIDTH OLED_DISPLAY_WIDTH
#endif
#ifndef KEEBSCREEN_HEIGHT
#    define KEEBSCREEN_HEIGHT OLED_DISPLAY_HEIGHT
#endif
// Extra rotation the host must apply. QMK's OLED driver already compensates
// OLED_ROTATION_*, so this is 0 unless the panel is mounted unusually.
#ifndef KEEBSCREEN_ROTATION
#    define KEEBSCREEN_ROTATION 0
#endif

#define KS_FRAME_SIZE (KEEBSCREEN_WIDTH * ((KEEBSCREEN_HEIGHT + 7) / 8))
_Static_assert(KS_FRAME_SIZE == OLED_MATRIX_SIZE, "KEEBSCREEN_WIDTH x KEEBSCREEN_HEIGHT must match the OLED buffer");

// Phase 1a: one RAM slot holding one frame.
#define KS_SLOT_COUNT 1
#define KS_SLOT_SIZE KS_FRAME_SIZE
#define KS_MAX_CHUNK 20
#define KS_PIXEL_FORMAT_SSD1306 0x01
#define KS_CAPABILITIES 0x0000

#define KS_REPORT_SIZE 32

enum ks_offset { KS_VIA_CMD = 0, KS_CHANNEL = 1, KS_CMD = 2, KS_STATUS = 3, KS_SEQ = 4, KS_PAYLOAD = 5 };

enum ks_command { KS_GET_INFO = 0x01, KS_WRITE_CHUNK = 0x02, KS_COMMIT = 0x03, KS_SET_MODE = 0x04 };

enum ks_status {
    KS_OK              = 0x00,
    KS_UNKNOWN_COMMAND = 0x01,
    KS_BAD_LENGTH      = 0x02,
    KS_BAD_SLOT        = 0x03,
    KS_OUT_OF_RANGE    = 0x04,
    KS_CRC_MISMATCH    = 0x05,
    KS_UNSUPPORTED     = 0x07,
    KS_EMPTY_SLOT      = 0x09,
};

enum ks_mode { KS_MODE_FIRMWARE = 0x00, KS_MODE_OFF = 0x01, KS_MODE_SLOT = 0x02 };

#define KS_COMMIT_PERSIST 0x01
#define KS_COMMIT_SHOW 0x02
#define KS_SET_MODE_PERSIST 0x01

static uint8_t staging[KS_SLOT_SIZE];
static uint8_t slot_data[KS_SLOT_COUNT][KS_SLOT_SIZE];
static bool    slot_valid[KS_SLOT_COUNT];
static uint8_t mode        = KS_MODE_FIRMWARE;
static uint8_t active_slot = 0;
// The OLED buffer still holds content from the previous mode.
static bool needs_clear = false;

static uint16_t crc16_ccitt_false(const uint8_t *p, uint8_t n) {
    uint16_t crc = 0xFFFF;
    while (n--) {
        crc ^= (uint16_t)(*p++) << 8;
        for (uint8_t i = 0; i < 8; i++) {
            crc = (crc & 0x8000) ? (uint16_t)((crc << 1) ^ 0x1021) : (uint16_t)(crc << 1);
        }
    }
    return crc;
}

static uint32_t crc32_iso_hdlc(const uint8_t *p, uint32_t n) {
    uint32_t crc = 0xFFFFFFFF;
    while (n--) {
        crc ^= *p++;
        for (uint8_t i = 0; i < 8; i++) {
            crc = (crc & 1) ? (crc >> 1) ^ 0xEDB88320 : crc >> 1;
        }
    }
    return ~crc;
}

static uint16_t get_u16(const uint8_t *p) {
    return (uint16_t)(p[0] | (p[1] << 8));
}

static uint32_t get_u24(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16);
}

static uint32_t get_u32(const uint8_t *p) {
    return get_u24(p) | ((uint32_t)p[3] << 24);
}

static void put_u16(uint8_t *p, uint16_t v) {
    p[0] = v & 0xFF;
    p[1] = v >> 8;
}

static void put_u32(uint8_t *p, uint32_t v) {
    for (uint8_t i = 0; i < 4; i++) {
        p[i] = (v >> (8 * i)) & 0xFF;
    }
}

static void set_mode(uint8_t new_mode, uint8_t slot) {
    mode        = new_mode;
    active_slot = slot;
    needs_clear = true;
    oled_on(); // wake the panel if OLED_TIMEOUT blanked it
}

static uint8_t handle_get_info(uint8_t *p) {
    memset(p, 0, KS_REPORT_SIZE - KS_PAYLOAD);
    p[0] = KEEBSCREEN_PROTO_MAJOR;
    p[1] = KEEBSCREEN_PROTO_MINOR;
    put_u16(&p[2], KEEBSCREEN_WIDTH);
    put_u16(&p[4], KEEBSCREEN_HEIGHT);
    p[6] = KEEBSCREEN_ROTATION;
    p[7] = KS_PIXEL_FORMAT_SSD1306;
    p[8] = KS_SLOT_COUNT;
    put_u32(&p[9], KS_SLOT_SIZE);
    p[13] = KS_MAX_CHUNK;
    put_u16(&p[14], KS_CAPABILITIES);
    p[16] = KEEBSCREEN_VERSION_MAJOR;
    p[17] = KEEBSCREEN_VERSION_MINOR;
    p[18] = KEEBSCREEN_VERSION_PATCH;
    p[19] = mode;
    p[20] = active_slot;
    return KS_OK;
}

static uint8_t handle_write_chunk(const uint8_t *p) {
    uint8_t  slot   = p[0];
    uint32_t offset = get_u24(&p[1]);
    uint8_t  len    = p[4];
    uint16_t crc    = get_u16(&p[5]);
    if (slot >= KS_SLOT_COUNT) return KS_BAD_SLOT;
    if (len == 0 || len > KS_MAX_CHUNK) return KS_BAD_LENGTH;
    if (offset + len > KS_SLOT_SIZE) return KS_OUT_OF_RANGE;
    if (crc16_ccitt_false(&p[7], len) != crc) return KS_CRC_MISMATCH;
    memcpy(&staging[offset], &p[7], len);
    return KS_OK;
}

static uint8_t handle_commit(const uint8_t *p) {
    uint8_t  slot   = p[0];
    uint32_t length = get_u24(&p[1]);
    uint32_t crc    = get_u32(&p[4]);
    uint8_t  flags  = p[8];
    if (slot >= KS_SLOT_COUNT) return KS_BAD_SLOT;
    if (length == 0 || length > KS_SLOT_SIZE || length % KS_FRAME_SIZE != 0) return KS_BAD_LENGTH;
    // No persistent storage in this version; unknown flags are refused so a
    // newer host never believes an option it relies on was applied.
    if (flags & ~KS_COMMIT_SHOW) return KS_UNSUPPORTED;
    if (crc32_iso_hdlc(staging, length) != crc) return KS_CRC_MISMATCH;
    memcpy(slot_data[slot], staging, length);
    slot_valid[slot] = true;
    if (flags & KS_COMMIT_SHOW) {
        set_mode(KS_MODE_SLOT, slot);
    } else if (mode == KS_MODE_SLOT && active_slot == slot) {
        needs_clear = true; // redraw the new content
    }
    return KS_OK;
}

static uint8_t handle_set_mode(const uint8_t *p) {
    uint8_t new_mode = p[0];
    uint8_t slot     = p[1];
    // p[2..3] frame_ms: animations unsupported, every slot has one frame.
    uint8_t flags = p[4];
    if (flags != 0) return KS_UNSUPPORTED; // bit 0 = persist: no storage yet
    switch (new_mode) {
        case KS_MODE_FIRMWARE:
        case KS_MODE_OFF:
            set_mode(new_mode, active_slot);
            return KS_OK;
        case KS_MODE_SLOT:
            if (slot >= KS_SLOT_COUNT) return KS_BAD_SLOT;
            if (!slot_valid[slot]) return KS_EMPTY_SLOT;
            set_mode(new_mode, slot);
            return KS_OK;
        default:
            return KS_UNSUPPORTED;
    }
}

bool keebscreen_raw_hid_receive(uint8_t *data, uint8_t length) {
    if (length < KS_REPORT_SIZE) return false;
    if (data[KS_VIA_CMD] != id_lighting_set_value && data[KS_VIA_CMD] != id_lighting_get_value) return false;
    if (data[KS_CHANNEL] != KEEBSCREEN_VIA_CHANNEL) return false;

    uint8_t *payload = &data[KS_PAYLOAD];
    uint8_t  status;
    switch (data[KS_CMD]) {
        case KS_GET_INFO:
            status = handle_get_info(payload);
            break;
        case KS_WRITE_CHUNK:
            status = handle_write_chunk(payload);
            break;
        case KS_COMMIT:
            status = handle_commit(payload);
            break;
        case KS_SET_MODE:
            status = handle_set_mode(payload);
            break;
        default:
            status = KS_UNKNOWN_COMMAND;
            break;
    }
    data[KS_STATUS] = status;
    return true;
}

bool keebscreen_oled_task(void) {
    if (needs_clear) {
        oled_clear();
        needs_clear = false;
    }
    switch (mode) {
        case KS_MODE_SLOT:
            // oled_write_raw() only marks changed bytes dirty: cheap to repeat.
            oled_set_cursor(0, 0);
            oled_write_raw((const char *)slot_data[active_slot], KS_FRAME_SIZE);
            return false;
        case KS_MODE_OFF:
            return false;
        default:
            return true;
    }
}

#ifndef KEEBSCREEN_CUSTOM_RAW_HID_KB
void raw_hid_receive_kb(uint8_t *data, uint8_t length) {
    if (keebscreen_raw_hid_receive(data, length)) return;
    // Same as via.c's weak default, except for lighting commands when a
    // built-in lighting handler already answered them.
#    if defined(VIA_QMK_BACKLIGHT_ENABLE) || defined(VIA_QMK_RGBLIGHT_ENABLE) || defined(VIALRGB_ENABLE) || defined(VIA_QMK_RGB_MATRIX_ENABLE)
    if (data[0] == id_lighting_set_value || data[0] == id_lighting_get_value || data[0] == id_lighting_save) return;
#    endif
    data[0] = id_unhandled;
}
#endif
