/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * Host-only S22 helpers. No SDK objects, firmware instructions or service code.
 */
#ifndef S22_COMMON_H
#define S22_COMMON_H
#include "dynlib_common.h"

typedef ps4abi_u64 u64;
typedef ps4abi_u32 u32;
typedef int (*s22_stub_fn)(u32, int, int *, void *, u64, u64);
typedef int (*s22_query_fn)(void *, void **, void **, int *);
typedef int (*s22_thread_fn)(void **, const void *, void *(*)(void *), void *, const char *);
static u64 (*s22_raw_clock)(void);

static inline void s22_copy(void *dst, const void *src, u64 n)
{
    unsigned char *d = dst;
    const unsigned char *s = src;
    while (n--) *d++ = *s++;
}
static inline void s22_fill(void *dst, unsigned char c, u64 n)
{
    unsigned char *d = dst;
    while (n--) *d++ = c;
}
static inline u64 s22_u64(const void *p, unsigned off)
{
    u64 n;
    s22_copy(&n, (const unsigned char *)p + off, 8);
    return n;
}
static inline u32 s22_u32(const void *p, unsigned off)
{
    u32 n;
    s22_copy(&n, (const unsigned char *)p + off, 4);
    return n;
}
static inline void s22_put64(void *p, unsigned off, u64 n)
{ s22_copy((unsigned char *)p + off, &n, 8); }
static inline void s22_put32(void *p, unsigned off, u32 n)
{ s22_copy((unsigned char *)p + off, &n, 4); }
static inline void s22_name(void *p, unsigned off, const char *name)
{
    unsigned char *d = (unsigned char *)p + off;
    unsigned i;
    for (i = 0; i < 24 && name[i]; ++i) d[i] = (unsigned char)name[i];
    d[i] = 0;
}
static inline void s22_hex(const char *what, const void *p, unsigned n)
{
    const unsigned char *b = p;
    const char hex[] = "0123456789abcdef";
    unsigned off, j;
    for (off = 0; off < n; off += 32) {
        char line[65];
        unsigned count = n - off < 32 ? n - off : 32;
        for (j = 0; j < count; ++j) {
            line[2*j] = hex[b[off+j] >> 4];
            line[2*j+1] = hex[b[off+j] & 15];
        }
        line[2*count] = 0;
        ps4abi_record("s22", "%s +0x%x %s", what, off, line);
    }
}
static inline long s22_raw(u32 op, int kid, int *out, void *args, u64 size,
                           u64 cookie, int *carry)
{
    long nr = 622;
    register long r10 __asm__("r10") = (long)args;
    register u64 r8 __asm__("r8") = size;
    register u64 r9 __asm__("r9") = cookie;
    unsigned char cf;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=r"(cf), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"((u64)op), "S"((long)kid), "d"(out)
        : "rcx", "r11", "memory", "cc");
    *carry = cf != 0;
    return nr;
}
static inline int s22_firmware(void)
{
    struct { u64 pre, value[5], post; } sw = { 0x12345678, { 0x28 }, 0x87654321 };
    ps4abi_fn fn = ps4abi_resolve("sceKernelGetSystemSwVersion");
    int rc;
    if (!fn) return 0;
    rc = ((int (*)(void *))fn)(sw.value);
    ps4abi_record("s22", "firmware rc 0x%x version 0x%x; host TMPS10054 only",
                  (unsigned)rc, s22_u32(sw.value, 0x24));
    return sw.pre == 0x12345678 && sw.post == 0x87654321 && rc == 0 && (s22_u32(sw.value, 0x24) & 0xffff0000U) == 0x11000000U;
}

/* Host extension is weak so standalone payload sources still compile. */
extern void ps4abi_host_incomplete(const char *) __attribute__((weak));
static unsigned s22_call_serial;
static unsigned s22_failure;
#define s22_failed __atomic_load_n(&s22_failure, __ATOMIC_ACQUIRE)
static int (*s22_pause)(unsigned);
static void (*s22_exit_process)(int);
extern int ps4abi_host_flush(void) __attribute__((weak));
static const char *s22_active_op = "setup";
static const char *s22_dispatch_op = "not running";
static const char *s22_subcase = "setup";
static s22_thread_fn s22_create_thread;
static unsigned s22_watch_done;
static void (*s22_watch_body)(void *);
static void *s22_watch_arg;
static inline void s22_fail(const char *why);
/* A failed checkpoint (fsync, or an earlier failed log write that the host
 * reports through the same call) makes the whole run incomplete: no run.end,
 * and the composite stops before the next subcase. */
