/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S04 console experiment E1 (op-5ry.8). Which name forms dynlib_dlsym (591) accepts. libkernel
 * itself passes "module_start" as plain text in one place and as NID text "BaOKcng8g88" in
 * another (READ, libkernel 11.00), so both may be valid. For each of the first eight handles of
 * 592: the plain name, the NID text, the full "NID#A#A" symbol name, and a plain export name.
 * Expected output: tests/experiments/dynlib_dlsym_forms.expected (blank until run on the console).
 */
#include "dynlib_common.h"

/* No pointer table: a table of string addresses would need relocations, which a payload may not
 * carry (ps4-abi-console-run payload rules). */
static const char *form(int k)
{
    switch (k) {
    case 0: return "module_start";
    case 1: return "BaOKcng8g88";
    case 2: return "BaOKcng8g88#A#A";
    case 3: return "sceKernelDebugOutText";
    default: return "9JYNqN6jAKI";
    }
}

void ps4abi_main(void)
{
    int handles[96];
    ps4abi_u64 n = 0, i;
    int f, k;
    s04_sys4(592, (long)handles, 96, (long)&n, 0, &f);
    for (i = 0; i < n && i < 8; i++) {
        for (k = 0; k < 5; k++) {
            void *out = 0;
            long rc = s04_sys4(591, handles[i], (long)form(k), (long)&out, 0, &f);
            ps4abi_record("dlsym", "h %d %s rc %ld failed %d found %d", handles[i], form(k), rc, f, out != 0);
        }
    }
}
