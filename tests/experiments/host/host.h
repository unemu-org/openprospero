/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef EXP_HOST_H
#define EXP_HOST_H

#include "ps4abi.h"

struct experiment {
    const char *name;
    void (*main)(void);
};

extern const struct experiment exp_table[];
extern const ps4abi_size exp_count;

int ps4abi_host_open(void);
int ps4abi_host_log_ok(void);
void ps4abi_host_close(void);
void ps4abi_host_run(const struct experiment *experiment);

#endif /* EXP_HOST_H */
