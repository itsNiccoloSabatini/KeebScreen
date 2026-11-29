// SPDX-License-Identifier: GPL-2.0-or-later
//
// Host tests for the KeebScreen module: raw HID packets in, OLED buffer and
// fake flash out. Built twice by the Makefile: with a storage region (as on
// khor_mtt) and RAM-only.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "fake_flash.h"
#include "keebscreen.h"
#include "keebscreen_internal.h"
#include "quantum.h"
#include "via.h"

void keebscreen_test_reboot(void);

// ---- fake OLED ---------------------------------------------------------------

#define FRAME 512
static uint8_t screen[FRAME];
static int     cursor;

void oled_on(void) {}
void oled_clear(void) {
    memset(screen, 0, sizeof(screen));
    cursor = 0;
}
void oled_set_cursor(uint8_t col, uint8_t line) {
    cursor = line * 128 + col * 6;
}
void oled_write_raw(const char *data, uint16_t size) {
    memcpy(&screen[cursor], data, size);
}

// ---- fake layers (QMK action_layer) -------------------------------------------

layer_state_t layer_state;
layer_state_t default_layer_state = 1;

uint8_t get_highest_layer(layer_state_t state) {
    for (int l = 31; l > 0; l--) {
        if (state & (1u << l)) return (uint8_t)l;
    }
    return 0;
}

// MO(layer) held (or released with 0).
static __attribute__((unused)) void hold_layer(uint8_t layer) {
    layer_state = layer ? 1u << layer : 0;
}

// What the user sees: the module's frame, or NULL when the keymap draws its
// default image (logo/placeholder).
static const uint8_t *shown(void) {
    return keebscreen_oled_task() ? NULL : screen;
}

// ---- tiny test framework -----------------------------------------------------

static int failures;
static int checks;

