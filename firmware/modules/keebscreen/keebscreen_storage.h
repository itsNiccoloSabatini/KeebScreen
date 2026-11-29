// SPDX-License-Identifier: GPL-2.0-or-later
//
// KeebScreen storage: frames and the startup choice kept in a dedicated flash
// region (format in docs/protocol.md, "Storage format"). Platform independent;
// the chip is behind keebscreen_flash.h.
//
// Region layout, one 4 KiB sector each:
//
//     sector 0        header: format version, frame geometry, startup mode/slot
//                     (page 0); layer map: slot shown on each layer (page 1)
//     sector 1 + n    slot n: slot record (page 0) + one frame (from page 1)
//
// Every record carries a CRC-32 and is programmed *after* the data it
// describes, so an interrupted write leaves a record that doesn't validate
// and is ignored: the display falls back to the keymap's default image.

#pragma once

#include <stdbool.h>
#include <stdint.h>

// Version of the on-flash format. Records with another version are ignored.
#define KS_STORAGE_FORMAT 1

// Entries of the layer map (layers 0..15; layer 0 never has a slot: it
// shows the base image, i.e. the startup choice) and its "no slot" value.
#define KS_LAYER_MAP_SIZE 16
#define KS_NO_SLOT 0xFF

// What a storage write did.
typedef struct {
    bool     written; // false: the flash already held exactly this
    uint16_t ms;      // how long the keyboard was blocked
} ks_write_result_t;

// Geometry checked against what is stored (a different build may store
// frames of another size: those are ignored, never shown).
typedef struct {
    uint16_t width;
    uint16_t height;
    uint8_t  pixel_format;
    uint8_t  slot_count;
    uint16_t frame_size;
} ks_geometry_t;

// Scans the region. Returns false if storage can't be used.
bool ks_storage_init(uint32_t offset, uint32_t size, const ks_geometry_t *geometry);

bool ks_storage_available(void);

// Bit n set: slot n holds a valid stored frame.
uint16_t ks_storage_stored_mask(void);

// The stored frame of `slot` (memory-mapped flash), or NULL.
const uint8_t *ks_storage_slot(uint8_t slot);

// Startup mode/slot from a valid header; mode FIRMWARE (0) otherwise.
uint8_t ks_storage_boot_mode(void);
uint8_t ks_storage_boot_slot(void);

// Stores `frame` (frame_size bytes, in RAM) in `slot`. Returns a KS_* status.
uint8_t ks_storage_save_slot(uint8_t slot, const uint8_t *frame, ks_write_result_t *result);

// Stores the startup mode/slot. SLOT needs a stored slot. Rewrites the
// header sector, keeping the layer map.
uint8_t ks_storage_set_boot(uint8_t mode, uint8_t slot, ks_write_result_t *result);

// The stored layer map: KS_LAYER_MAP_SIZE entries, a slot or KS_NO_SLOT.
const uint8_t *ks_storage_layer_map(void);

// Stores the layer map (KS_LAYER_MAP_SIZE entries); every slot it names must
// be stored. Rewrites the header sector, keeping the startup choice.
uint8_t ks_storage_set_layer_map(const uint8_t *map, ks_write_result_t *result);

// Erases the whole region (header first). Startup goes back to FIRMWARE.
uint8_t ks_storage_erase(ks_write_result_t *result);

// Duration of the last flash write since power-up (0: none).
uint16_t ks_storage_last_write_ms(void);
