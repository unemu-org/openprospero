/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Retail result 2026-11-01 (owner console, title TMPS10054): t3_auth607_order.expected. Intended context: experiment
 * host title TMPS10054, not a GoldHEN daemon (t3-authinfo-audit.md).
 * Question: does 607 look up a path in the title namespace before checking
 * permission? Compare the old eboot EPERM with a visible non-executable,
 * directory, device, system path and missing path. Read-only open/close checks
 * visibility independently; 607 records rc/errno and exact sentinel changes,
 * without printing authinfo. Only owned descriptors and output buffers are used.
 * exp-host budget-us 10000000
 */
#include "s01_common.h"

void ps4abi_main(void)
{
    static const char *const paths[] = {
        "/app0/eboot.bin", "/app0/sce_sys/param.sfo", "/app0",
        "/dev/null", "/system/common/lib/libkernel.sprx", "/nonexistent",
    };
    struct {
        ps4abi_u64 before[2];
        unsigned char out[0x88];
        ps4abi_u64 after[2];
    } buf;
    unsigned int i, j;
    int f, cf, changed, guards;
    long rc, fd, cr;

    ps4abi_record("auth607", "context title TMPS10054 own-process; old eboot expected EPERM");
    for (i = 0; i < sizeof paths / sizeof paths[0]; i++) {
        fd = s01_sys6(S01_SYS_OPEN, (long)paths[i], 0, 0, 0, 0, 0, &f);
        ps4abi_record("auth607", "lookup %s open-readonly rc %ld errno %ld",
                      paths[i], f ? -1L : fd, f ? fd : 0L);
        if (!f) {
            cr = s01_sys6(S01_SYS_CLOSE, fd, 0, 0, 0, 0, 0, &cf);
            ps4abi_record("auth607", "lookup %s close rc %ld errno %ld",
                          paths[i], cf ? -1L : cr, cf ? cr : 0L);
            if (cf)
                return;
        }
        s01_fill(&buf, 0xa5, sizeof buf);
        rc = s01_sys6(607, (long)paths[i], (long)buf.out, 0, 0, 0, 0, &f);
        changed = 0;
        for (j = 0; j < sizeof buf.out; j++)
            changed += buf.out[j] != 0xa5;
        guards = buf.before[0] == 0xa5a5a5a5a5a5a5a5UL &&
                 buf.before[1] == 0xa5a5a5a5a5a5a5a5UL &&
                 buf.after[0] == 0xa5a5a5a5a5a5a5a5UL &&
                 buf.after[1] == 0xa5a5a5a5a5a5a5a5UL;
        ps4abi_record("auth607", "607 %s rc %ld errno %ld raw 0x%lx carry %d "
                      "output-changed %d changed-bytes %d guards-ok %d",
                      paths[i], f ? -1L : rc, f ? rc : 0L, (unsigned long)rc,
                      f, changed != 0, changed, guards);
        if (!guards)
            return;
    }
}