#define CHECK(cond)                                                                         \
    do {                                                                                    \
        checks++;                                                                           \
        if (!(cond)) {                                                                      \
            failures++;                                                                     \
            fprintf(stderr, "%s:%d: %s: CHECK(%s)\n", __FILE__, __LINE__, __func__, #cond); \
        }                                                                                   \
    } while (0)
#define CHECK_EQ(a, b) CHECK((long)(a) == (long)(b))

// ---- protocol helpers --------------------------------------------------------

enum { GET_INFO = 1, WRITE_CHUNK = 2, COMMIT = 3, SET_MODE = 4, READ_CHUNK = 5, ERASE_STORAGE = 8, GET_LAYER_MAP = 9, SET_LAYER_MAP = 10 };
enum { NONE = 0xFF };
enum { PERSIST = 1, SHOW = 2 };
enum { FIRMWARE = 0, OFF = 1, SLOT = 2 };

static uint8_t report[32];
static uint8_t seq;

static void put_u24(uint8_t *p, uint32_t v) {
    p[0] = v & 0xFF;
    p[1] = (v >> 8) & 0xFF;
    p[2] = (v >> 16) & 0xFF;
}

static uint16_t u16(const uint8_t *p) {
    return (uint16_t)(p[0] | p[1] << 8);
}

// Sends `report` (bytes 5.. already filled) and returns the status.
static uint8_t send(uint8_t cmd) {
    report[0] = cmd == GET_INFO || cmd == READ_CHUNK || cmd == GET_LAYER_MAP ? id_lighting_get_value : id_lighting_set_value;
    report[1] = KEEBSCREEN_VIA_CHANNEL;
    report[2] = cmd;
    report[3] = 0xFF;
    report[4] = ++seq;
    raw_hid_receive_kb(report, 32);
    CHECK_EQ(report[4], seq);
    return report[3];
}

static void clear(void) {
    memset(report, 0, sizeof(report));
}

static uint8_t get_info(void) {
    clear();
    return send(GET_INFO);
}

static uint8_t upload(uint8_t slot, const uint8_t *frame, uint8_t flags) {
    for (uint32_t off = 0; off < FRAME; off += 20) {
        uint8_t len = FRAME - off < 20 ? (uint8_t)(FRAME - off) : 20;
        clear();
        report[5] = slot;
        put_u24(&report[6], off);
        report[9]    = len;
        uint16_t crc = ks_crc16_ccitt_false(&frame[off], len);
        report[10]   = crc & 0xFF;
        report[11]   = crc >> 8;
        memcpy(&report[12], &frame[off], len);
        uint8_t st = send(WRITE_CHUNK);
        if (st != KS_OK) return st;
    }
    clear();
    report[5] = slot;
    put_u24(&report[6], FRAME);
    uint32_t crc = ks_crc32_iso_hdlc(frame, FRAME);
    for (int i = 0; i < 4; i++)
        report[9 + i] = (crc >> (8 * i)) & 0xFF;
    report[13] = flags;
    return send(COMMIT);
}

static uint8_t set_mode(uint8_t mode, uint8_t slot, uint8_t flags) {
    clear();
    report[5] = mode;
    report[6] = slot;
    report[9] = flags;
    return send(SET_MODE);
}

static uint8_t set_layer(uint8_t layer, uint8_t slot, uint8_t flags) {
    clear();
    report[5] = layer;
    report[6] = slot;
    report[7] = flags;
    return send(SET_LAYER_MAP);
}

// GET_LAYER_MAP: slot of `layer` (NONE), and the active layer in *active.
static __attribute__((unused)) uint8_t layer_slot_of(uint8_t layer, uint8_t *active) {
    clear();
    CHECK_EQ(send(GET_LAYER_MAP), KS_OK);
    CHECK_EQ(report[5], 16);
    if (active) *active = report[6];
    return report[8 + layer];
}

static uint8_t erase_storage(const char *key) {
    clear();
    memcpy(&report[5], key, 4);
    return send(ERASE_STORAGE);
}

// Reads a whole slot back with READ_CHUNK.
static uint8_t read_slot(uint8_t slot, uint8_t source, uint8_t *out) {
    for (uint32_t off = 0; off < FRAME; off += 20) {
        uint8_t len = FRAME - off < 20 ? (uint8_t)(FRAME - off) : 20;
        clear();
        report[5] = slot;
        put_u24(&report[6], off);
        report[9]  = len;
        report[10] = source;
        uint8_t st = send(READ_CHUNK);
        if (st != KS_OK) return st;
        CHECK_EQ(u16(&report[10]), ks_crc16_ccitt_false(&report[12], len));
        memcpy(&out[off], &report[12], len);
    }
    return KS_OK;
}

// Write report of COMMIT/SET_MODE/ERASE_STORAGE: bytes 26 (written), 27..28 (ms).
static __attribute__((unused)) bool written(void) {
    return report[26] == 1;
}

static void frame_pattern(uint8_t *f, uint8_t seed) {
    for (int i = 0; i < FRAME; i++)
        f[i] = (uint8_t)(i * 7 + seed * 31 + 1);
}

static __attribute__((unused)) void power_cycle(void) {
    fake_flash_power_on();
    keebscreen_test_reboot();
}

static void fresh(void) {
    fake_flash_reset();
    keebscreen_test_reboot();
    hold_layer(0);
}

// ---- tests: protocol (both builds) --------------------------------------------

static void test_checksums(void) {
    const uint8_t s[] = "123456789";
    CHECK_EQ(ks_crc16_ccitt_false(s, 9), 0x29B1);
    CHECK_EQ(ks_crc32_iso_hdlc(s, 9), 0xCBF43926u);
}

static void test_preview_never_touches_flash(void) {
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 1);
    CHECK(shown() == NULL);
    CHECK_EQ(upload(0, f, SHOW), KS_OK);
    CHECK(shown() && memcmp(shown(), f, FRAME) == 0);
    CHECK_EQ(set_mode(FIRMWARE, 0, 0), KS_OK);
    CHECK(shown() == NULL);
    CHECK_EQ(set_mode(SLOT, 0, 0), KS_OK);
    CHECK(shown() && memcmp(shown(), f, FRAME) == 0);
    CHECK_EQ(fake_erases + fake_programs, 0);
    // RAM only: a power cycle brings the default image back.
    power_cycle();
    CHECK(shown() == NULL);
}

static void test_errors(void) {
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 2);
    CHECK_EQ(upload(0, f, 0x80), KS_UNSUPPORTED); // unknown flag
    CHECK_EQ(set_mode(SLOT, 0, 0), KS_EMPTY_SLOT);
    CHECK_EQ(set_mode(SLOT, 16, 0), KS_BAD_SLOT);
    CHECK_EQ(set_mode(7, 0, 0), KS_UNSUPPORTED);
    CHECK_EQ(set_mode(FIRMWARE, 0, 0x80), KS_UNSUPPORTED);
    CHECK_EQ(erase_storage("NOPE"), KS_UNSUPPORTED);
    clear();
    CHECK_EQ(send(0x42), KS_UNKNOWN_COMMAND);
    uint8_t out[FRAME];
    CHECK_EQ(read_slot(0, 0, out), KS_EMPTY_SLOT);
    CHECK_EQ(read_slot(0, 9, out), KS_UNSUPPORTED);
    // Packets that aren't ours are left to VIA.
    clear();
    report[0] = 0x01;
    raw_hid_receive_kb(report, 32);
    CHECK_EQ(report[0], id_unhandled);
}

