// SPDX-License-Identifier: GPL-2.0-or-later
//
// RP2040 flash backend for the KeebScreen storage. Same primitives and same
// approach as QMK's wear-leveling driver
// (platforms/chibios/drivers/wear_leveling/wear_leveling_rp2040_flash.c):
//
// - pico-sdk's flash_range_erase()/flash_range_program() are placed in RAM
//   (__no_inline_not_in_flash_func) and call the boot ROM routines; they take
//   their own copy of boot2 from XIP before leaving XIP mode, and re-enter it
//   afterwards;
// - interrupts are disabled around each call, so no handler can run code or
//   read constants from flash while the chip is busy;
// - core 1 is never started by QMK (RP_CORE1_START is FALSE), so nothing else
//   can execute from flash either;
// - we run from the main loop (raw_hid_receive_kb()), the same context in
//   which Vial's keymap writes reach the wear-leveling driver.

#include "keebscreen_flash.h"

#if defined(KEEBSCREEN_ENABLE) && defined(KEEBSCREEN_STORAGE_OFFSET) && defined(QMK_MCU_SERIES_RP2040)

#    include "hardware/flash.h"
#    include "hardware/sync.h"
#    include "timer.h"

#    ifndef PICO_FLASH_SIZE_BYTES
#        error "keebscreen: PICO_FLASH_SIZE_BYTES unknown"
#    endif
_Static_assert(KEEBSCREEN_STORAGE_OFFSET % FLASH_SECTOR_SIZE == 0, "KEEBSCREEN_STORAGE_OFFSET must be 4 KiB aligned");
_Static_assert(KEEBSCREEN_STORAGE_SIZE % FLASH_SECTOR_SIZE == 0, "KEEBSCREEN_STORAGE_SIZE must be a multiple of 4 KiB");
_Static_assert((KEEBSCREEN_STORAGE_OFFSET) + (KEEBSCREEN_STORAGE_SIZE) <= PICO_FLASH_SIZE_BYTES, "KeebScreen storage ends past the flash");
_Static_assert(KS_FLASH_SECTOR_SIZE == FLASH_SECTOR_SIZE && KS_FLASH_PAGE_SIZE == FLASH_PAGE_SIZE, "flash geometry");

#    ifdef WEAR_LEVELING_RP2040_FLASH
// Vial's keymap/settings (emulated EEPROM) live at the end of the flash.
#        include "wear_leveling_rp2040_flash_config.h"
_Static_assert((KEEBSCREEN_STORAGE_OFFSET) + (KEEBSCREEN_STORAGE_SIZE) <= (WEAR_LEVELING_RP2040_FLASH_BASE), "KeebScreen storage overlaps the wear-leveling (EEPROM) area");
#    endif

// End of the firmware image (code + initialised data), from the linker script.
extern char __flash_binary_end;

bool ks_flash_init(uint32_t offset, uint32_t size) {
    (void)size;
    // The image size is only known after linking: check at run time that the
    // firmware doesn't reach into the region.
    return (uintptr_t)&__flash_binary_end <= XIP_BASE + offset;
}

void ks_flash_erase_sector(uint32_t offset) {
    uint32_t irq = save_and_disable_interrupts();
    flash_range_erase(offset, FLASH_SECTOR_SIZE);
    restore_interrupts(irq);
}

void ks_flash_program(uint32_t offset, const uint8_t *data, uint32_t len) {
    uint32_t irq = save_and_disable_interrupts();
    flash_range_program(offset, data, len);
    restore_interrupts(irq);
}

const uint8_t *ks_flash_read(uint32_t offset) {
    return (const uint8_t *)(XIP_BASE + offset);
}

uint32_t ks_flash_now_ms(void) {
    return timer_read32();
}

#endif
