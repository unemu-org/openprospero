/* SPDX-License-Identifier: BSD-2-Clause
 * Build with build_orbsdk_image's original libkernel CRT recipe. Our PRX is
 * loaded by 594 after libkernel initialization; no extra link dependency.
 * Packet H runs each mode in a fresh process, native/native then translated:
 *   observe: exit 0, no OPLT operation or lazy-miss;
 *   forged: exactly one OPLT/601 from our text, CF=1/EINVAL, exit 0, no miss;
 *   real: exactly one OPLT/601 from the owned resolver, one diagnostic naming
 *     m2t3absent/m2t3absent/NID(xlate_lazy_missing), then SIGBUS/BUS_OBJERR.
 * Reject missing/truncated output, a return from real, generic signals and
 * translator exit 70. No guest handler is installed. The native supervisor
 * observes death; collect the exact trap code/address from kernel evidence.
 *
 * State lines contain LIVE OWN addresses and must remain in the private store.
 * Compare pending == continuation; OPLT handle/ordinal == this record; accepted
 * xc_rip == resolver+21, ksi_addr == resolver+19. For translated admission,
 * independently collect host tf_rip and establish it lies in translator text,
 * outside the resolver. Output alone cannot prove that RIP distinction.
 * H owns fixture registration, staging and the per-mode transcript validator;
 * use full signatures and relational address checks, never global masks.
 */
#include "sce_test.h"
#include "../dynlib/xlate_lazy.h"

static int same(const char *a, const char *b)
{
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

static int line(const char *s)
{
    int failed;
    i64 n = (i64)slen(s);
    return sc6(NR_WRITE, 1, (i64)s, n, 0, 0, 0, &failed) == n && !failed;
}

static int state_line(const struct xlate_lazy_state *s)
{
    static const char *names[] = {" slot=", " pending=", " continuation=",
        " plt0=", " resolver=", " ordinal=", " handle="};
    const u64 values[] = {s->slot, s->pending, s->continuation, s->plt0,
        s->resolver, s->ordinal, s->handle};
    static const char hex[] = "0123456789abcdef";
    char buffer[256];
    const char *p = "xlate-lazy: state";
    unsigned int n = 0, i, j;
    while (*p) buffer[n++] = *p++;
    for (i = 0; i < 7; i++) {
        p = names[i];
        while (*p) buffer[n++] = *p++;
        buffer[n++] = '0'; buffer[n++] = 'x';
        for (j = 0; j < 16; j++)
            buffer[n++] = hex[(values[i] >> (60 - 4 * j)) & 15];
    }
    buffer[n++] = '\n'; buffer[n] = 0;
    return line(buffer);
}

static u64 lookup(int handle, const char *name)
{
    u64 address = 0;
    int failed;
    i64 r = sc6(591, handle, (i64)name, (i64)&address, 0, 0, 0, &failed);
    return !failed && r == 0 ? address : 0;
}

int main(int argc, char **argv)
{
    struct xlate_lazy_state before, after;
    int (*inspect)(struct xlate_lazy_state *);
    int (*call)(void);
    int failed, handle = -1;
    i64 r;
    int observe, forged, real;

    if (argc != 2)
        return 10;
    observe = same(argv[1], "observe");
    forged = same(argv[1], "forged");
    real = same(argv[1], "real");
    if (!observe && !forged && !real)
        return 11;
    r = sc6(594, (i64)"/root/orbis/dynlib/xlate_lazy.prx", 0,
        (i64)&handle, 0, 0, 0, &failed);
    if (failed || r != 0 || handle < 0)
        return 12;
    inspect = (int (*)(struct xlate_lazy_state *))lookup(handle, "xlate_lazy_inspect");
    call = (int (*)(void))lookup(handle, "xlate_lazy_call");
    if (!inspect || !call)
        return 13;
    if (inspect(&before) != 0 || before.pending != before.continuation ||
        before.handle != (u64)handle || before.resolver == 0)
        return 14;
    if (!state_line(&before) || !line("xlate-lazy: pending verified\n"))
        return 15;
    if (observe)
        return line("xlate-lazy: observe done\n") ? 0 : 16;
    if (forged) {
        /* Valid context, wrong call site. Never call or impersonate the stub. */
        r = sc6(NR_MDBG, 0x4f504c54, handle, (i64)before.ordinal, 0, 0, 0, &failed);
        if (!failed || r != EINVAL)
            return 17;
        if (inspect(&after) != 0 || after.slot != before.slot ||
            after.pending != before.pending || after.continuation != before.continuation ||
            after.plt0 != before.plt0 || after.resolver != before.resolver ||
            after.ordinal != before.ordinal || after.handle != before.handle)
            return 18;
        return line("xlate-lazy: forged EINVAL unchanged\n") ? 0 : 19;
    }
    if (!line("xlate-lazy: real calling\n"))
        return 20;
    (void)call();
    (void)line("xlate-lazy: unexpected return\n");
    return 21;
}