static void test_read_ram(void) {
    fresh();
    uint8_t f[FRAME], out[FRAME];
    frame_pattern(f, 3);
    CHECK_EQ(upload(0, f, 0), KS_OK);
    CHECK_EQ(read_slot(0, 0, out), KS_OK);
    CHECK(memcmp(out, f, FRAME) == 0);
}

#ifdef KEEBSCREEN_STORAGE_OFFSET

// ---- tests: storage -----------------------------------------------------------

static void test_info(void) {
    fresh();
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(report[5], 0);
    CHECK_EQ(report[6], 3);        // protocol 0.3
    CHECK_EQ(report[13], 8);       // slots
    CHECK_EQ(u16(&report[19]), 5); // persistent storage, layer images
    CHECK_EQ(report[26], FIRMWARE);
    CHECK_EQ(u16(&report[28]), 0);
    CHECK_EQ(u16(&report[30]), 0);
}

static void test_save_boot_and_read_back(void) {
    fresh();
    uint8_t f[FRAME], out[FRAME];
    frame_pattern(f, 4);
    CHECK_EQ(upload(3, f, SHOW | PERSIST), KS_OK);
    CHECK(written());
    CHECK_EQ(u16(&report[27]), 45 + 3); // erase + 2 data pages + record page
    CHECK_EQ(fake_erases, 1);
    // Saving doesn't change the startup image by itself.
    power_cycle();
    CHECK(shown() == NULL);

    CHECK_EQ(set_mode(SLOT, 3, PERSIST), KS_OK);
    CHECK(written());
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(report[26], SLOT);
    CHECK_EQ(report[27], 3);
    CHECK_EQ(u16(&report[28]), 1u << 3);
    CHECK_EQ(u16(&report[30]), 46);

    power_cycle();
    CHECK(shown() && memcmp(shown(), f, FRAME) == 0);
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(report[24], SLOT);    // mode
    CHECK_EQ(report[25], 3);       // active slot
    CHECK_EQ(u16(&report[30]), 0); // nothing written since power-up
    CHECK_EQ(read_slot(3, 1, out), KS_OK);
    CHECK(memcmp(out, f, FRAME) == 0);
    CHECK_EQ(read_slot(2, 1, out), KS_EMPTY_SLOT);
    // Stored slots are back in RAM after a power cycle.
    CHECK_EQ(read_slot(3, 0, out), KS_OK);
    CHECK(memcmp(out, f, FRAME) == 0);
}

static void test_identical_save_is_skipped(void) {
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 5);
    CHECK_EQ(upload(0, f, PERSIST), KS_OK);
    CHECK(written());
    CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_OK);
    unsigned erases = fake_erases, programs = fake_programs;
    CHECK_EQ(upload(0, f, PERSIST), KS_OK);
    CHECK(!written());
    CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_OK);
    CHECK(!written());
    CHECK_EQ(fake_erases, erases);
    CHECK_EQ(fake_programs, programs);
    // No header yet + "default at startup": nothing to write either.
    fresh();
    CHECK_EQ(set_mode(FIRMWARE, 0, PERSIST), KS_OK);
    CHECK(!written());
    CHECK_EQ(fake_erases, 0);
}

static void test_preview_keeps_stored_image(void) {
    fresh();
    uint8_t saved[FRAME], preview[FRAME];
    frame_pattern(saved, 6);
    frame_pattern(preview, 7);
    CHECK_EQ(upload(0, saved, PERSIST), KS_OK);
    CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_OK);
    unsigned erases = fake_erases, programs = fake_programs;
    CHECK_EQ(upload(0, preview, SHOW), KS_OK);
    CHECK(memcmp(shown(), preview, FRAME) == 0);
    CHECK_EQ(fake_erases, erases);
    CHECK_EQ(fake_programs, programs);
    power_cycle();
    CHECK(shown() && memcmp(shown(), saved, FRAME) == 0);
}

