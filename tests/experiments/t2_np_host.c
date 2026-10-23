/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.42: passive process census; STOP before IPMI owner discovery.
 * Only getpid and read-only kern.proc sysctls, plus our scratch mmap/munmap.
 * No 622, namedobj, service call, module load, process-memory or kernel read.
 * See docs/research/t2-np-host.md for the ABI boundary and owner decision.
 *
 * kinfo_proc offsets are an upstream FreeBSD 9 amd64 layout hypothesis,
 * also used by t2_syscore_threads.c, NOT a measured Orbis layout contract.
 * Require exact record size, own PID, and agreement of the self/list records.
 * Never print entire records: they include credentials and kernel pointers.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

#define NP_CAP (2UL << 20)
#define NP_GUARD 16UL
#define NP_MAP_SIZE (NP_CAP + 2 * NP_GUARD)
#define NP_KINFO_SIZE 0x440U
#define NP_PID 0x48U
#define NP_START 0x150U
#define NP_COMM 0x1bfU
#define NP_COMM_SIZE 20U

typedef unsigned char np_byte;
_Static_assert(sizeof(long) == 8 && sizeof(unsigned) == 4, "amd64 ABI scalars");
struct np_process {
    int pid;
    long sec, usec;
    char name[NP_COMM_SIZE];
};

/* Host doubles exercise the whole payload and reject every other syscall. */
#ifndef T2_NP_HOST_TEST
static long np_sys6(long nr, long a, long b, long c, long d, long e, long f,
                    int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"(a), "S"(b), "d"(c)
        : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}
#endif

static void np_copy(void *dst, const void *src, ps4abi_size n)
{
    np_byte *d = dst;
    const np_byte *s = src;
    while (n--) *d++ = *s++;
}

static unsigned np_u32(const np_byte *p)
{
    unsigned value;
    np_copy(&value, p, sizeof value);
    return value;
}

