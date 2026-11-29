// SPDX-License-Identifier: GPL-2.0-or-later
//
// KeebScreen firmware module, see keebscreen.h and docs/protocol.md.

#include <string.h>

#include "quantum.h"
#include "oled_driver.h"
#include "raw_hid.h"
#include "via.h"

#include "keebscreen.h"
#include "keebscreen_internal.h"
#include "keebscreen_storage.h"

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

// Storage: a flash region the board reserves for KeebScreen (sector 0 is the
// header, then one sector per slot). Without it, slots live in RAM only.
#ifdef KEEBSCREEN_STORAGE_OFFSET
#    ifndef KEEBSCREEN_STORAGE_SIZE
#        error "keebscreen: define KEEBSCREEN_STORAGE_SIZE together with KEEBSCREEN_STORAGE_OFFSET"
#    endif
#    define KS_STORAGE 1
#    if !defined(QMK_MCU_SERIES_RP2040) && !defined(KEEBSCREEN_TEST)
#        error "keebscreen: storage is only implemented for the RP2040 (keebscreen_flash_rp2040.c)"
#    endif
#    ifndef KEEBSCREEN_SLOT_COUNT
#        define KEEBSCREEN_SLOT_COUNT 8
#    endif
_Static_assert((KEEBSCREEN_SLOT_COUNT + 1) * 4096 <= (KEEBSCREEN_STORAGE_SIZE), "KEEBSCREEN_STORAGE_SIZE must hold a header sector plus one sector per slot");
_Static_assert(KS_FRAME_SIZE + 256 <= 4096, "a frame plus its record must fit in a 4 KiB sector");
#else
#    define KS_STORAGE 0
#    ifndef KEEBSCREEN_SLOT_COUNT
#        define KEEBSCREEN_SLOT_COUNT 1
#    endif
#endif
_Static_assert(KEEBSCREEN_SLOT_COUNT >= 1 && KEEBSCREEN_SLOT_COUNT <= 16, "KEEBSCREEN_SLOT_COUNT must be 1..16");

#define KS_SLOT_COUNT KEEBSCREEN_SLOT_COUNT
#define KS_SLOT_SIZE KS_FRAME_SIZE // one frame per slot
#define KS_MAX_CHUNK 20
#define KS_PIXEL_FORMAT_SSD1306 0x01
#define KS_CAP_STORAGE 0x0001
#define KS_CAP_LAYER_MAP 0x0004

#define KS_REPORT_SIZE 32

enum ks_offset { KS_VIA_CMD = 0, KS_CHANNEL = 1, KS_CMD = 2, KS_STATUS = 3, KS_SEQ = 4, KS_PAYLOAD = 5 };

enum ks_command {
    KS_GET_INFO      = 0x01,
    KS_WRITE_CHUNK   = 0x02,
    KS_COMMIT        = 0x03,
    KS_SET_MODE      = 0x04,
    KS_READ_CHUNK    = 0x05,
    KS_ERASE_STORAGE = 0x08,
    KS_GET_LAYER_MAP = 0x09,
    KS_SET_LAYER_MAP = 0x0A,
};

#define KS_COMMIT_PERSIST 0x01
#define KS_COMMIT_SHOW 0x02
#define KS_SET_MODE_PERSIST 0x01
#define KS_SET_LAYER_PERSIST 0x01
#define KS_SOURCE_RAM 0x00
#define KS_SOURCE_STORAGE 0x01
// Payload offset of the write report (written, ms) in COMMIT/SET_MODE/ERASE
// responses: bytes 26..28 of the report.
#define KS_WRITE_REPORT 21

static uint8_t staging[KS_SLOT_SIZE];
// RAM copy of each slot: what SLOT mode shows. Loaded from storage at
// power-up, replaced by COMMIT.
static uint8_t slot_data[KS_SLOT_COUNT][KS_SLOT_SIZE];
static bool    slot_valid[KS_SLOT_COUNT];
// What SET_MODE/COMMIT/the startup choice asked for.
static uint8_t mode        = KS_MODE_FIRMWARE;
static uint8_t active_slot = 0;
// Slot of layers 1..15 (KS_NO_SLOT: none; layer 0 never has one, it shows
// the base image), loaded from storage at power-up.
static uint8_t layer_map[KS_LAYER_MAP_SIZE];
// Highest active layer at the last OLED task (0xFF: not seen yet).
static uint8_t last_layer = 0xFF;
// Slot shown because of the layer, over `mode`, until the next mode change.
static uint8_t layer_slot = KS_NO_SLOT;
// What the screen showed at the last OLED task.
static uint8_t shown_mode = KS_MODE_FIRMWARE;
static uint8_t shown_slot = 0;
// The OLED buffer still holds content from the previous mode.
static bool needs_clear = false;
static bool initialized = false;