static void save_as_boot(uint8_t slot, const uint8_t *f) {
    CHECK_EQ(upload(slot, f, PERSIST), KS_OK);
    CHECK_EQ(set_mode(SLOT, slot, PERSIST), KS_OK);
}

static void test_corrupted_slot(void) {
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 8);
    save_as_boot(1, f);
    // One bit flipped in the frame data of slot 1 (sector 2, page 1).
    fake_flash[2 * 4096 + 256 + 100] ^= 0x10;
    power_cycle();
    CHECK(shown() == NULL);
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(u16(&report[28]), 0);
    CHECK_EQ(report[26], FIRMWARE);
    // Corrupted slot record.
    fresh();
    save_as_boot(1, f);
    fake_flash[2 * 4096 + 6] ^= 0x01;
    power_cycle();
    CHECK(shown() == NULL);
}

static void test_corrupted_header(void) {
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 9);
    save_as_boot(2, f);
    fake_flash[15] ^= 0x01; // boot slot byte
    power_cycle();
    CHECK(shown() == NULL);
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(u16(&report[28]), 1u << 2); // the slot itself is still fine
    // The image can be picked again.
    CHECK_EQ(set_mode(SLOT, 2, PERSIST), KS_OK);
    power_cycle();
    CHECK(shown() && memcmp(shown(), f, FRAME) == 0);
}

// Rewrites a record field and fixes its CRC, as another build would write it.
static void patch_record(uint32_t sector, int byte, uint8_t value) {
    uint8_t *r = &fake_flash[sector * 4096];
    r[byte]    = value;
    uint32_t c = ks_crc32_iso_hdlc(r, 28);
    for (int i = 0; i < 4; i++)
        r[28 + i] = (c >> (8 * i)) & 0xFF;
}

static void test_other_format_or_geometry_ignored(void) {
    uint8_t f[FRAME];
    frame_pattern(f, 10);
    const struct {
        uint32_t sector;
        int      byte;
        uint8_t  value;
    } cases[] = {
        {0, 4, 2},  // header: format version 2
        {0, 8, 64}, // header: height 64
        {0, 11, 4}, // header: 4 slots
        {1, 4, 2},  // slot record: format version 2
        {1, 6, 0},  // slot record: width 0
        {1, 11, 5}, // slot record: claims to be slot 5
    };
    for (size_t i = 0; i < sizeof(cases) / sizeof(cases[0]); i++) {
        fresh();
        save_as_boot(0, f);
        patch_record(cases[i].sector, cases[i].byte, cases[i].value);
        power_cycle();
        CHECK(shown() == NULL);
    }
}

static void test_empty_region(void) {
    fresh();
    power_cycle();
    CHECK(shown() == NULL);
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(u16(&report[28]), 0);
    CHECK_EQ(report[26], FIRMWARE);
    // Garbage that isn't a record is ignored as well.
    memset(fake_flash, 0x00, sizeof(fake_flash));
    power_cycle();
    CHECK(shown() == NULL);
}

// The display after a power cycle must be one of the allowed outcomes.
static int outcome(const uint8_t *a, const uint8_t *b) {
    const uint8_t *s = shown();
    if (!s) return 0;
    if (a && memcmp(s, a, FRAME) == 0) return 1;
    if (b && memcmp(s, b, FRAME) == 0) return 2;
    return -1;
}

static void test_power_loss_while_saving(void) {
    uint8_t old[FRAME], new[FRAME];
    frame_pattern(old, 11);
    frame_pattern(new, 12);
    int seen[3] = {0};
    // Erase (4096) + data (512) + record page (256) bytes, and a bit more.
    for (long budget = 0; budget <= 4096 + 512 + 256 + 8; budget += 13) {
        fresh();
        save_as_boot(4, old);
        fake_power_budget = budget;
        upload(4, new, PERSIST);
        power_cycle();
        int o = outcome(old, new);
        CHECK(o >= 0);
        if (o >= 0) seen[o]++;
        // Storage is usable again after the power cut.
        CHECK_EQ(upload(4, new, PERSIST), KS_OK);
        CHECK_EQ(set_mode(SLOT, 4, PERSIST), KS_OK);
        power_cycle();
        CHECK_EQ(outcome(old, new), 2);
    }
    // Both "default" and "new" happen; "old" only survives a cut before the
    // erase starts (this fake scrambles the sector as soon as it is touched).
    CHECK(seen[0] > 0 && seen[2] > 0);
}

