# SPDX-License-Identifier: GPL-2.0-or-later
#
# Host tests for the keebscreen module (no QMK, no hardware): `make` builds
# and runs them twice, with a storage region on a fake flash and RAM-only.
# `just fw-test` from the repository root does the same.

CC ?= cc
BUILD ?= build
MODULE := ..
CFLAGS := -std=gnu11 -O1 -g -Wall -Wextra -Werror -Wno-unused-parameter
CFLAGS += -fsanitize=address,undefined -fno-sanitize-recover=all
CFLAGS += -DKEEBSCREEN_TEST -Istubs -I$(MODULE) -I.
SRCS := $(MODULE)/keebscreen.c $(MODULE)/keebscreen_storage.c fake_flash.c test_keebscreen.c
# As boards/khor_mtt/config.h (the fake flash only covers this region).
STORAGE := -DKEEBSCREEN_STORAGE_OFFSET=0x1F0000 -DKEEBSCREEN_STORAGE_SIZE=0x9000

.PHONY: test clean
test: $(BUILD)/test_storage $(BUILD)/test_ram
	$(BUILD)/test_storage
	$(BUILD)/test_ram

$(BUILD)/test_storage: $(SRCS) $(wildcard $(MODULE)/*.h *.h stubs/*.h)
	@mkdir -p $(BUILD)
	$(CC) $(CFLAGS) $(STORAGE) $(SRCS) -o $@

$(BUILD)/test_ram: $(SRCS) $(wildcard $(MODULE)/*.h *.h stubs/*.h)
	@mkdir -p $(BUILD)
	$(CC) $(CFLAGS) $(SRCS) -o $@

clean:
	rm -rf $(BUILD)
