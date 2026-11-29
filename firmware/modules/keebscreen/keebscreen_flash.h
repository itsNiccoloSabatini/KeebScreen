// SPDX-License-Identifier: GPL-2.0-or-later
//
// Flash backend of the KeebScreen storage: the only code that touches the
// chip. keebscreen_flash_rp2040.c implements it on the RP2040; the host tests
// (tests/) link a fake one that can simulate a power loss.
//
// Offsets are from the start of the flash chip, like pico-sdk's
// flash_range_erase()/flash_range_program().

#pragma once

#include <stdbool.h>
#include <stdint.h>

#define KS_FLASH_SECTOR_SIZE 4096u
#define KS_FLASH_PAGE_SIZE 256u

// Called once before any other function. Returns false if the storage region
// can't be used (e.g. it overlaps the firmware image); storage stays off.
bool ks_flash_init(uint32_t offset, uint32_t size);

// Erases the 4 KiB sector at `offset` (sector-aligned).
void ks_flash_erase_sector(uint32_t offset);

// Programs `len` bytes at `offset` (both multiples of KS_FLASH_PAGE_SIZE).
// `data` must be in RAM: the flash is not readable while it is programmed.
void ks_flash_program(uint32_t offset, const uint8_t *data, uint32_t len);

// Memory-mapped view of the flash at `offset`, for reading.
const uint8_t *ks_flash_read(uint32_t offset);

// Milliseconds since power-up, to measure how long writes block.
uint32_t ks_flash_now_ms(void);