static void test_power_loss_while_setting_boot(void) {
    uint8_t a[FRAME], b[FRAME];
    frame_pattern(a, 13);
    frame_pattern(b, 14);
    for (long budget = 0; budget <= 4096 + 256 + 8; budget += 7) {
        fresh();
        save_as_boot(0, a);
        CHECK_EQ(upload(1, b, PERSIST), KS_OK);
        fake_power_budget = budget;
        set_mode(SLOT, 1, PERSIST);
        power_cycle();
        CHECK(outcome(a, b) >= 0);
    }
}

static void test_power_loss_while_erasing(void) {
    uint8_t a[FRAME];
    frame_pattern(a, 15);
    for (long budget = 1; budget <= 4096 * 3; budget += 97) {
        fresh();
        save_as_boot(0, a);
        CHECK_EQ(upload(5, a, PERSIST), KS_OK);
        fake_power_budget = budget;
        erase_storage("ERAS");
        power_cycle();
        CHECK_EQ(outcome(a, NULL), 0); // header goes first: default at once
        CHECK_EQ(erase_storage("ERAS"), KS_OK);
    }
}

static void test_erase(void) {
    fresh();
    uint8_t f[FRAME], out[FRAME];
    frame_pattern(f, 16);
    save_as_boot(0, f);
    CHECK_EQ(upload(7, f, PERSIST), KS_OK);
    CHECK_EQ(set_mode(SLOT, 0, 0), KS_OK);
    unsigned erases = fake_erases;
    CHECK_EQ(erase_storage("ERAS"), KS_OK);
    CHECK(written());
    CHECK_EQ(fake_erases - erases, 3); // header, slot 0, slot 7: blank sectors are skipped
    for (size_t i = 0; i < sizeof(fake_flash); i++) {
        if (fake_flash[i] != 0xFF) {
            CHECK(!"region not blank");
            break;
        }
    }
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(u16(&report[28]), 0);
    CHECK_EQ(report[26], FIRMWARE);
    // What is on screen and in RAM stays until the next reset/power cycle.
    CHECK(shown() && memcmp(shown(), f, FRAME) == 0);
    CHECK_EQ(read_slot(0, 0, out), KS_OK);
    CHECK_EQ(read_slot(0, 1, out), KS_EMPTY_SLOT);
    CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_EMPTY_SLOT); // not stored any more
    power_cycle();
    CHECK(shown() == NULL);
    // Already blank: nothing written.
    CHECK_EQ(erase_storage("ERAS"), KS_OK);
    CHECK(!written());
}

static void test_boot_off_and_default(void) {
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 17);
    save_as_boot(0, f);
    CHECK_EQ(set_mode(OFF, 0, PERSIST), KS_OK);
    power_cycle();
    CHECK(shown() && shown()[0] == 0 && memcmp(shown(), shown() + 1, FRAME - 1) == 0); // blank
    CHECK_EQ(set_mode(FIRMWARE, 0, PERSIST), KS_OK);                                   // "restore default at startup"
    CHECK(written());
    power_cycle();
    CHECK(shown() == NULL);
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(u16(&report[28]), 1); // the image itself is kept
}

static void test_storage_failures(void) {
    uint8_t f[FRAME];
    frame_pattern(f, 18);
    // Worn-out chip: the write doesn't stick.
    fresh();
    fake_stuck = true;
    CHECK_EQ(upload(0, f, PERSIST | SHOW), KS_STORAGE_ERROR);
    CHECK(written());
    CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_EMPTY_SLOT);
    CHECK(shown() == NULL); // COMMIT failed before showing
    // The region is unusable (e.g. it would overlap the firmware).
    fresh();
    fake_init_ok = false;
    keebscreen_test_reboot();
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(u16(&report[19]), 4); // no storage capability (layer images in RAM)
    CHECK_EQ(upload(0, f, PERSIST), KS_UNSUPPORTED);
    CHECK_EQ(set_mode(FIRMWARE, 0, PERSIST), KS_UNSUPPORTED);
    CHECK_EQ(erase_storage("ERAS"), KS_UNSUPPORTED);
    CHECK_EQ(upload(0, f, SHOW), KS_OK); // previews still work
    CHECK_EQ(fake_erases + fake_programs, 0);
}

static void test_firmware_update_keeps_images(void) {
    // A new build with the same format and geometry only re-reads the region.
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 19);
    save_as_boot(6, f);
    uint8_t before[FAKE_FLASH_SIZE];
    memcpy(before, fake_flash, sizeof(before));
    for (int i = 0; i < 3; i++) {
        power_cycle();
        CHECK(shown() && memcmp(shown(), f, FRAME) == 0);
    }
    CHECK(memcmp(before, fake_flash, sizeof(before)) == 0);
}