static inline void s22_flush_evidence(void)
{
    if (ps4abi_host_flush && !ps4abi_host_flush()) s22_fail("evidence checkpoint failed");
}
static inline void s22_operation(const char *op)
{ __atomic_store_n(&s22_active_op, op, __ATOMIC_RELEASE); }

static u64 (*s22_clock)(void);
static int (*s22_thread_id)(void);
struct s22_timespec { long sec, nsec; };
static int (*s22_wall_clock)(int, struct s22_timespec *);
static int (*s22_timed_join)(void *, void **, const struct s22_timespec *);

/* Preallocated fatal evidence, published once. Only the logger does I/O;
 * neither fatal caller waits for it nor joins it. States: idle, filling,
 * ready, normal stop. A blocked logger dies with the process. */
static char s22_fatal_message[512];
static unsigned s22_fatal_state;
static void *s22_fatal_logger(void *unused)
{
    unsigned state;
    (void)unused;
    do {
        state = __atomic_load_n(&s22_fatal_state, __ATOMIC_ACQUIRE);
        if (state == 3) return 0;
        if (state != 2) s22_pause(1000);
    } while (state != 2);
    ps4abi_record("s22", "%s", s22_fatal_message); /* Best effort; no fsync. */
    return 0;
}
static inline unsigned s22_fatal_append(unsigned at, const char *text)
{
    while (at < sizeof(s22_fatal_message)-1 && *text)
        s22_fatal_message[at++] = *text++;
    s22_fatal_message[at] = 0;
    return at;
}
static void s22_fatal_exit(const char *kind, const char *why)
{
    unsigned idle = 0;
    if (__atomic_compare_exchange_n(&s22_fatal_state, &idle, 1, 0,
                                    __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        unsigned at = s22_fatal_append(0, kind);
        at = s22_fatal_append(at, ": ");
        at = s22_fatal_append(at, s22_subcase);
        at = s22_fatal_append(at, " stuck in ");
        at = s22_fatal_append(at, __atomic_load_n(&s22_active_op, __ATOMIC_ACQUIRE));
        at = s22_fatal_append(at, "; dispatcher ");
        at = s22_fatal_append(at, __atomic_load_n(&s22_dispatch_op, __ATOMIC_ACQUIRE));
        at = s22_fatal_append(at, "; ");
        at = s22_fatal_append(at, why);
        s22_fatal_append(at, "; process exit after 100000us grace; no run.end");
        __atomic_store_n(&s22_fatal_state, 2, __ATOMIC_RELEASE);
    }
    /* These resolved clock/sleep primitives do no logging or filesystem I/O.
     * The deadline is independent of logger progress, including a blocked write. */
    u64 deadline = s22_clock()+100000;
    while (s22_clock() < deadline) s22_pause(1000);
    s22_exit_process(1);
    __builtin_trap(); /* _exit must not return. */
}

static inline void s22_fail(const char *why)
{
    __atomic_store_n(&s22_failure, 1, __ATOMIC_RELEASE);
    ps4abi_record("s22", "INCOMPLETE %s; abort remaining subcases", why);
    if (ps4abi_host_incomplete) ps4abi_host_incomplete(why);
}
/* Fatal teardown failure: process exit owns the lifetime boundary. No worker
 * can outlive this title, and no run.end or C++ cleanup follows. */
static inline void s22_halt(const char *why)
{
    s22_fatal_exit("teardown", why);
}
static inline ps4abi_fn s22_call(const char *label, const char *name)
{
    const char hex[] = "0123456789abcdef";
    char tag[48];
    unsigned i = 0, j, serial = __atomic_add_fetch(&s22_call_serial, 1, __ATOMIC_RELAXED);
    while (label[i] && i < 32) { tag[i] = label[i]; ++i; }
    tag[i++] = '.';
    for (j = 0; j < 8; ++j) tag[i++] = hex[(serial >> (28-4*j)) & 15];
    tag[i] = 0;
    return ps4abi_call(tag, name);
}
static inline int s22_runtime(void)
{
    s22_thread_id = (int (*)(void))ps4abi_resolve("scePthreadGetthreadid");
    s22_exit_process = (void (*)(int))ps4abi_resolve("_exit");
    s22_create_thread = (s22_thread_fn)ps4abi_resolve("scePthreadCreate");
    s22_clock = (u64 (*)(void))ps4abi_resolve("sceKernelGetProcessTime");
    s22_raw_clock = s22_clock;
    s22_pause = (int (*)(unsigned))ps4abi_resolve("sceKernelUsleep");
    /* POSIX ABI from the local pthread.h / pthread_join(3), absolute realtime.
     * Do not guess scePthreadTimedjoin's undocumented timeout ABI. */
    s22_wall_clock = (int (*)(int, struct s22_timespec *))ps4abi_resolve("clock_gettime");
    s22_timed_join = (int (*)(void *, void **, const struct s22_timespec *))
        ps4abi_resolve("pthread_timedjoin_np");
    if (!s22_thread_id || !s22_exit_process || !s22_create_thread || !s22_clock || !s22_pause || !s22_wall_clock || !s22_timed_join) {
        s22_fail("bounded runtime unavailable; no workers started");
        return 0;
    }
    return 1;
}
static inline void s22_join(void *thread)
{
    s22_operation("bounded join");
    struct { u64 pre; struct s22_timespec value; u64 post; } until = {
        0x12345678, { 0, 0 }, 0x87654321
    };
    int rc;
    if (!thread) return;
    if (s22_wall_clock(0, &until.value) || until.pre != 0x12345678 || until.post != 0x87654321)
        s22_halt("join clock failed");
    ++until.value.sec;
    ps4abi_record("s22", "before bounded join thread %p absolute %ld.%ld", thread, until.value.sec, until.value.nsec);
    rc = s22_timed_join(thread, 0, &until.value);
    ps4abi_record("s22", "bounded join rc 0x%x", (unsigned)rc);
    if (rc) s22_halt("worker not joined; close title; no run.end");
}
static void *s22_watch_worker(void *unused)
{
    (void)unused;
    s22_watch_body(s22_watch_arg);
    __atomic_store_n(&s22_watch_done, 1, __ATOMIC_RELEASE);
    return 0;
}
/* Inner per-subcase check: records which op is stuck and exits. Termination of
 * the whole run (including resolution, logging, joins, checkpoints, run.end and
 * the host's final fsync/close) is guaranteed by the host's process-wide run
 * enforcer, armed before run.begin and never disarmed (exp-host budget-us). */
static inline int s22_watchdog(const char *name, void (*body)(void *), void *arg)
{
    struct { u64 pre; void *value; u64 post; } thread = { 0x12345678, 0, 0x87654321 };
    struct { u64 pre; void *value; u64 post; } logger = { 0x12345678, 0, 0x87654321 };
    u64 deadline;
    int rc;
    if (s22_failed) return 0;
    if (!s22_runtime()) return 0;
    s22_subcase = name; s22_watch_body = body; s22_watch_arg = arg;
    __atomic_store_n(&s22_fatal_state, 0, __ATOMIC_RELEASE);
    rc = s22_create_thread(&logger.value, 0, s22_fatal_logger, 0, "OpS22FatalLog");
    if (logger.pre != 0x12345678 || logger.post != 0x87654321)
        s22_halt("logger thread output canary changed");
    if (rc || !logger.value) s22_halt("fatal logger startup failed");
    s22_operation("worker startup");
    __atomic_store_n(&s22_watch_done, 0, __ATOMIC_RELEASE);
    ps4abi_record("s22", "subcase.begin %s watchdog 15000000us; timeout exits whole process", name);
    deadline = s22_clock()+15000000;
    rc = s22_create_thread(&thread.value, 0, s22_watch_worker, 0, "OpS22Case");
    if (thread.pre != 0x12345678 || thread.post != 0x87654321)
        s22_halt("subcase thread output canary changed");
    if (rc) {
        if (thread.value) s22_halt("failed create returned a thread handle");
        __atomic_store_n(&s22_fatal_state, 3, __ATOMIC_RELEASE);
        s22_join(logger.value);
        s22_fail("subcase worker create failed"); return 0;
    }
    if (!thread.value) s22_halt("successful create returned no thread handle");
    while (!__atomic_load_n(&s22_watch_done, __ATOMIC_ACQUIRE) && s22_clock() < deadline)
        s22_pause(1000);
    if (!__atomic_load_n(&s22_watch_done, __ATOMIC_ACQUIRE))
        s22_fatal_exit("watchdog", "subcase deadline expired");
    s22_join(thread.value);
    __atomic_store_n(&s22_fatal_state, 3, __ATOMIC_RELEASE);
    s22_join(logger.value);
    ps4abi_record("s22", "subcase.end %s complete %d; worker joined", name, !s22_failed);
    s22_flush_evidence();
    return !s22_failed;
}
#define S22_GUARD 0x1122334455667788UL
#define S22_GUARDED(type) struct { u64 pre; type value; u64 post; }
#define S22_INIT(value_) { S22_GUARD, value_, S22_GUARD }
#define S22_OK(g) ((g).pre == S22_GUARD && (g).post == S22_GUARD)
static inline int s22_guards(int ok)
{
    ps4abi_record("s22", "output guards %d", ok);
    if (!ok) s22_halt("output canary changed; do not trust memory for cleanup");
    return ok;
}
#endif