uint16_t ks_crc16_ccitt_false(const uint8_t *p, uint32_t n) {
    uint16_t crc = 0xFFFF;
    while (n--) {
        crc ^= (uint16_t)(*p++) << 8;
        for (uint8_t i = 0; i < 8; i++) {
            crc = (crc & 0x8000) ? (uint16_t)((crc << 1) ^ 0x1021) : (uint16_t)(crc << 1);
        }
    }
    return crc;
}

uint32_t ks_crc32_iso_hdlc(const uint8_t *p, uint32_t n) {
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

// An explicit mode change wins over the layer's image until the layer
// changes again.
static void set_mode(uint8_t new_mode, uint8_t slot) {
    mode        = new_mode;
    active_slot = slot;
    layer_slot  = KS_NO_SLOT;
    needs_clear = true;
    oled_on(); // wake the panel if OLED_TIMEOUT blanked it
}

static uint8_t highest_layer(void) {
    return get_highest_layer(layer_state | default_layer_state);
}

static bool storage_available(void) {
    return KS_STORAGE && ks_storage_available();
}

// Loads stored slots and the startup choice. Runs on the first OLED task or
// raw HID packet, before the keymap draws anything.
static void ensure_init(void) {
    if (initialized) return;
    initialized = true;
    memset(layer_map, KS_NO_SLOT, sizeof(layer_map));
#if KS_STORAGE
    ks_geometry_t g = {
        .width        = KEEBSCREEN_WIDTH,
        .height       = KEEBSCREEN_HEIGHT,
        .pixel_format = KS_PIXEL_FORMAT_SSD1306,
        .slot_count   = KS_SLOT_COUNT,
        .frame_size   = KS_FRAME_SIZE,
    };
    if (!ks_storage_init(KEEBSCREEN_STORAGE_OFFSET, KEEBSCREEN_STORAGE_SIZE, &g)) return;
    for (uint8_t i = 0; i < KS_SLOT_COUNT; i++) {
        const uint8_t *frame = ks_storage_slot(i);
        if (frame) {
            memcpy(slot_data[i], frame, KS_SLOT_SIZE);
            slot_valid[i] = true;
        }
    }
    memcpy(layer_map, ks_storage_layer_map(), sizeof(layer_map));
    uint8_t boot = ks_storage_boot_mode();
    if (boot != KS_MODE_FIRMWARE) set_mode(boot, ks_storage_boot_slot());
#endif
}

#if KS_STORAGE
static void write_report(uint8_t *p, const ks_write_result_t *r) {
    p[KS_WRITE_REPORT] = r->written ? 1 : 0;
    put_u16(&p[KS_WRITE_REPORT + 1], r->ms);
}
#endif

static uint8_t handle_get_info(uint8_t *p) {
    bool storage = storage_available();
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
    put_u16(&p[14], KS_CAP_LAYER_MAP | (storage ? KS_CAP_STORAGE : 0));
    p[16] = KEEBSCREEN_VERSION_MAJOR;
    p[17] = KEEBSCREEN_VERSION_MINOR;
    p[18] = KEEBSCREEN_VERSION_PATCH;
    p[19] = mode;
    p[20] = active_slot;
#if KS_STORAGE
    if (storage) {
        p[21] = ks_storage_boot_mode();
        p[22] = ks_storage_boot_slot();
        put_u16(&p[23], ks_storage_stored_mask());
        put_u16(&p[25], ks_storage_last_write_ms());
    }
#endif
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
    if (ks_crc16_ccitt_false(&p[7], len) != crc) return KS_CRC_MISMATCH;
    memcpy(&staging[offset], &p[7], len);
    return KS_OK;
}

static uint8_t handle_commit(uint8_t *p) {
    uint8_t  slot   = p[0];
    uint32_t length = get_u24(&p[1]);
    uint32_t crc    = get_u32(&p[4]);
    uint8_t  flags  = p[8];
    if (slot >= KS_SLOT_COUNT) return KS_BAD_SLOT;
    if (length == 0 || length > KS_SLOT_SIZE || length % KS_FRAME_SIZE != 0) return KS_BAD_LENGTH;
    // Unknown flags are refused so a newer host never believes an option it
    // relies on was applied.
    uint8_t known = KS_COMMIT_SHOW | (storage_available() ? KS_COMMIT_PERSIST : 0);
    if (flags & ~known) return KS_UNSUPPORTED;
    if (ks_crc32_iso_hdlc(staging, length) != crc) return KS_CRC_MISMATCH;
    memcpy(slot_data[slot], staging, length);
    slot_valid[slot] = true;
#if KS_STORAGE
    if (flags & KS_COMMIT_PERSIST) {
        // Only on explicit request: a preview never touches the flash.
        ks_write_result_t r;
        uint8_t           status = ks_storage_save_slot(slot, slot_data[slot], &r);
        write_report(p, &r);
        if (status != KS_OK) return status;
    }
#endif
    if (flags & KS_COMMIT_SHOW) {
        set_mode(KS_MODE_SLOT, slot);
    } else if (mode == KS_MODE_SLOT && active_slot == slot) {
        needs_clear = true; // redraw the new content
    }
    return KS_OK;
}

static uint8_t handle_set_mode(uint8_t *p) {
    uint8_t new_mode = p[0];
    uint8_t slot     = p[1];
    // p[2..3] frame_ms: animations unsupported, every slot has one frame.
    uint8_t flags = p[4];
    uint8_t known = storage_available() ? KS_SET_MODE_PERSIST : 0;
    if (flags & ~known) return KS_UNSUPPORTED;
    switch (new_mode) {
        case KS_MODE_FIRMWARE:
        case KS_MODE_OFF:
            slot = active_slot;
            break;
        case KS_MODE_SLOT:
            if (slot >= KS_SLOT_COUNT) return KS_BAD_SLOT;
            if (!slot_valid[slot]) return KS_EMPTY_SLOT;
            break;
        default:
            return KS_UNSUPPORTED;
    }
#if KS_STORAGE
    if (flags & KS_SET_MODE_PERSIST) {
        // The startup choice: SLOT needs the slot stored, not just in RAM.
        ks_write_result_t r;
        uint8_t           status = ks_storage_set_boot(new_mode, slot, &r);
        write_report(p, &r);
        if (status != KS_OK) return status;
    }
#endif
    set_mode(new_mode, slot);
    return KS_OK;
}

static uint8_t handle_read_chunk(uint8_t *p) {
    uint8_t  slot   = p[0];
    uint32_t offset = get_u24(&p[1]);
    uint8_t  len    = p[4];
    uint8_t  source = p[5];
    if (slot >= KS_SLOT_COUNT) return KS_BAD_SLOT;
    if (len == 0 || len > KS_MAX_CHUNK) return KS_BAD_LENGTH;
    if (offset + len > KS_SLOT_SIZE) return KS_OUT_OF_RANGE;
    const uint8_t *data = NULL;
    if (source == KS_SOURCE_RAM) {
        if (!slot_valid[slot]) return KS_EMPTY_SLOT;
        data = slot_data[slot];
#if KS_STORAGE
    } else if (source == KS_SOURCE_STORAGE && storage_available()) {
        data = ks_storage_slot(slot);
        if (!data) return KS_EMPTY_SLOT;
#endif
    } else {
        return KS_UNSUPPORTED;
    }
    memset(&p[5], 0, KS_REPORT_SIZE - KS_PAYLOAD - 5);
    put_u16(&p[5], ks_crc16_ccitt_false(&data[offset], len));
    memcpy(&p[7], &data[offset], len);
    return KS_OK;
}

static uint8_t handle_erase_storage(uint8_t *p) {
    // A key, so that a stray packet can't wipe the stored images.
    if (p[0] != 'E' || p[1] != 'R' || p[2] != 'A' || p[3] != 'S') return KS_UNSUPPORTED;
    if (!storage_available()) return KS_UNSUPPORTED;
#if KS_STORAGE
    ks_write_result_t r;
    uint8_t           status = ks_storage_erase(&r);
    write_report(p, &r);
    return status;
#else
    return KS_UNSUPPORTED;
#endif
}

// Slot shown because of the layer, if it holds something.
static uint8_t effective_layer_slot(void) {
    return layer_slot != KS_NO_SLOT && slot_valid[layer_slot] ? layer_slot : KS_NO_SLOT;
}

static uint8_t handle_get_layer_map(uint8_t *p) {
    memset(p, 0, KS_REPORT_SIZE - KS_PAYLOAD);
    p[0] = KS_LAYER_MAP_SIZE;
    p[1] = highest_layer();
    p[2] = effective_layer_slot();
    memcpy(&p[3], layer_map, KS_LAYER_MAP_SIZE);
    return KS_OK;
}

static uint8_t handle_set_layer_map(uint8_t *p) {
    uint8_t layer = p[0];
    uint8_t slot  = p[1];
    uint8_t flags = p[2];
    uint8_t known = storage_available() ? KS_SET_LAYER_PERSIST : 0;
    if (flags & ~known) return KS_UNSUPPORTED;
    // Layer 0 shows the base image: the startup choice (SET_MODE persist).
    if (layer == 0 || layer >= KS_LAYER_MAP_SIZE) return KS_OUT_OF_RANGE;
    if (slot != KS_NO_SLOT) {
        if (slot >= KS_SLOT_COUNT) return KS_BAD_SLOT;
        if (!slot_valid[slot]) return KS_EMPTY_SLOT;
    }
#if KS_STORAGE
    if (flags & KS_SET_LAYER_PERSIST) {
        // Only this entry changes in flash; RAM-only entries stay RAM-only.
        uint8_t map[KS_LAYER_MAP_SIZE];
        memcpy(map, ks_storage_layer_map(), sizeof(map));
        map[layer] = slot;
        ks_write_result_t r;
        uint8_t           status = ks_storage_set_layer_map(map, &r);
        write_report(p, &r);
        if (status != KS_OK) return status;
    }
#endif
    layer_map[layer] = slot;
    if (layer == last_layer) layer_slot = slot; // show the change right away
    return KS_OK;
}

bool keebscreen_raw_hid_receive(uint8_t *data, uint8_t length) {
    if (length < KS_REPORT_SIZE) return false;
    if (data[KS_VIA_CMD] != id_lighting_set_value && data[KS_VIA_CMD] != id_lighting_get_value) return false;
    if (data[KS_CHANNEL] != KEEBSCREEN_VIA_CHANNEL) return false;
    ensure_init();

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
        case KS_READ_CHUNK:
            status = handle_read_chunk(payload);
            break;
        case KS_ERASE_STORAGE:
            status = handle_erase_storage(payload);
            break;
        case KS_GET_LAYER_MAP:
            status = handle_get_layer_map(payload);
            break;
        case KS_SET_LAYER_MAP:
            status = handle_set_layer_map(payload);
            break;
        default:
            status = KS_UNKNOWN_COMMAND;
            break;
    }
    data[KS_STATUS] = status;
    return true;
}