// ---- tests: layer images -------------------------------------------------------

static bool shows(const uint8_t *f) {
    const uint8_t *s = shown();
    return s && memcmp(s, f, FRAME) == 0;
}

static void test_layer_images(void) {
    fresh();
    uint8_t a[FRAME], b[FRAME];
    frame_pattern(a, 30);
    frame_pattern(b, 31);
    CHECK_EQ(upload(1, a, PERSIST), KS_OK);
    CHECK_EQ(upload(2, b, PERSIST), KS_OK);
    unsigned erases = fake_erases;
    CHECK_EQ(set_layer(1, 2, PERSIST), KS_OK);
    CHECK(written());
    CHECK_EQ(fake_erases - erases, 1); // the header sector only
    CHECK(shown() == NULL);            // layer 0: the default image
    hold_layer(1);
    CHECK(shows(b));
    uint8_t active = 0;
    CHECK_EQ(layer_slot_of(1, &active), 2);
    CHECK_EQ(active, 1);
    CHECK_EQ(report[7], 2); // shown because of the layer
    CHECK_EQ(layer_slot_of(0, NULL), NONE);
    hold_layer(0);
    CHECK(shown() == NULL);
    // Layer 0 has no slot of its own: it shows the base image, which is
    // the startup choice.
    CHECK_EQ(set_layer(0, 1, PERSIST), KS_OUT_OF_RANGE);
    CHECK_EQ(set_mode(SLOT, 1, PERSIST), KS_OK);
    CHECK(shows(a));
    // The layer in use changes at once.
    hold_layer(1);
    CHECK(shows(b));
    CHECK_EQ(set_layer(1, 1, PERSIST), KS_OK);
    CHECK(shows(a));
    CHECK_EQ(set_layer(1, 2, PERSIST), KS_OK);
    CHECK(shows(b));
    // Same map again: nothing written.
    CHECK_EQ(set_layer(1, 2, PERSIST), KS_OK);
    CHECK(!written());
    hold_layer(0);
    power_cycle();
    CHECK(shows(a)); // base image at power-up
    hold_layer(1);
    CHECK(shows(b));
    hold_layer(3); // no slot: the base image
    CHECK(shows(a));
    CHECK_EQ(set_mode(FIRMWARE, 0, PERSIST), KS_OK);
    CHECK(shown() == NULL);
    CHECK_EQ(set_layer(1, NONE, PERSIST), KS_OK);
    CHECK(written());
    power_cycle();
    hold_layer(1);
    CHECK(shown() == NULL);
    // Layers past the map have no image.
    hold_layer(20);
    CHECK(shown() == NULL);
}

static void test_layer_errors(void) {
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 32);
    CHECK_EQ(set_layer(16, 0, 0), KS_OUT_OF_RANGE);
    CHECK_EQ(set_layer(0, NONE, 0), KS_OUT_OF_RANGE); // layer 0: the base image
    CHECK_EQ(set_layer(1, 8, 0), KS_BAD_SLOT);
    CHECK_EQ(set_layer(1, 0, 0), KS_EMPTY_SLOT);      // nothing in slot 0
    CHECK_EQ(set_layer(1, 0, 0x80), KS_UNSUPPORTED);  // unknown flag
    CHECK_EQ(upload(0, f, 0), KS_OK);                  // in RAM only
    CHECK_EQ(set_layer(1, 0, PERSIST), KS_EMPTY_SLOT); // must be saved to persist
    CHECK_EQ(layer_slot_of(1, NULL), NONE);            // nothing changed
    CHECK_EQ(fake_erases + fake_programs, 0);
    // Without persist the map is RAM only, like a preview.
    CHECK_EQ(set_layer(1, 0, 0), KS_OK);
    hold_layer(1);
    CHECK(shows(f));
    CHECK_EQ(fake_erases + fake_programs, 0);
    power_cycle();
    hold_layer(1);
    CHECK(shown() == NULL);
}

