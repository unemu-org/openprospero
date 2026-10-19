/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S07: identify the payload thread's stack, without a deliberate user fault.
 * Raw calls: 20 getpid, 202 kern.proc.vmmap, 194 getrlimit(RLIMIT_STACK=3).
 * No libc, writable statics, mapping changes, or reads/writes at probed addresses.
 * Run with other host threads quiescent. This may be a loader thread, NOT main.
 * Capture rsp before the C prologue; the snapshot includes our 64 KiB scratch
 * frame and runtime calls, so it is not a pristine pre-payload stack snapshot.
 *
 * FreeBSD release/9.0.0 sys/sys/user.h (local pinned 4e26149e5c0c):
 * int size/type @0/4; uint64 start/end/offset/fileid @8/16/24/32;
 * uint32 fsid @40; int flags/resident/private/prot/ref/shadow/vntype
 * @44/48/52/56/60/64/68; uint64 vnsize @72; uint32 rdev @80;
 * uint16 mode/status @84/86; int spare[12] @88; char path[1024] @136.
 * Full sizeof=1160; sysctl packs to structsize. Run1: 144-byte records,
 * empty first 8 path bytes in the three dumped entries. Never require a path.
 * Run1 entries: [4000,38000) t1 p7 f0; [400000,474000) t9 p7 f7;
 * [474000,478000) t9 p1 f1. PS4 type9 is NOT FreeBSD15 GUARD.
 * FreeBSD9 exports only COW/NEEDS_COPY/NOCOREDUMP=1/2/4, no growth flags.
 * Preserve all raw flags; do not label 0x10/0x20 from FreeBSD15 as PS4 growth.
 * Main stack is a candidate: highest RW entry below queried KERN_USRSTACK.
 * Output: one short line per entry, no filtering; >96 => explicit SKIP
 * (never a partial map). Expected 79 entries => <100 lines incl. markers.
 * No memory at reported addresses is touched. .expected stays empty for rev2.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

#define SNAPLEN 0x10000UL
#define CEILING 0x800000000000UL
#define NO_ENTRY (~0UL)
#define MAX_ENTRIES 96U
#define ENTRY_MIN 144UL
#define ENTRY_MAX 1160UL
#define KVE_TYPE 4
#define KVE_START 8
#define KVE_END 16
#define KVE_FLAGS 44
#define KVE_PROT 56

