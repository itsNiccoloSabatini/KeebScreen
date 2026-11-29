// SPDX-License-Identifier: GPL-2.0-or-later
//
// KeebScreen storage, see keebscreen_storage.h and docs/protocol.md.

#include <string.h>

#include "keebscreen_flash.h"
#include "keebscreen_internal.h"
#include "keebscreen_storage.h"

#define KS_RECORD_SIZE 32
#define KS_RECORD_CRC 28 // CRC-32 of bytes 0..27, stored at 28..31

static const uint8_t header_magic[4] = {'K', 'S', 'H', 'D'};
static const uint8_t slot_magic[4]   = {'K', 'S', 'S', 'L'};

static bool          available;
static uint32_t      region;
static ks_geometry_t geo;
static uint16_t      stored;
static uint8_t       boot_mode;
static uint8_t       boot_slot;
static uint16_t      last_write_ms;

// RAM buffer for programming: the flash can't be read while it is written.
static uint8_t page[KS_FLASH_PAGE_SIZE];

static void put_u16(uint8_t *p, uint16_t v) {
    p[0] = v & 0xFF;
    p[1] = v >> 8;
}

static void put_u32(uint8_t *p, uint32_t v) {
    for (uint8_t i = 0; i < 4; i++)
        p[i] = (v >> (8 * i)) & 0xFF;
}

static uint32_t get_u32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static uint32_t header_offset(void) {
    return region;
}

static uint32_t slot_offset(uint8_t slot) {
    return region + KS_FLASH_SECTOR_SIZE * (1u + slot);
}

// Fields common to both records: magic, format, size, geometry.
static void record_init(uint8_t *r, const uint8_t *magic) {
    memset(r, 0, KS_RECORD_SIZE);
    memcpy(r, magic, 4);
    r[4] = KS_STORAGE_FORMAT;
    r[5] = KS_RECORD_SIZE;
    put_u16(&r[6], geo.width);
    put_u16(&r[8], geo.height);
    r[10] = geo.pixel_format;
    put_u16(&r[12], geo.frame_size);
}

static void record_seal(uint8_t *r) {
    put_u32(&r[KS_RECORD_CRC], ks_crc32_iso_hdlc(r, KS_RECORD_CRC));
}

static void header_record(uint8_t *r, uint8_t mode, uint8_t slot) {
    record_init(r, header_magic);
    r[11] = geo.slot_count;
    r[14] = mode;
    r[15] = slot;
    record_seal(r);
}

static void slot_record(uint8_t *r, uint8_t slot, const uint8_t *frame) {
    record_init(r, slot_magic);
    r[11] = slot;
    put_u32(&r[16], ks_crc32_iso_hdlc(frame, geo.frame_size));
    record_seal(r);
}

// A record written by this format with this geometry, intact.
static bool record_ok(const uint8_t *r, const uint8_t *magic) {
    uint8_t expect[KS_RECORD_SIZE];
    record_init(expect, magic);
    return memcmp(r, expect, 11) == 0 && memcmp(&r[12], &expect[12], 2) == 0 && get_u32(&r[KS_RECORD_CRC]) == ks_crc32_iso_hdlc(r, KS_RECORD_CRC);
}

static bool slot_valid(uint8_t slot) {
    const uint8_t *r = ks_flash_read(slot_offset(slot));
    if (!record_ok(r, slot_magic) || r[11] != slot) return false;
    const uint8_t *data = ks_flash_read(slot_offset(slot) + KS_FLASH_PAGE_SIZE);
    return get_u32(&r[16]) == ks_crc32_iso_hdlc(data, geo.frame_size);
}

// Reads the header; anything unusable means "keymap default at startup".
static void load_header(void) {
    const uint8_t *r = ks_flash_read(header_offset());
    boot_mode        = KS_MODE_FIRMWARE;
    boot_slot        = 0;
    if (!record_ok(r, header_magic) || r[11] != geo.slot_count) return;
    uint8_t mode = r[14], slot = r[15];
    if (mode == KS_MODE_OFF) {
        boot_mode = KS_MODE_OFF;
    } else if (mode == KS_MODE_SLOT && slot < geo.slot_count && (stored & (1u << slot))) {
        boot_mode = KS_MODE_SLOT;
        boot_slot = slot;
    }
}

static bool header_valid(void) {
    const uint8_t *r = ks_flash_read(header_offset());
    return record_ok(r, header_magic) && r[11] == geo.slot_count;
}

static bool sector_blank(uint32_t offset) {
    const uint8_t *p = ks_flash_read(offset);
    for (uint32_t i = 0; i < KS_FLASH_SECTOR_SIZE; i++) {
        if (p[i] != 0xFF) return false;
    }
    return true;
}

// Programs `len` bytes from RAM at a page-aligned offset, one page at a time
// (pads the last page with 0xFF, the erased value).
static void program(uint32_t offset, const uint8_t *data, uint32_t len) {
    for (uint32_t done = 0; done < len; done += KS_FLASH_PAGE_SIZE) {
        uint32_t n = len - done < KS_FLASH_PAGE_SIZE ? len - done : KS_FLASH_PAGE_SIZE;
        memset(page, 0xFF, sizeof(page));
        memcpy(page, &data[done], n);
        ks_flash_program(offset + done, page, KS_FLASH_PAGE_SIZE);
    }
}