static void test_explicit_mode_wins_over_layer(void) {
    fresh();
    uint8_t a[FRAME], p[FRAME];
    frame_pattern(a, 33);
    frame_pattern(p, 34);
    CHECK_EQ(upload(0, a, PERSIST), KS_OK);
    CHECK_EQ(set_layer(1, 0, PERSIST), KS_OK);
    hold_layer(1);
    CHECK(shows(a));
    // A preview sent while on layer 1 is shown...
    CHECK_EQ(upload(3, p, SHOW), KS_OK);
    CHECK(shows(p));
    // ...and stays the base image on layers without one.
    hold_layer(0);
    CHECK(shows(p));
    hold_layer(1);
    CHECK(shows(a));
    // Reset to default only lasts until the next layer change.
    CHECK_EQ(set_mode(FIRMWARE, 0, 0), KS_OK);
    CHECK(shown() == NULL);
    hold_layer(0);
    CHECK(shown() == NULL); // the OLED task sees layer 0...
    hold_layer(1);
    CHECK(shows(a)); // ...then layer 1 again
}

static void test_layer_map_and_boot_are_independent(void) {
    fresh();
    uint8_t a[FRAME], b[FRAME];
    frame_pattern(a, 35);
    frame_pattern(b, 36);
    save_as_boot(0, a);
    CHECK_EQ(upload(1, b, PERSIST), KS_OK);
    CHECK_EQ(set_layer(2, 1, PERSIST), KS_OK);
    CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_OK); // unchanged
    CHECK(!written());
    CHECK_EQ(set_mode(FIRMWARE, 0, PERSIST), KS_OK); // restore default at startup
    CHECK(written());
    power_cycle();
    CHECK(shown() == NULL);
    hold_layer(2);
    CHECK(shows(b)); // the layer map survived
    CHECK_EQ(set_layer(2, NONE, PERSIST), KS_OK);
    CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_OK);
    power_cycle();
    CHECK(shows(a)); // the startup choice survived
    // Without a layer map the header sector's page 1 stays blank: a region
    // written by module 0.2 looks exactly like this.
    for (int i = 256; i < 512; i++) {
        if (fake_flash[i] != 0xFF) {
            CHECK(!"page 1 not blank");
            break;
        }
    }
}

// A DF(n) default layer counts: the highest of layer_state |
// default_layer_state decides.
static void test_default_layer(void) {
    fresh();
    uint8_t base[FRAME], two[FRAME], three[FRAME];
    frame_pattern(base, 42);
    frame_pattern(two, 43);
    frame_pattern(three, 44);
    save_as_boot(0, base);
    CHECK_EQ(upload(2, two, PERSIST), KS_OK);
    CHECK_EQ(upload(3, three, PERSIST), KS_OK);
    CHECK_EQ(set_layer(2, 2, PERSIST), KS_OK);
    CHECK(shows(base));
    default_layer_state = 1u << 2; // DF(2)
    CHECK(shows(two));
    uint8_t active = 0;
    layer_slot_of(2, &active);
    CHECK_EQ(active, 2);
    hold_layer(1); // MO(1) is below the default layer 2: still layer 2
    CHECK(shows(two));
    hold_layer(4); // MO(4), no slot: the base image
    CHECK(shows(base));
    CHECK_EQ(set_layer(4, 3, PERSIST), KS_OK);
    CHECK(shows(three));
    hold_layer(0);
    CHECK(shows(two));
    // At power-up with DF(2) as default layer, layer 2's image shows.
    power_cycle();
    CHECK(shows(two));
    default_layer_state = 1; // DF(0)
    CHECK(shows(base));
}

static void test_corrupted_layer_map(void) {
    uint8_t a[FRAME], b[FRAME];
    frame_pattern(a, 37);
    frame_pattern(b, 38);
    // A flipped bit: the map is ignored, the startup choice is kept.
    fresh();
    save_as_boot(0, a);
    CHECK_EQ(upload(1, b, PERSIST), KS_OK);
    CHECK_EQ(set_layer(1, 1, PERSIST), KS_OK);
    fake_flash[256 + 16] ^= 0x01;
    power_cycle();
    CHECK(shows(a));
    hold_layer(1);
    CHECK(shows(a));
    CHECK_EQ(layer_slot_of(1, NULL), NONE);
    // Another format version or slot count (another build): ignored too.
    for (int byte = 4; byte <= 11; byte += 7) {
        fresh();
        CHECK_EQ(upload(1, b, PERSIST), KS_OK);
        CHECK_EQ(set_layer(1, 1, PERSIST), KS_OK);
        uint8_t *r = &fake_flash[256];
        r[byte] += 1;
        uint32_t c = ks_crc32_iso_hdlc(r, 28);
        for (int i = 0; i < 4; i++)
            r[28 + i] = (c >> (8 * i)) & 0xFF;
        power_cycle();
        hold_layer(1);
        CHECK(shown() == NULL);
    }
    // The slot a layer points to got corrupted: the layer shows the base image.
    fresh();
    CHECK_EQ(upload(1, b, PERSIST), KS_OK);
    CHECK_EQ(set_layer(1, 1, PERSIST), KS_OK);
    fake_flash[2 * 4096 + 256 + 7] ^= 0x40;
    power_cycle();
    hold_layer(1);
    CHECK(shown() == NULL);
}

