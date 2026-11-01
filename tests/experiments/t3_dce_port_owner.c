/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Retail result 2026-11-01 (owner console, title TMPS10054): t3_dce_port_owner.expected. Intended context: experiment
 * host title TMPS10054 (t3-sysctl-dce-audit.md), two owned /dev/dce descriptors.
 * Question: can independent opens in this title hold port 0 simultaneously,
 * and does releasing the first allow the second? This cannot establish
 * ownership across processes or explain the shell's admission policy.
 * SAFETY LIMIT: s01_dce_probe.c/s01_common.h have no matching port-close
 * request. Do not invent one. Make at most the first subcmd-0 attempt, close
 * both descriptors immediately, and abort before step 2 (second port open).
 * The held-port comparison and retry are therefore explicitly unmeasured.
 * No map, status, flip, submit, VideoOut initialization or display change.
 * exp-host budget-us 10000000
 */
#include "s01_common.h"

static void t3_dce_close(const char *which, long fd)
{
    int f;
    long rc = s01_sys6(S01_SYS_CLOSE, fd, 0, 0, 0, 0, 0, &f);
    ps4abi_record("dceowner", "close %s rc %ld errno %ld", which, f ? -1L : rc, f ? rc : 0L);
}

void ps4abi_main(void)
{
    struct {
        ps4abi_u64 before[2];
        struct s01_dce_req q;
        ps4abi_u64 after[2];
    } req;
    struct { ps4abi_u64 before[2], out, after[2]; } handle;
    long first, second, rc, c1, c2;
    int f, pf, f1, f2;

    ps4abi_record("dceowner", "context title TMPS10054 own descriptors; no port-close in template");
    first = s01_sys6(S01_SYS_OPEN, (long)"/dev/dce", S01_O_RDWR, 0, 0, 0, 0, &f);
    ps4abi_record("dceowner", "open first rc %ld errno %ld", f ? -1L : first, f ? first : 0L);
    if (f)
        return;
    second = s01_sys6(S01_SYS_OPEN, (long)"/dev/dce", S01_O_RDWR, 0, 0, 0, 0, &f);
    ps4abi_record("dceowner", "open second rc %ld errno %ld", f ? -1L : second, f ? second : 0L);
    if (f) {
        t3_dce_close("first", first);
        return;
    }
    s01_fill(&req, 0xa5, sizeof req);
    s01_fill(&handle, 0xa5, sizeof handle);
    s01_fill(&req.q, 0, sizeof req.q);
    handle.out = 0;
    req.q.c = (ps4abi_u64)&handle.out;
    /* Subcmd 0, handle 0, index (a) 0: exactly the template's open shape.
     * No record I/O while a successful open might hold a port. */
    rc = s01_ioctl((int)first, S01_DCE_REQ, &req.q, &pf);
    c1 = s01_sys6(S01_SYS_CLOSE, first, 0, 0, 0, 0, 0, &f1);
    c2 = s01_sys6(S01_SYS_CLOSE, second, 0, 0, 0, 0, 0, &f2);
    ps4abi_record("dceowner", "step1 port-open rc %ld errno %ld raw 0x%lx carry %d "
                  "output-handle 0x%lx subcmd %u pad %u handle 0x%lx a 0x%lx b 0x%lx "
                  "c-is-output %d d 0x%lx", pf ? -1L : rc, pf ? rc : 0L,
                  (unsigned long)rc, pf, handle.out, req.q.subcmd, req.q.pad,
                  req.q.handle, req.q.a, req.q.b,
                  req.q.c == (ps4abi_u64)&handle.out, req.q.d);
    ps4abi_record("dceowner", "request guards before %016lx %016lx after %016lx %016lx",
                  req.before[0], req.before[1], req.after[0], req.after[1]);
    ps4abi_record("dceowner", "output guards before %016lx %016lx after %016lx %016lx",
                  handle.before[0], handle.before[1], handle.after[0], handle.after[1]);
    ps4abi_record("dceowner", "close first rc %ld errno %ld; close second rc %ld errno %ld",
                  f1 ? -1L : c1, f1 ? c1 : 0L, f2 ? -1L : c2, f2 ? c2 : 0L);
    ps4abi_record("dceowner", "ABORT before step2: no matching port-close in probe template; "
                  "both descriptor closes attempted; held-port comparison and retry SKIPPED; "
                  "descriptor-close release semantics unmeasured");
}
