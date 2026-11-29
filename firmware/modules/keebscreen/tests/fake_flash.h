// SPDX-License-Identifier: GPL-2.0-or-later
//
// A fake NOR flash for the host tests: only the storage region exists (any
// access outside it aborts), programming can only clear bits, and a power
// loss can be scheduled after a number of erased/programmed bytes.

#pragma once

#include <stdbool.h>
#include <stdint.h>

#define FAKE_FLASH_BASE 0x1F0000u
#define FAKE_FLASH_SIZE 0x9000u

extern uint8_t fake_flash[FAKE_FLASH_SIZE];

// Bytes still erased/programmed before the power fails; -1: never fails.
extern long fake_power_budget;
// Set once the power failed: every later erase/program does nothing.
extern bool fake_dead;
// Programming silently does nothing (a worn-out chip).
extern bool fake_stuck;
// ks_flash_init() result (false: the region would overlap the firmware).
extern bool fake_init_ok;

extern unsigned fake_erases;
extern unsigned fake_programs;
extern uint32_t fake_ms;

// Erased chip, no fault, counters cleared.
void fake_flash_reset(void);
// Power back on: clears the fault, keeps the content.
void fake_flash_power_on(void);