static void test_power_loss_while_setting_layer_map(void) {
    uint8_t a[FRAME], b[FRAME];
    frame_pattern(a, 39);
    frame_pattern(b, 40);
    for (long budget = 0; budget <= 4096 + 2 * 256 + 8; budget += 11) {
        fresh();
        save_as_boot(0, a);
        CHECK_EQ(upload(1, b, PERSIST), KS_OK);
        fake_power_budget = budget;
        set_layer(1, 1, PERSIST);
        hold_layer(0);
        power_cycle();
        // At power-up: the old startup image or the default, never garbage.
        CHECK(outcome(a, NULL) >= 0);
        hold_layer(1);
        int o = outcome(a, b);
        CHECK(o >= 0);
        // Storage is usable again.
        CHECK_EQ(set_layer(1, 1, PERSIST), KS_OK);
        CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_OK);
        hold_layer(0);
        power_cycle();
        CHECK(shows(a));
        hold_layer(1);
        CHECK(shows(b));
        hold_layer(0);
    }
}

static void test_erase_clears_layer_map(void) {
    fresh();
    uint8_t a[FRAME];
    frame_pattern(a, 41);
    CHECK_EQ(upload(0, a, PERSIST), KS_OK);
    CHECK_EQ(set_layer(1, 0, PERSIST), KS_OK);
    CHECK_EQ(erase_storage("ERAS"), KS_OK);
    power_cycle();
    hold_layer(1);
    CHECK(shown() == NULL);
    CHECK_EQ(layer_slot_of(1, NULL), NONE);
}

#else

static void test_ram_only(void) {
    fresh();
    uint8_t f[FRAME];
    frame_pattern(f, 20);
    CHECK_EQ(get_info(), KS_OK);
    CHECK_EQ(report[13], 1);
    CHECK_EQ(u16(&report[19]), 4);
    CHECK_EQ(upload(0, f, PERSIST), KS_UNSUPPORTED);
    CHECK_EQ(upload(0, f, SHOW), KS_OK);
    CHECK_EQ(set_mode(SLOT, 0, PERSIST), KS_UNSUPPORTED);
    CHECK_EQ(read_slot(0, 1, f), KS_UNSUPPORTED);
    CHECK_EQ(erase_storage("ERAS"), KS_UNSUPPORTED);
    // Layer images work in RAM.
    CHECK_EQ(set_layer(1, 0, PERSIST), KS_UNSUPPORTED);
    CHECK_EQ(set_layer(1, 0, 0), KS_OK);
    layer_state = 1u << 1;
    CHECK(shown() && memcmp(shown(), f, FRAME) == 0);
    layer_state = 0;
}

#endif

int main(void) {
    test_checksums();
    test_preview_never_touches_flash();
    test_errors();
    test_read_ram();
#ifdef KEEBSCREEN_STORAGE_OFFSET
    test_info();
    test_save_boot_and_read_back();
    test_identical_save_is_skipped();
    test_preview_keeps_stored_image();
    test_corrupted_slot();
    test_corrupted_header();
    test_other_format_or_geometry_ignored();
    test_empty_region();
    test_power_loss_while_saving();
    test_power_loss_while_setting_boot();
    test_power_loss_while_erasing();
    test_erase();
    test_boot_off_and_default();
    test_storage_failures();
    test_firmware_update_keeps_images();
    test_layer_images();
    test_layer_errors();
    test_explicit_mode_wins_over_layer();
    test_layer_map_and_boot_are_independent();
    test_default_layer();
    test_corrupted_layer_map();
    test_power_loss_while_setting_layer_map();
    test_erase_clears_layer_map();
    const char *variant = "storage";
#else
    test_ram_only();
    const char *variant = "RAM-only";
#endif
    printf("keebscreen (%s): %d checks, %d failed\n", variant, checks, failures);
    return failures ? EXIT_FAILURE : EXIT_SUCCESS;
}