bool keebscreen_oled_task(void) {
    ensure_init();
    // A new highest layer (layer_state | default_layer_state, so DF(n)
    // counts) brings its image; layer 0 or a layer without a slot shows the
    // base image (`mode`: the startup choice or the last Send/Reset).
    uint8_t layer = highest_layer();
    if (layer != last_layer) {
        last_layer = layer;
        layer_slot = layer > 0 && layer < KS_LAYER_MAP_SIZE ? layer_map[layer] : KS_NO_SLOT;
    }
    uint8_t show_mode = mode, show_slot = active_slot;
    uint8_t ls = effective_layer_slot();
    if (ls != KS_NO_SLOT) {
        show_mode = KS_MODE_SLOT;
        show_slot = ls;
    }
    if (show_mode != shown_mode || show_slot != shown_slot) {
        shown_mode  = show_mode;
        shown_slot  = show_slot;
        needs_clear = true;
    }
    if (needs_clear) {
        oled_clear();
        needs_clear = false;
    }
    switch (show_mode) {
        case KS_MODE_SLOT:
            // oled_write_raw() only marks changed bytes dirty: cheap to repeat.
            oled_set_cursor(0, 0);
            oled_write_raw((const char *)slot_data[show_slot], KS_FRAME_SIZE);
            return false;
        case KS_MODE_OFF:
            return false;
        default:
            return true;
    }
}

#ifdef KEEBSCREEN_TEST
// Host tests: forget everything held in RAM, as a power cycle would.
void keebscreen_test_reboot(void) {
    memset(staging, 0, sizeof(staging));
    memset(slot_data, 0, sizeof(slot_data));
    memset(slot_valid, 0, sizeof(slot_valid));
    mode        = KS_MODE_FIRMWARE;
    active_slot = 0;
    last_layer  = 0xFF;
    layer_slot  = KS_NO_SLOT;
    shown_mode  = KS_MODE_FIRMWARE;
    shown_slot  = 0;
    needs_clear = false;
    initialized = false;
}
#endif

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