/* The console destroys r8/r9/r10 too, beyond the architectural rcx/r11. */
static long sys3(long nr, long a, long b, long c, int *failed)
{
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+d"(c)
                     : "D"(a), "S"(b)
                     : "rcx", "r11", "r8", "r9", "r10", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static unsigned long word(const unsigned char *p, unsigned bytes)
{
    unsigned long value = 0;
    unsigned i;
    for (i = 0; i < bytes; i++)
        value |= (unsigned long)p[i] << (8 * i);
    return value;
}

/* Both read-only sysctls explicitly pass newp/newlen=0. */
static long sysctl_read(const int *mib, long n, void *buf, ps4abi_size *len,
                        int *failed)
{
    register long r10 __asm__("r10") = (long)len;
    register long r8 __asm__("r8") = 0;
    register long r9 __asm__("r9") = 0;
    long rc = 202, buffer_arg = (long)buf;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(rc), "=r"(carry), "+r"(r10), "+r"(r8),
                       "+r"(r9), "+d"(buffer_arg)
                     : "D"((long)mib), "S"(n)
                     : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return rc;
}

/* Validate framing, not FreeBSD15's type meanings, paths or growth bits.
 * All field reads below remain inside the returned snapshot.
 */
static int validate(const unsigned char *buf, unsigned long len, unsigned *count)
{
    unsigned long at = 0, last = 0;
    *count = 0;
    while (at < len) {
        const unsigned char *p = buf + at;
        unsigned long size, start, end;
        if (len - at < ENTRY_MIN)
            return 0;
        size = word(p, 4);
        start = word(p + KVE_START, 8);
        end = word(p + KVE_END, 8);
        if (size < ENTRY_MIN || size > ENTRY_MAX || size > len - at ||
            (size & 7) || start >= end || start < last || end > CEILING ||
            ((start | end) & 0xfff))
            return 0;
        (*count)++;
        last = end;
        at += size;
    }
    return *count != 0;
}

static void print_map(const unsigned char *buf, unsigned long len,
                      unsigned long rsp, unsigned long usrstack, unsigned count)
{
    unsigned long at = 0, main_at = NO_ENTRY, rsp_at = NO_ENTRY;
    unsigned index = 0;
    int code_seen = 0;
    /* Sorted map: the last RW mapping wholly below usrstack is the highest.
     * This heuristic cannot prove thread ownership. No FreeBSD9 growth bits.
     */
    while (at < len) {
        const unsigned char *p = buf + at;
        unsigned long start = word(p + KVE_START, 8);
        unsigned long end = word(p + KVE_END, 8);
        unsigned prot = (unsigned)word(p + KVE_PROT, 4);
        if (start <= rsp && rsp < end)
            rsp_at = at;
        if (usrstack && end <= usrstack && (prot & 3) == 3)
            main_at = at;
        at += word(p, 4);
    }
    at = 0;
    while (at < len) {
        const unsigned char *p = buf + at;
        unsigned long start = word(p + KVE_START, 8);
        unsigned long end = word(p + KVE_END, 8);
        int code = start <= (unsigned long)ps4abi_main &&
                   (unsigned long)ps4abi_main < end;
        code_seen |= code;
        ps4abi_record("stack", "#%u %lx-%lx size=%lx p=%x t=%u f=%x%s%s%s",
                      index, start, end, end - start,
                      (unsigned)word(p + KVE_PROT, 4),
                      (unsigned)word(p + KVE_TYPE, 4),
                      (unsigned)word(p + KVE_FLAGS, 4),
                      at == rsp_at ? " RSP" : "", code ? " CODE" : "",
                      at == main_at && at != rsp_at ? " MAIN?" : "");
        index++;
        at += word(p, 4);
    }
    ps4abi_record("stack", "map entries=%u all printed; size/p/f hex; RSP=%s CODE=%s",
                  count, rsp_at == NO_ENTRY ? "missing" : "found",
                  code_seen ? "found" : "missing");
    ps4abi_record("stack", "MAIN?=%s; highest RW below usrstack, ownership unproven",
                  main_at == NO_ENTRY ? "unavailable" :
                  main_at == rsp_at ? "same as payload RSP; no distinct candidate" :
                  "marked candidate");
}

/* Tail-jumped to with the original function-entry rsp in rdi. */
__attribute__((used, noinline))
static void stack_main(unsigned long entry_rsp)
{
    unsigned char buf[SNAPLEN];
    unsigned long limits[2] = { 0xa5a5a5a5a5a5a5a5UL, 0xa5a5a5a5a5a5a5a5UL };
    unsigned long usrstack = 0;
    ps4abi_size len = sizeof(buf), top_len = sizeof(usrstack);
    int mib[4] = { 1, 14, 32, 0 }, top_mib[2] = { 1, 33 }, failed;
    unsigned count;
    long pid, rc;

    ps4abi_record("stack", "rev2 entry rsp=0x%lx code=0x%lx; payload thread is not main; scratch=64KiB",
                  entry_rsp, (unsigned long)ps4abi_main);
    rc = sys3(194, 3, (long)limits, 0, &failed);
    ps4abi_record("stack", "getrlimit194 STACK=3 rc=%ld failed=%d cur=0x%lx max=0x%lx (run1: both 2MiB)",
                  rc, failed, limits[0], limits[1]);
    pid = sys3(20, 0, 0, 0, &failed);
    ps4abi_record("stack", "getpid20 rc %ld failed %d (OpenProspero: ENOSYS 78; vmmap setup unavailable)", pid, failed);
    if (failed || pid <= 0 || pid > 0x7fffffffL)
        goto unavailable;
    mib[3] = (int)pid;
    rc = sysctl_read(top_mib, 2, &usrstack, &top_len, &failed);
    ps4abi_record("stack", "usrstack202 mib=1,33 rc=%ld failed=%d len=%lu top=0x%lx",
                  rc, failed, top_len, usrstack);
    if (failed || rc != 0 || top_len != sizeof(usrstack) ||
        usrstack == 0 || usrstack > CEILING)
        usrstack = 0;
    rc = sysctl_read(mib, 4, buf, &len, &failed);
    ps4abi_record("stack", "vmmap202 rc=%ld failed=%d len=%lu cap=%lu",
                  rc, failed, len, SNAPLEN);
    if (failed || rc != 0 || len == 0 || len > sizeof(buf))
        goto unavailable;
    if (!validate(buf, len, &count)) {
        ps4abi_record("stack", "SKIP decode: invalid FreeBSD9 packed framing/ranges");
        goto unavailable;
    }
    if (count > MAX_ENTRIES) {
        ps4abi_record("stack", "SKIP map: %u entries exceed %u-line-entry budget; no partial map",
                      count, MAX_ENTRIES);
        goto unavailable;
    }
    ps4abi_record("stack", "FreeBSD9 fields: flags@44 prot@56; type9 PS4-specific; growth bits unverified, raw flags only");
    print_map(buf, len, entry_rsp, usrstack, count);
    ps4abi_record("stack", "guard/growth SKIP: no deliberate fault, no mapping changes, no access to reported addresses");
    return;
unavailable:
    ps4abi_record("stack", "stack/guard/growth SKIP: no complete decoded map; no access to reported addresses");
}

__attribute__((naked)) void ps4abi_main(void)
{
    __asm__ volatile("mov %rsp, %rdi\n\tjmp stack_main");
}
