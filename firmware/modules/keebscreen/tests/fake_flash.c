// SPDX-License-Identifier: GPL-2.0-or-later

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "fake_flash.h"
#include "keebscreen_flash.h"

uint8_t  fake_flash[FAKE_FLASH_SIZE];
long     fake_power_budget = -1;
bool     fake_dead;
bool     fake_stuck;
bool     fake_init_ok = true;
unsigned fake_erases;
unsigned fake_programs;
uint32_t fake_ms;

// Typical datasheet timings (W25Q16JV): sector erase 45 ms, page program 0.4 ms.
#define FAKE_ERASE_MS 45
#define FAKE_PROGRAM_MS 1

void fake_flash_reset(void) {
    memset(fake_flash, 0xFF, sizeof(fake_flash));
    fake_flash_power_on();
    fake_stuck    = false;
    fake_init_ok  = true;
    fake_erases   = 0;
    fake_programs = 0;
    fake_ms       = 0;
}

void fake_flash_power_on(void) {
    fake_power_budget = -1;
    fake_dead         = false;
}

static uint8_t *at(uint32_t offset, uint32_t len) {
    if (offset < FAKE_FLASH_BASE || offset + len > FAKE_FLASH_BASE + FAKE_FLASH_SIZE) {
        fprintf(stderr, "flash access outside the storage region: 0x%06x+%u\n", (unsigned)offset, (unsigned)len);
        abort();
    }
    return &fake_flash[offset - FAKE_FLASH_BASE];
}

// One byte of work; false once the power is gone.
static bool spend(void) {
    if (fake_dead) return false;
    if (fake_power_budget == 0) {
        fake_dead = true;
        return false;
    }
    if (fake_power_budget > 0) fake_power_budget--;
    return true;
}

bool ks_flash_init(uint32_t offset, uint32_t size) {
    return fake_init_ok && offset == FAKE_FLASH_BASE && size <= FAKE_FLASH_SIZE;
}

void ks_flash_erase_sector(uint32_t offset) {
    if (offset % KS_FLASH_SECTOR_SIZE) abort();
    uint8_t *p = at(offset, KS_FLASH_SECTOR_SIZE);
    if (fake_dead) return;
    fake_erases++;
    fake_ms += FAKE_ERASE_MS;
    for (uint32_t i = 0; i < KS_FLASH_SECTOR_SIZE; i++) {
        // An interrupted erase leaves the rest of the sector undefined.
        if (!spend()) {
            for (; i < KS_FLASH_SECTOR_SIZE; i++)
                p[i] ^= 0x5A;
            return;
        }
        p[i] = 0xFF;
    }
}

void ks_flash_program(uint32_t offset, const uint8_t *data, uint32_t len) {
    if (offset % KS_FLASH_PAGE_SIZE || len % KS_FLASH_PAGE_SIZE) abort();
    uint8_t *p = at(offset, len);
    if (fake_dead) return;
    fake_programs++;
    fake_ms += FAKE_PROGRAM_MS * (len / KS_FLASH_PAGE_SIZE);
    for (uint32_t i = 0; i < len; i++) {
        if (!spend()) return;
        if (!fake_stuck) p[i] &= data[i]; // NOR: programming only clears bits
    }
}

const uint8_t *ks_flash_read(uint32_t offset) {
    return at(offset, 1);
}

uint32_t ks_flash_now_ms(void) {
    return fake_ms;
}