static void finish(ks_write_result_t *result, bool written, uint32_t start) {
    uint32_t ms = written ? ks_flash_now_ms() - start : 0;
    if (ms > 0xFFFF) ms = 0xFFFF;
    if (written) last_write_ms = (uint16_t)ms;
    if (result) {
        result->written = written;
        result->ms      = (uint16_t)ms;
    }
}

bool ks_storage_init(uint32_t offset, uint32_t size, const ks_geometry_t *geometry) {
    available     = false;
    stored        = 0;
    boot_mode     = KS_MODE_FIRMWARE;
    boot_slot     = 0;
    last_write_ms = 0;
    region        = offset;
    geo           = *geometry;
    if (geo.slot_count == 0 || geo.slot_count > 16) return false;
    if ((uint32_t)(geo.slot_count + 1) * KS_FLASH_SECTOR_SIZE > size) return false;
    if (geo.frame_size == 0 || geo.frame_size + KS_FLASH_PAGE_SIZE > KS_FLASH_SECTOR_SIZE) return false;
    if (!ks_flash_init(offset, size)) return false;
    available = true;
    for (uint8_t i = 0; i < geo.slot_count; i++) {
        if (slot_valid(i)) stored |= 1u << i;
    }
    load_header();
    return true;
}

bool ks_storage_available(void) {
    return available;
}

uint16_t ks_storage_stored_mask(void) {
    return stored;
}

const uint8_t *ks_storage_slot(uint8_t slot) {
    if (!available || slot >= geo.slot_count || !(stored & (1u << slot))) return NULL;
    return ks_flash_read(slot_offset(slot) + KS_FLASH_PAGE_SIZE);
}

uint8_t ks_storage_boot_mode(void) {
    return boot_mode;
}

uint8_t ks_storage_boot_slot(void) {
    return boot_slot;
}

uint16_t ks_storage_last_write_ms(void) {
    return last_write_ms;
}

uint8_t ks_storage_save_slot(uint8_t slot, const uint8_t *frame, ks_write_result_t *result) {
    finish(result, false, 0);
    if (!available) return KS_UNSUPPORTED;
    if (slot >= geo.slot_count) return KS_BAD_SLOT;

    uint8_t record[KS_RECORD_SIZE];
    slot_record(record, slot, frame);
    uint32_t off = slot_offset(slot);
    if ((stored & (1u << slot)) && memcmp(ks_flash_read(off), record, KS_RECORD_SIZE) == 0 && memcmp(ks_flash_read(off + KS_FLASH_PAGE_SIZE), frame, geo.frame_size) == 0) {
        return KS_OK; // identical: spare the flash
    }

    uint32_t start = ks_flash_now_ms();
    stored &= ~(1u << slot);
    ks_flash_erase_sector(off);
    // Data first, record last: until the record is complete the slot is empty.
    program(off + KS_FLASH_PAGE_SIZE, frame, geo.frame_size);
    program(off, record, KS_RECORD_SIZE);
    finish(result, true, start);

    bool ok = slot_valid(slot);
    if (ok) stored |= 1u << slot;
    load_header(); // the startup slot may have been this one
    return ok ? KS_OK : KS_STORAGE_ERROR;
}

uint8_t ks_storage_set_boot(uint8_t mode, uint8_t slot, ks_write_result_t *result) {
    finish(result, false, 0);
    if (!available) return KS_UNSUPPORTED;
    switch (mode) {
        case KS_MODE_FIRMWARE:
        case KS_MODE_OFF:
            slot = 0;
            break;
        case KS_MODE_SLOT:
            if (slot >= geo.slot_count) return KS_BAD_SLOT;
            if (!(stored & (1u << slot))) return KS_EMPTY_SLOT;
            break;
        default:
            return KS_UNSUPPORTED;
    }

    uint8_t record[KS_RECORD_SIZE];
    header_record(record, mode, slot);
    const uint8_t *cur = ks_flash_read(header_offset());
    // No header already means "keymap default": nothing to write.
    bool same = memcmp(cur, record, KS_RECORD_SIZE) == 0 || (mode == KS_MODE_FIRMWARE && !header_valid());
    if (same) {
        load_header();
        return KS_OK;
    }

    uint32_t start = ks_flash_now_ms();
    ks_flash_erase_sector(header_offset());
    program(header_offset(), record, KS_RECORD_SIZE);
    finish(result, true, start);

    load_header();
    if (memcmp(ks_flash_read(header_offset()), record, KS_RECORD_SIZE) != 0) return KS_STORAGE_ERROR;
    return KS_OK;
}

uint8_t ks_storage_erase(ks_write_result_t *result) {
    finish(result, false, 0);
    if (!available) return KS_UNSUPPORTED;
    uint32_t start   = ks_flash_now_ms();
    bool     written = false;
    // Header first: from here on the keyboard starts with the default image.
    for (uint8_t s = 0; s <= geo.slot_count; s++) {
        uint32_t off = region + KS_FLASH_SECTOR_SIZE * s;
        if (s > 0) stored &= ~(1u << (s - 1));
        if (!sector_blank(off)) {
            if (s == 0) boot_mode = KS_MODE_FIRMWARE;
            ks_flash_erase_sector(off);
            written = true;
        }
    }
    finish(result, written, start);
    boot_mode = KS_MODE_FIRMWARE;
    boot_slot = 0;
    for (uint8_t s = 0; s <= geo.slot_count; s++) {
        if (!sector_blank(region + KS_FLASH_SECTOR_SIZE * s)) return KS_STORAGE_ERROR;
    }
    return KS_OK;
}
