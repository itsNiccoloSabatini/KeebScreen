// SPDX-License-Identifier: GPL-2.0-or-later

#pragma once

#include_next <mcuconf.h>

// The OLED is on I2C1 (GP2/GP3).
#undef RP_I2C_USE_I2C1
#define RP_I2C_USE_I2C1 TRUE
