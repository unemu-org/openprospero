/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-gf6.30 console question: what does attr 0x100 mean for Sony event flags 538-546, and what
 * handle does a named open return? See docs/research/t2-evf-named.md (section "Console experiment").
 * Raw syscalls only (538 create, 539 delete, 540 open, 541 close, 542 wait, 543 poll, 544 set);
 * the wrappers in libkernel add nothing (m3-evf.md). Every raw result is printed: success as a
 * hex value, failure as the raw errno.
 *
 * Parts A-D touch only flags this process creates, under names with its pid in them, and delete
 * them at the end. Part E opens system flags by name and is read-only: open, a zero-mask poll, an
 * all-bits OR poll without a clear mode (a snapshot), a second open and close of both handles. It
 * never sets, clears, cancels, waits on or deletes a flag it did not create. Closing an opened
 * handle is what SysCore itself does with SceBootStatusFlags (open, set, close) at boot.
 * One string per list, not an array of pointers: the payload must carry no relocation.
 *
 * exp-host budget-us 20000000
 * ps4-abi table
 */
#include "ps4abi.h"

typedef ps4abi_u64 u64;

static long sys6(long nr, long a, long b, long c, long d, long e, int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = 0;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

#define SYS_GETPID 20
#define EVF_CREATE 538
#define EVF_DELETE 539
#define EVF_OPEN 540
#define EVF_CLOSE 541
#define EVF_WAIT 542
#define EVF_POLL 543
#define EVF_SET 544
#define MODE_AND 0x1
#define MODE_OR 0x2
#define SENTINEL 0x5a5a5a5a5a5a5a5aUL
#define ALL_BITS 0xffffffffffffffffUL

/* Success: the raw value (>= 0). Failure: minus the raw errno. */
static long rec(const char *what, const char *arg, long rc, int failed)
{
    if (failed)
        ps4abi_record("evfn", "%s %s -> errno %ld", what, arg, rc);
    else
        ps4abi_record("evfn", "%s %s -> 0x%lx", what, arg, rc);
    return failed ? -rc : rc;
}

static long create(const char *name, unsigned attr, u64 bits)
{
    int f;
    long rc = sys6(EVF_CREATE, (long)name, attr, (long)bits, 0, 0, &f);
    ps4abi_record("evfn", "create attr 0x%x bits 0x%lx", attr, bits);
    return rec("create", name, rc, f);
}

static long open_name(const char *name)
{
    int f;
    long rc = sys6(EVF_OPEN, (long)name, 0, 0, 0, 0, &f);
    return rec("open", name, rc, f);
}

static long by_id(const char *what, long nr, long id, u64 bits)
{
    char arg[24];
    int f, i;
    long rc = sys6(nr, id, (long)bits, 0, 0, 0, &f);
    for (i = 0; i < 8; i++)
        arg[i] = "0123456789abcdef"[(id >> (28 - 4 * i)) & 0xf];
    arg[8] = 0;
    return rec(what, arg, rc, f);
}

static long evf_poll(const char *why, long id, u64 bits, unsigned mode)
{
    u64 res = SENTINEL;
    int f;
    long rc = sys6(EVF_POLL, id, (long)bits, mode, (long)&res, 0, &f);
    ps4abi_record("evfn", "poll %s id 0x%lx bits 0x%lx mode 0x%x -> %s %ld result 0x%lx", why, id,
                  bits, mode, f ? "errno" : "ok", rc, res);
    return f ? -rc : rc;
}

static long wait_us(const char *why, long id, u64 bits, unsigned mode, unsigned us)
{
    u64 res = SENTINEL;
    unsigned left = us;
    int f;
    long rc = sys6(EVF_WAIT, id, (long)bits, mode, (long)&res, (long)&left, &f);
    ps4abi_record("evfn", "wait %s id 0x%lx bits 0x%lx mode 0x%x timeout %u -> %s %ld result 0x%lx left %u",
                  why, id, bits, mode, us, f ? "errno" : "ok", rc, res, left);
    return f ? -rc : rc;
}

static int len(const char *s)
{
    int n = 0;
    while (s[n])
        n++;
    return n;
}

/* out = base + tag + 8 hex digits of pid, then padded with 'x' up to pad characters. */
static void mkname(char *out, const char *base, char tag, unsigned pid, int pad)
{
    int i = 0, j;
    while (*base)
        out[i++] = *base++;
    out[i++] = tag;
    for (j = 0; j < 8; j++)
        out[i++] = "0123456789abcdef"[(pid >> (28 - 4 * j)) & 0xf];
    while (i < pad)
        out[i++] = 'x';
    out[i] = 0;
}

void ps4abi_main(void)
{
    /* Attr matrix (part C). Bits seen at 11.00 call sites: 0x133. The rest probe validation. */
    static const unsigned attrs[] = { 0x0, 0x1, 0x2, 0x10, 0x20, 0x21, 0x100, 0x120, 0x121, 0x3,
                                      0x30, 0x200, 0x400, 0x1000 };
    /* Part E. ShellCore creates the 0x120 ones and SceAutoMounterHddEventFlag (0x21); nothing in
     * the 11.00 module set creates SceBootStatusFlags, SceSysCoreReboot or SceSysCoreSuspend. */
    const char *names = "SceBootStatusFlags\0SceShellCoreUtilUIStatus\0SceSystemStateMgrInfo\0"
                         "SceLncUtilSystemStatus\0SceAutoMounterHddEventFlag\0SceSysCoreReboot\0"
                         "SceSysCoreSuspend\0SceShellCoreUtilRunLevel\0SceDecidIpcUnmountEventFlg\0";
    char a[80], b[80], c[80];
    unsigned pid, i;
    long ca, cb, o1, o2, dup, x;
    int f;

    pid = (unsigned)sys6(SYS_GETPID, 0, 0, 0, 0, 0, &f);
    ps4abi_record("evfn", "pid %u", pid);

    /* A: one shared flag, two opens, shared state, opener close/delete, duplicate name. */
    ps4abi_record("evfn", "part A");
    mkname(a, "OpEvfA", '_', pid, 0);
    ca = create(a, 0x121, 0x5);
    if (ca >= 0) {
        o1 = open_name(a);
        o2 = open_name(a);
        if (o1 >= 0) {
            evf_poll("A.opener-sees-initial", o1, ALL_BITS, MODE_OR);
            by_id("set", EVF_SET, o1, 0x10);
            evf_poll("A.creator-sees-set", ca, 0x10, MODE_AND);
        }
        if (o2 >= 0) {
            wait_us("A.wait-satisfied", o2, 0x1, MODE_OR, 0);
            wait_us("A.wait-timeout", o2, 0x100, MODE_AND, 1000);
        }
        dup = create(a, 0x121, 0x0);
        if (dup >= 0) {
            x = open_name(a);
            if (x >= 0) {
                evf_poll("A.open-after-dup(0x15=oldest,EBUSY=newest)", x, ALL_BITS, MODE_OR);
                by_id("close", EVF_CLOSE, x, 0);
            }
            by_id("delete", EVF_DELETE, dup, 0);
        }
        if (o1 >= 0) {
            by_id("close", EVF_CLOSE, o1, 0);
            evf_poll("A.closed-handle", o1, 0x1, MODE_OR);
            evf_poll("A.creator-after-opener-close", ca, 0x1, MODE_OR);
        }
        if (o2 >= 0) {
            by_id("delete", EVF_DELETE, o2, 0);
            evf_poll("A.creator-after-opener-delete", ca, 0x1, MODE_OR);
            x = open_name(a);
            if (x >= 0)
                by_id("close", EVF_CLOSE, x, 0);
        }
        by_id("delete", EVF_DELETE, ca, 0);
        x = open_name(a);
        if (x >= 0)
            by_id("close", EVF_CLOSE, x, 0);
    }

    /* B: the creator closes (not deletes) its own handle while an opener holds one. */
    ps4abi_record("evfn", "part B");
    mkname(b, "OpEvfB", '_', pid, 0);
    cb = create(b, 0x121, 0x1);
    if (cb >= 0) {
        o1 = open_name(b);
        by_id("close", EVF_CLOSE, cb, 0);
        evf_poll("B.creator-closed-handle", cb, 0x1, MODE_OR);
        if (o1 >= 0)
            evf_poll("B.opener-after-creator-close", o1, 0x1, MODE_OR);
        x = open_name(b);
        if (x >= 0)
            by_id("close", EVF_CLOSE, x, 0);
        if (o1 >= 0)
            by_id("delete", EVF_DELETE, o1, 0);
        by_id("delete", EVF_DELETE, cb, 0);
        x = open_name(b);
        if (x >= 0)
            by_id("close", EVF_CLOSE, x, 0);
    }

    /* C: which attrs create succeeds with, and which make the name openable. */
    ps4abi_record("evfn", "part C");
    for (i = 0; i < sizeof(attrs) / sizeof(attrs[0]); i++) {
        mkname(c, "OpEvfC", (char)('a' + i), pid, 0);
        x = create(c, attrs[i], 0);
        if (x < 0)
            continue;
        o1 = open_name(c);
        if (o1 >= 0)
            by_id("close", EVF_CLOSE, o1, 0);
        by_id("delete", EVF_DELETE, x, 0);
    }

    /* D: name edges. Lengths 31, 32, 33 and 64; open by the full name and by its 31-byte prefix. */
    ps4abi_record("evfn", "part D");
    open_name("");
    sys6(EVF_OPEN, 0, 0, 0, 0, 0, &f);
    ps4abi_record("evfn", "open NULL -> %s", f ? "failed" : "ok");
    {
        static const int lens[] = { 31, 32, 33, 64 };
        for (i = 0; i < sizeof(lens) / sizeof(lens[0]); i++) {
            mkname(c, "OpEvfD", (char)('a' + i), pid, lens[i]);
            ps4abi_record("evfn", "name length %d", len(c));
            x = create(c, 0x121, 0);
            if (x < 0)
                continue;
            o1 = open_name(c);
            if (o1 >= 0)
                by_id("close", EVF_CLOSE, o1, 0);
            c[31] = 0;
            o1 = open_name(c);
            if (o1 >= 0)
                by_id("close", EVF_CLOSE, o1, 0);
            by_id("delete", EVF_DELETE, x, 0);
        }
    }

    /* E: system flags, read-only. */
    ps4abi_record("evfn", "part E");
    for (; *names; names += len(names) + 1) {
        o1 = open_name(names);
        if (o1 < 0)
            continue;
        evf_poll("E.zero-mask", o1, 0, MODE_OR);
        evf_poll("E.snapshot", o1, ALL_BITS, MODE_OR);
        o2 = open_name(names);
        if (o2 >= 0)
            by_id("close", EVF_CLOSE, o2, 0);
        by_id("close", EVF_CLOSE, o1, 0);
    }
    ps4abi_record("evfn", "done");
}