static int np_equal(const char *a, const char *b)
{
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

static void np_decode(const np_byte *p, struct np_process *out)
{
    out->pid = (int)np_u32(p + NP_PID);
    np_copy(&out->sec, p + NP_START, 8);
    np_copy(&out->usec, p + NP_START + 8, 8);
    np_copy(out->name, p + NP_COMM, NP_COMM_SIZE);
}

/* Redact malformed/non-basename names instead of emitting arbitrary text. */
static const char *np_name(const struct np_process *p)
{
    unsigned i;
    for (i = 0; i < NP_COMM_SIZE; i++) {
        unsigned c = (unsigned char)p->name[i];
        if (!c) return i ? p->name : "redacted";
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
              (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.'))
            return "redacted";
    }
    return "redacted";
}

static int np_time_valid(const struct np_process *p)
{
    return p->sec > 0 && p->usec >= 0 && p->usec < 1000000;
}

static const char *np_order(const struct np_process *p,
                           const struct np_process *shell, unsigned shells)
{
    if (shells != 1 || !np_time_valid(p) || !np_time_valid(shell))
        return "unknown";
    if (p->pid == shell->pid) return "self";
    if (p->sec == shell->sec && p->usec == shell->usec) return "same_start";
    if (p->sec < shell->sec || (p->sec == shell->sec && p->usec < shell->usec))
        return "before";
    return "after";
}

static int np_query(np_byte *map, unsigned sub, int pid, ps4abi_size *length)
{
    int mib[4] = { 1, 14, (int)sub, pid }, cf;
    unsigned i, guards = 1;
    long rc;
    for (i = 0; i < NP_GUARD; i++) {
        map[i] = 0xa5;
        map[NP_GUARD + NP_CAP + i] = 0x5a;
    }
    *length = NP_CAP;
    /* newp=NULL and newlen=0 are unconditional; no sysctl write variant. */
    rc = np_sys6(202, (long)mib, 4, (long)(map + NP_GUARD),
                 (long)length, 0, 0, &cf);
    for (i = 0; i < NP_GUARD; i++)
        guards &= map[i] == 0xa5 && map[NP_GUARD + NP_CAP + i] == 0x5a;
    ps4abi_record("np_host_private", "query sub %u pid %d rc %ld cf %d bytes %lu guards %u",
                  sub, pid, rc, cf, *length, guards);
    return !cf && !rc && guards && *length <= NP_CAP;
}

/* Validate the complete response before any presence/order claims. Refuse
 * partial buffers, unknown strides, duplicate PIDs, and a mismatched self.
 * No PID-order heuristic or fallback to an unrelated Sony proc subtree. */
static int np_validate(const np_byte *buf, ps4abi_size n,
                       const struct np_process *self)
{
    ps4abi_size off, prev;
    unsigned selves = 0;
    if (!n || n % NP_KINFO_SIZE) return 0;
    for (off = 0; off < n; off += NP_KINFO_SIZE) {
        struct np_process p;
        if (np_u32(buf + off) != NP_KINFO_SIZE) return 0;
        np_decode(buf + off, &p);
        if (p.pid < 0) return 0;
        for (prev = 0; prev < off; prev += NP_KINFO_SIZE)
            if ((int)np_u32(buf + prev + NP_PID) == p.pid) return 0;
        if (p.pid == self->pid) {
            unsigned i;
            if (p.sec != self->sec || p.usec != self->usec) return 0;
            for (i = 0; i < NP_COMM_SIZE; i++)
                if (p.name[i] != self->name[i]) return 0;
            selves++;
        }
    }
    return selves == 1;
}

static void np_unavailable(void)
{
    static const char *const names[] = {
        "SceNpMgrIpc", "SceNpService", "SceNpIdMapper"
    };
    unsigned i;
    for (i = 0; i < sizeof names / sizeof names[0]; i++)
        ps4abi_record("np_host_summary", "endpoint %s presence unknown owner unknown creation_order unknown method unavailable",
                      names[i]);
    ps4abi_record("np_host_summary", "endpoint_family SceNpMgr presence unknown owner unknown creation_order unknown method unavailable");
    ps4abi_record("np_host_summary", "decision stop_no_passive_owner_query");
}

void ps4abi_main(void)
{
    np_byte *map, *buf;
    struct np_process self, shell = { 0 };
    ps4abi_size n, off;
    unsigned shells = 0;
    long rc;
    int cf, me;
    const char *status = "unavailable";

    ps4abi_record("np_host_summary", "method passive_kern_proc layout upstream_hypothesis visibility caller_visible");
    rc = np_sys6(20, 0, 0, 0, 0, 0, 0, &cf);
    if (cf || rc <= 0 || rc > 0x7fffffffL) goto done;
    me = (int)rc;
    rc = np_sys6(477, 0, NP_MAP_SIZE, 3, 0x1002, -1, 0, &cf);
    if (cf || !rc) goto done;
    map = (np_byte *)rc;
    buf = map + NP_GUARD;
    if (!np_query(map, 1, me, &n)) goto unmap;
    status = "layout_unrecognized";
    if (n != NP_KINFO_SIZE || np_u32(buf) != NP_KINFO_SIZE ||
        (int)np_u32(buf + NP_PID) != me) goto unmap;
    np_decode(buf, &self);
    status = "unavailable";
    if (!np_query(map, 8, 0, &n)) goto unmap;
    status = "invalid_snapshot";
    if (!np_validate(buf, n, &self)) goto unmap;
    status = "complete";
    for (off = 0; off < n; off += NP_KINFO_SIZE) {
        struct np_process p;
        np_decode(buf + off, &p);
        if (np_equal(np_name(&p), "SceShellCore.elf")) {
            shell = p;
            shells++;
        }
    }
    ps4abi_record("np_host_summary", "process SceShellCore.elf presence %s identity %s",
                  shells ? "found" : "not_found", shells == 1 ? "unique" :
                  shells ? "ambiguous" : "unknown");
    for (off = 0; off < n; off += NP_KINFO_SIZE) {
        struct np_process p;
        np_decode(buf + off, &p);
        ps4abi_record("np_host_summary", "process %s presence found relative_to_shellcore %s",
                      np_name(&p), np_order(&p, &shell, shells));
        ps4abi_record("np_host_private", "process %s pid %d start_sec %ld start_usec %ld time_valid %d",
                      np_name(&p), p.pid, p.sec, p.usec, np_time_valid(&p));
    }
unmap:
    rc = np_sys6(73, (long)map, NP_MAP_SIZE, 0, 0, 0, 0, &cf);
    ps4abi_record("np_host_private", "scratch_release rc %ld cf %d", rc, cf);
done:
    ps4abi_record("np_host_summary", "census %s", status);
    np_unavailable();
}
