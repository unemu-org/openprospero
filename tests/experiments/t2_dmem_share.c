/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * op-mol.75: owner-approved 2026-10-25, supervisor-only retail experiment.
 * Only a new 2 MiB type-3 allocation, our two pipe pairs and our fork child.
 * Never contact a service, select another budget or use RFMEM. Fork precedes
 * allocation. Children use raw syscalls only; the parent alone logs records.
 * The single-ELF payload harness has no child-image staging/exec facility.
 * Pipe I/O is nonblocking, with finite attempts, monotonic deadlines and poll.
 * No user-space deadline can interrupt a stuck kernel ioctl; supervisor must
 * treat absence of the next record as incomplete, never retry automatically.
 * SIGCHLD/SIGPIPE dispositions are saved/restored; no inherited fd is closed.
 * No dereference unless a fresh, guarded 572 verifies this entire owned view
 * as CPU RW, direct memory, type 3. Only the two experiment sentinels are read.
 * Query/transfer/grant refusals are observations, never permission to elevate.
 * Record grammar and limits: docs/research/t2-dmem-sharing.md.
 * exp-host budget-us 60000000
 * ps4-abi table
 */
#include "ps4abi.h"

typedef ps4abi_u64 u64;
#define LENGTH 0x200000UL
#define CANARY 0xa55aa55a5aa55aa5UL
#define FIRST 0x19375b7d2468ace0UL
#define LAST  0x0eca8642d7b57391UL
#define ACK   0x13579bdf2468ace0UL
#define MAGIC 0x754d454dU
#define MAX_RECORDS 190U
#define GUARD(type) struct { u64 pre; type v; u64 post; }
#define INIT(g) do { fill(&(g), sizeof(g), 0xa5); zero(&(g).v, sizeof((g).v)); \
    (g).pre = (g).post = CANARY; } while (0)
#define INTACT(g) ((g).pre == CANARY && (g).post == CANARY && \
    padding(&(g).v, sizeof((g).v), &(g).post))
#define RECORD(c, ...) do { if ((c)->records < MAX_RECORDS) { \
    (c)->records++; ps4abi_record("dmem_share", __VA_ARGS__); \
    } else (c)->cut = 1; } while (0)

struct allocation { u64 start, end, len, align; unsigned type, pad; };
struct transfer { u64 token, len; unsigned selector, pad; };
struct protection { u64 token, len; int pid; unsigned prot; };
struct release { u64 token, len; };
struct gettype { u64 token, start, end; unsigned type, pad; };
struct directquery { unsigned container, flags, zero, pad; u64 token, info, size; };
struct info24 { u64 start, end; int type, pad; };
struct virtualquery { u64 start, end, offset; int prot, type; unsigned flags; char name[32]; unsigned pad; };
struct batch { u64 va, token, len; unsigned char prot, opaque[3]; unsigned op; };
struct timespec9 { long sec, nsec; };
struct poll9 { int fd; short events, revents; };
struct action9 { u64 handler; int flags; unsigned mask[4]; unsigned pad; };
struct result { long rc; int cf; unsigned guards; };
struct queries {
    struct result vq, gt, dq;
    u64 start, end, offset, gt_start, gt_end, dq_start, dq_end;
    unsigned prot, type, flags, gt_type, dq_type, valid, rw;
};
enum { READY, PREGRANT, GRANTED, DOWNGRADE, REVOKE, FINISH };
struct command { unsigned magic, phase; u64 token; unsigned container, initialized; };
struct report {
    unsigned magic, phase;
    struct result open, reserve, batch, promote, before, unmap, close;
    struct queries q;
    unsigned done, done_guard, before_prot, checked, matched, ack, fatal;
};
struct context {
    unsigned records, cut, baseline_count, baseline_valid;
    long deadline;
    struct { u64 kind, limit, used; } baseline[11];
};
_Static_assert(sizeof(struct allocation) == 40, "allocate ABI");
_Static_assert(sizeof(struct transfer) == 24, "transfer ABI");
_Static_assert(sizeof(struct protection) == 24, "protect ABI");
_Static_assert(sizeof(struct release) == 16 && sizeof(struct gettype) == 32, "range ABI");
_Static_assert(sizeof(struct directquery) == 40 && sizeof(struct info24) == 24, "query ABI");
_Static_assert(sizeof(struct virtualquery) == 72, "572 ABI");
_Static_assert(sizeof(struct batch) == 32 && __builtin_offsetof(struct batch, op) == 28, "548 entry");
_Static_assert(sizeof(struct action9) == 32 && sizeof(struct poll9) == 8, "signal/poll ABI");
_Static_assert(sizeof(struct report) <= 512, "one report fits minimum PIPE_BUF");

#ifndef T2_DMEM_SHARE_TEST
static long raw6(long nr, long a, long b, long c, long d, long e, long f, int *cf)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=qm"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"(a), "S"(b), "d"(c) : "rcx", "r11", "memory", "cc");
    *cf = carry != 0;
    return nr;
}
static long raw_pipe(int fd[2], int *cf)
{
    long nr = 42, second = 0;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1" : "+a"(nr), "=qm"(carry), "+d"(second)
        : : "rcx", "r11", "r8", "r9", "r10", "memory", "cc");
    *cf = carry != 0;
    if (!*cf) { fd[0] = (int)nr; fd[1] = (int)second; }
    return *cf ? nr : 0;
}
#endif

static void fill(void *p, unsigned n, unsigned char value)
{
    unsigned char *b = p;
    for (unsigned i = 0; i < n; i++) b[i] = value;
}
static void zero(void *p, unsigned n) { fill(p, n, 0); }
static void copy(void *to, const void *from, unsigned n)
{
    volatile unsigned char *d = to;
    const volatile unsigned char *s = from;
    for (unsigned i = 0; i < n; i++) d[i] = s[i];
}
/* Check the alignment padding too: an eight-byte write to a four-byte count
 * must not disappear into the compiler's padding before the tail canary. */
static int padding(const void *value, unsigned size, const void *tail)
{
    const unsigned char *p = (const unsigned char *)value + size;
    const unsigned char *end = tail;
    while (p < end) if (*p++ != 0xa5) return 0;
    return 1;
}
static struct result call(long nr, long a, long b, long c, long d, long e, long f)
{
    struct result r;
    r.rc = raw6(nr, a, b, c, d, e, f, &r.cf);
    r.guards = 1;
    return r;
}
static int success(struct result r) { return !r.cf && r.rc == 0 && r.guards; }
static int address(long va)
{
    return va > 0 && (u64)va <= 0x7fffffffffffffffUL - LENGTH && !(va & 0x3fff);
}
static struct result skipped(void)
{
    struct result r = { -1, -1, 1 };
    return r;
}
static void logcall(struct context *c, const char *stage, const char *op, struct result r)
{
    RECORD(c, "call stage %s op %s rc %ld cf %d guards %u", stage, op, r.rc, r.cf, r.guards);
}
static long now_ms(void)
{
    GUARD(struct timespec9) t;
    INIT(t);
    struct result r = call(232, 4, (long)&t.v, 0, 0, 0, 0);
    if (!success(r) || !INTACT(t) || t.v.sec < 0 || t.v.sec > 0x7fffffffffffffffL / 1000 - 60 ||
        t.v.nsec < 0 || t.v.nsec >= 1000000000) return -1;
    return t.v.sec * 1000 + t.v.nsec / 1000000;
}
/* Each complete packet has its own <=3s deadline, also bounded by the run.
 * Both ends are nonblocking. EOF, HUP, short I/O and EINTR never spin forever. */
static int packet(long fd, void *data, unsigned size, int writing, long run_end)
{
    unsigned offset = 0;
    long start = now_ms();
    if (start < 0) return 0;
    long end = start + 3000 < run_end ? start + 3000 : run_end;
    for (unsigned tries = 0; tries < 128 && offset < size; tries++) {
        long now = now_ms();
        if (now < 0 || now >= end) return 0;
        struct poll9 p = { (int)fd, writing ? 4 : 1, 0 };
        long left = end - now < 100 ? end - now : 100;
        struct result r = call(209, (long)&p, 1, left, 0, 0, 0);
        if (r.cf) { if (r.rc == 4) continue; return 0; }
        if (!r.rc) continue;
        if (!(p.revents & (writing ? 4 : 1))) return 0;
        r = call(writing ? 4 : 3, fd, (long)((char *)data + offset), size - offset, 0, 0, 0);
        if (r.cf) { if (r.rc == 4 || r.rc == 35) continue; return 0; }
        if (r.rc <= 0 || (unsigned long)r.rc > size - offset) return 0;
        offset += (unsigned)r.rc;
    }
    return offset == size;
}
static int nonblock(int fd)
{
    struct result r = call(92, fd, 3, 0, 0, 0, 0);
    return !r.cf && success(call(92, fd, 4, r.rc | 4, 0, 0, 0));
}
static int close_owned(int *fd)
{
    if (*fd >= 0) {
        struct result r = call(6, *fd, 0, 0, 0, 0, 0);
        *fd = -1; /* Never retry close against a potentially reused descriptor. */
        return success(r);
    }
    return 1;
}

static struct queries query(long fd, u64 token, unsigned container, long va)
{
    struct queries q;
    GUARD(struct virtualquery) v;
    GUARD(struct gettype) g;
    GUARD(struct directquery) d;
    GUARD(struct info24) info;
    zero(&q, sizeof q); INIT(v); INIT(g); INIT(d); INIT(info);
    q.vq = q.gt = q.dq = skipped();
    if (address(va)) q.vq = call(572, va, 0, (long)&v.v, sizeof v.v, 0, 0);
    q.vq.guards = INTACT(v);
    if (!q.vq.guards) return q;
    if (success(q.vq) && v.v.start <= (u64)va && v.v.end >= (u64)va + LENGTH &&
        v.v.start < v.v.end) {
        q.start = v.v.start; q.end = v.v.end; q.offset = v.v.offset;
        q.prot = (unsigned)v.v.prot; q.type = (unsigned)v.v.type; q.flags = v.v.flags;
        q.valid = 1;
        q.rw = (q.prot & 3) == 3 && q.type == 3 && (q.flags & 2) != 0;
    }
    g.v.token = token;
    q.gt = call(54, fd, 0xc0208004UL, (long)&g.v, 0, 0, 0);
    q.gt.guards = INTACT(g);
    if (!q.gt.guards) return q;
    if (success(q.gt) && g.v.start <= token && g.v.end > token) {
        q.gt_start = g.v.start; q.gt_end = g.v.end; q.gt_type = g.v.type;
    }
    d.v.container = container; d.v.token = token;
    d.v.info = (u64)&info.v; d.v.size = sizeof info.v;
    q.dq = call(54, fd, 0x80288012UL, (long)&d.v, 0, 0, 0);
    q.dq.guards = INTACT(d) && INTACT(info);
    if (success(q.dq) && info.v.start <= token && info.v.end > token) {
        q.dq_start = info.v.start; q.dq_end = info.v.end; q.dq_type = (unsigned)info.v.type;
    }
    return q;
}
static int query_guards(struct queries q) { return q.vq.guards && q.gt.guards && q.dq.guards; }
static void logquery(struct context *c, const char *stage, struct queries q)
{
    RECORD(c, "vq stage %s rc %ld cf %d guards %u valid %u start %lx end %lx offset %lx prot %x type %u flags %x rw %u",
        stage, q.vq.rc, q.vq.cf, q.vq.guards, q.valid, q.start, q.end, q.offset,
        q.prot, q.type, q.flags, q.rw);
    RECORD(c, "type stage %s rc %ld cf %d guards %u start %lx end %lx type %u",
        stage, q.gt.rc, q.gt.cf, q.gt.guards, q.gt_start, q.gt_end, q.gt_type);
    RECORD(c, "direct stage %s rc %ld cf %d guards %u start %lx end %lx type %u",
        stage, q.dq.rc, q.dq.cf, q.dq.guards, q.dq_start, q.dq_end, q.dq_type);
}
static int budget(struct context *c, const char *stage, long id, int baseline)
{
    struct table { struct { u64 kind, limit, used; } e[11]; };
    GUARD(struct table) t;
    GUARD(int) count;
    INIT(t); INIT(count); count.v = 11;
    struct result r = skipped();
    if (id >= 0) r = call(570, id, (long)&t.v, (long)&count.v, 0, 0, 0);
    r.guards = INTACT(t) && INTACT(count);
    int valid = success(r) && count.v >= 0 && count.v <= 11;
    RECORD(c, "budget stage %s rc %ld cf %d guards %u count %d valid %d",
        stage, r.rc, r.cf, r.guards, valid ? count.v : -1, valid);
    if (baseline) { c->baseline_valid = valid; c->baseline_count = valid ? (unsigned)count.v : 0; }
    if (valid) for (unsigned i = 0; i < (unsigned)count.v; i++) {
        if (baseline) {
            c->baseline[i].kind = t.v.e[i].kind;
            c->baseline[i].limit = t.v.e[i].limit;
            c->baseline[i].used = t.v.e[i].used;
        }
        int comparable = c->baseline_valid && i < c->baseline_count &&
                         c->baseline[i].kind == t.v.e[i].kind;
        u64 old = comparable ? c->baseline[i].used : t.v.e[i].used;
        u64 used = t.v.e[i].used;
        int direction = !comparable ? 2 : used > old ? 1 : used < old ? -1 : 0;
        RECORD(c, "charge stage %s index %u kind %lx comparable %d limit_same %d direction %d delta %lx",
            stage, i, t.v.e[i].kind, comparable,
            comparable ? c->baseline[i].limit == t.v.e[i].limit : -1,
            direction, used >= old ? used - old : old - used);
    }
    return r.guards;
}
static struct result protect(long fd, u64 token, int pid, unsigned prot)
{
    GUARD(struct protection) p;
    INIT(p); p.v.token = token; p.v.len = LENGTH; p.v.pid = pid; p.v.prot = prot;
    struct result r = call(54, fd, 0xc018800fUL, (long)&p.v, 0, 0, 0);
    r.guards = INTACT(p);
    return r;
}

static void child_exit(void) __attribute__((noreturn));
static void child_exit(void)
{
    (void)call(1, 0, 0, 0, 0, 0, 0);
    __builtin_trap();
}
static void child_phase(int in, int out, long deadline)
{
    long va = -1;
    struct report r;
    struct command cmd;
    unsigned expected = PREGRANT;
    /* No inherited application handlers run in this child. Synchronous
     * faults stay unblocked with default disposition, so a bad sentinel
     * observation kills only this child instead of entering an app runtime. */
    unsigned mask[4] = { ~0U, ~0U, ~0U, ~0U };
    mask[0] &= ~((1U << 3) | (1U << 9) | (1U << 10));
    struct action9 def;
    zero(&def, sizeof def);
    struct result setup = call(340, 3, (long)mask, 0, 0, 0, 0);
    for (unsigned i = 0; i < 3 && success(setup); i++)
        setup = call(416, i == 0 ? 4 : i == 1 ? 10 : 11, (long)&def, 0, 0, 0, 0);
    zero(&r, sizeof r); r.magic = MAGIC; r.phase = READY;
    r.before = setup;
    r.open = success(setup) ? call(5, (long)"/dev/dmem0", 2, 0, 0, 0, 0) : skipped();
    int fd = !r.open.cf && r.open.rc >= 0 ? (int)r.open.rc : -1;
    r.fatal = fd < 0;
    if (!packet(out, &r, sizeof r, 1, deadline) || r.fatal) goto finish;
    for (unsigned phases = 0; phases < 5; phases++) {
        if (!packet(in, &cmd, sizeof cmd, 0, deadline) || cmd.magic != MAGIC ||
            (cmd.phase != expected && cmd.phase != FINISH)) break;
        zero(&r, sizeof r); r.magic = MAGIC; r.phase = cmd.phase;
        r.reserve = r.batch = r.promote = r.before = r.unmap = r.close = skipped();
        r.q.vq = r.q.gt = r.q.dq = skipped();
        if (cmd.phase == FINISH) {
            if (address(va)) r.unmap = call(73, va, LENGTH, 0, 0, 0, 0);
            r.close = call(6, fd, 0, 0, 0, 0, 0); fd = -1;
            r.fatal = (address(va) && !success(r.unmap)) || !success(r.close);
            (void)packet(out, &r, sizeof r, 1, deadline);
            child_exit();
        }
        if (cmd.phase == PREGRANT || cmd.phase == GRANTED) {
            r.reserve = call(477, 0, LENGTH, 0, 0x1002, -1, 0);
            if (!r.reserve.cf && address(r.reserve.rc)) va = r.reserve.rc;
            else { r.fatal = 1; (void)packet(out, &r, sizeof r, 1, deadline); break; }
        }
        if (cmd.phase == DOWNGRADE || cmd.phase == REVOKE) {
            GUARD(struct virtualquery) before;
            INIT(before);
            r.before = call(572, va, 0, (long)&before.v, sizeof before.v, 0, 0);
            r.before.guards = INTACT(before);
            if (success(r.before) && before.v.start <= (u64)va &&
                before.v.end >= (u64)va + LENGTH && before.v.start < before.v.end)
                r.before_prot = (unsigned)before.v.prot;
            if (!r.before.guards) r.fatal = 1;
        }
        if (cmd.phase == DOWNGRADE && !r.fatal)
            r.promote = call(74, va, LENGTH, 0x33, 0, 0, 0);
        if (cmd.phase != DOWNGRADE && !r.fatal) {
            GUARD(struct batch) b;
            GUARD(unsigned) done;
            INIT(b); INIT(done); done.v = 0xa5a5a5a5U;
            b.v.va = (u64)va; b.v.token = cmd.token; b.v.len = LENGTH; b.v.prot = 0x33;
            r.batch = call(548, fd, 0x10, (long)&b.v, 1, (long)&done.v, 0);
            r.batch.guards = INTACT(b) && INTACT(done);
            r.done = done.v; r.done_guard = INTACT(done);
            if (!r.batch.guards) r.fatal = 1;
        }
        if (!r.fatal) {
            struct queries observed = query(fd, cmd.token, cmd.container, va);
            copy(&r.q, &observed, sizeof observed);
        }
        if (!query_guards(r.q)) r.fatal = 1;
        if (cmd.phase == GRANTED && success(r.batch) && r.done == 1 &&
            !r.fatal && r.q.rw && cmd.initialized) {
            volatile u64 *p = (volatile u64 *)va;
            r.checked = 1;
            r.matched = p[0] == FIRST && p[LENGTH / sizeof(u64) - 1] == LAST;
            if (r.matched) { p[0] = ACK; r.ack = 1; }
        }
        if (cmd.phase == PREGRANT) {
            r.unmap = call(73, va, LENGTH, 0, 0, 0, 0);
            if (success(r.unmap)) va = -1;
            else r.fatal = 1;
        }
        if (!packet(out, &r, sizeof r, 1, deadline) || r.fatal) break;
        expected++;
    }
finish:
    if (address(va)) (void)call(73, va, LENGTH, 0, 0, 0, 0);
    if (fd >= 0) (void)call(6, fd, 0, 0, 0, 0, 0);
    child_exit();
}
static int exchange(struct context *c, int in, int out, unsigned phase,
    u64 token, unsigned container, unsigned initialized, struct report *r)
{
    struct command cmd = { MAGIC, phase, token, container, initialized };
    RECORD(c, "armed phase %u", phase);
    if (!packet(out, &cmd, sizeof cmd, 1, c->deadline) ||
        !packet(in, r, sizeof *r, 0, c->deadline) || r->magic != MAGIC || r->phase != phase) {
        RECORD(c, "channel phase %u complete 0", phase);
        return 0;
    }
    RECORD(c, "child phase %u fatal %u done %u done_guard %u checked %u matched %u ack %u",
        phase, r->fatal, r->done, r->done_guard, r->checked, r->matched, r->ack);
    const char *stage = phase == PREGRANT ? "pregrant" : phase == GRANTED ? "granted" :
                        phase == DOWNGRADE ? "downgrade" : phase == REVOKE ? "revoke" : "finish";
    if (phase == PREGRANT || phase == GRANTED) logcall(c, stage, "reserve", r->reserve);
    if (phase != FINISH && phase != DOWNGRADE) logcall(c, stage, "batch", r->batch);
    if (phase == DOWNGRADE || phase == REVOKE) {
        logcall(c, stage, "before_vq", r->before);
        RECORD(c, "before phase %u prot %x", phase, r->before_prot);
    }
    if (phase == DOWNGRADE) logcall(c, stage, "promote", r->promote);
    if (phase != FINISH) logquery(c, stage, r->q);
    if (phase == PREGRANT || phase == FINISH) logcall(c, stage, "child_unmap", r->unmap);
    if (phase == FINISH) logcall(c, stage, "child_close", r->close);
    return !r->fatal;
}
/* No wait(-1), blocking wait, kill after reap, or PID from an external lookup. */
static int reap(struct context *c, long child)
{
    int killed = 0;
    GUARD(int) status;
    INIT(status);
    for (unsigned i = 0; i < 200; i++) {
        struct result r = call(7, child, (long)&status.v, 1, 0, 0, 0);
        if (r.cf && r.rc == 4) continue;
        if (r.cf || r.rc == child || !INTACT(status)) {
            RECORD(c, "reap rc %ld cf %d guards %d reaped %d status %x killed %d",
                r.cf ? r.rc : 0L, r.cf, INTACT(status), !r.cf && r.rc == child,
                (unsigned)status.v, killed);
            return !r.cf && r.rc == child && INTACT(status);
        }
        if (i == 20) {
            r = call(37, child, 9, 0, 0, 0, 0); killed = 1;
            logcall(c, "cleanup", "kill_child", r);
        }
        struct timespec9 t = { 0, 10000000 };
        (void)call(240, (long)&t, 0, 0, 0, 0, 0);
    }
    RECORD(c, "reap rc -1 cf -1 guards %d reaped 0 status 0 killed %d", INTACT(status), killed);
    return 0;
}

void ps4abi_main(void)
{
    struct context c;
    zero(&c, sizeof c);
    int to[2] = { -1, -1 }, from[2] = { -1, -1 }, fd = -1, cf;
    long child = -1, owner_va = -1, budget_id = -1, ptype = -1;
    unsigned container = 0, initialized = 0, allocated = 0, complete = 0, reaped = 1;
    unsigned cleanup_ok = 1, allocation_unknown = 0;
    u64 token = 0;
    GUARD(struct action9) old_chld;
    GUARD(struct action9) old_pipe;
    INIT(old_chld); INIT(old_pipe);
    int changed_chld = 0, changed_pipe = 0;
    struct action9 action;
    struct report report;
    struct result r;
    long start = now_ms();
    RECORD(&c, "begin version 1 bytes %lu record_cap %u clock_ok %d", LENGTH, MAX_RECORDS + 1, start >= 0);
    if (start < 0) goto cleanup;
    c.deadline = start + 45000;
    r = call(609, 0, 0, 0, 0, 0, 0); logcall(&c, "identity", "budget_id", r);
    if (!r.cf && r.rc >= 0) budget_id = r.rc;
    r = call(610, -1, 0, 0, 0, 0, 0); logcall(&c, "identity", "ptype", r);
    if (!r.cf && r.rc >= 0 && r.rc <= 3) ptype = r.rc;
    if (budget_id >= 0) logcall(&c, "identity", "budget_type", call(650, budget_id, 0, 0, 0, 0, 0));
    if (ptype < 0 || !budget(&c, "baseline", budget_id, 1)) goto cleanup;
    r = call(20, 0, 0, 0, 0, 0, 0);
    if (r.cf || r.rc <= 0) goto cleanup;
    r = call(37, r.rc, 0, 0, 0, 0, 0); logcall(&c, "setup", "kill_self_zero", r);
    if (!success(r)) goto cleanup;
    zero(&action, sizeof action);
    r = call(416, 20, (long)&action, (long)&old_chld.v, 0, 0, 0);
    changed_chld = !r.cf && r.rc == 0; r.guards = INTACT(old_chld);
    logcall(&c, "setup", "sigchld", r);
    if (!success(r)) goto cleanup;
    action.handler = 1; /* SIG_IGN: a closed pipe must not kill the payload host. */
    r = call(416, 13, (long)&action, (long)&old_pipe.v, 0, 0, 0);
    changed_pipe = !r.cf && r.rc == 0; r.guards = INTACT(old_pipe);
    logcall(&c, "setup", "sigpipe", r);
    if (!success(r)) goto cleanup;
    r.rc = raw_pipe(to, &r.cf); r.guards = 1; logcall(&c, "setup", "pipe_to", r);
    if (!success(r)) goto cleanup;
    r.rc = raw_pipe(from, &r.cf); logcall(&c, "setup", "pipe_from", r);
    if (!success(r)) goto cleanup;
    int configured = 1;
    for (unsigned i = 0; i < 2; i++) if (!nonblock(to[i]) || !nonblock(from[i])) { configured = 0; break; }
    RECORD(&c, "nonblock complete %d", configured);
    if (!configured) goto cleanup;
    child = raw6(2, 0, 0, 0, 0, 0, 0, &cf);
    if (!cf && child == 0) {
        if (!close_owned(&to[1]) || !close_owned(&from[0])) child_exit();
        child_phase(to[0], from[1], c.deadline);
    }
    RECORD(&c, "fork rc %ld cf %d created %d", cf ? child : 0L, cf, !cf && child > 0);
    if (cf || child <= 0) { child = -1; goto cleanup; }
    reaped = 0;
    cleanup_ok &= (unsigned)close_owned(&to[0]); cleanup_ok &= (unsigned)close_owned(&from[1]);
    if (!cleanup_ok) goto cleanup;
    int ready = packet(from[0], &report, sizeof report, 0, c.deadline) &&
                report.magic == MAGIC && report.phase == READY;
    RECORD(&c, "channel phase 0 complete %d", ready);
    if (!ready) goto cleanup;
    /* Only our child's open result is reported; no PID or fd is needed. */
    logcall(&c, "setup", "child_signal", report.before);
    logcall(&c, "setup", "child_open", report.open);
    if (report.fatal) goto cleanup;
    r = call(586, -1, 0, 0, 0, 0, 0); logcall(&c, "setup", "container", r);
    if (r.cf || r.rc != 0) goto cleanup; /* this experiment only opens dmem0 */
    container = (unsigned)r.rc;
    r = call(5, (long)"/dev/dmem0", 2, 0, 0, 0, 0); logcall(&c, "setup", "owner_open", r);
    if (r.cf || r.rc < 0) goto cleanup;
    fd = (int)r.rc;
    GUARD(u64) size;
    INIT(size);
    r = call(54, fd, 0x4008800aUL, (long)&size.v, 0, 0, 0); r.guards = INTACT(size);
    logcall(&c, "setup", "size", r);
    if (!success(r) || size.v < LENGTH || size.v > 0x7fffffffffffffffUL) goto cleanup;
    GUARD(struct allocation) a;
    INIT(a); a.v.end = size.v; a.v.len = a.v.align = LENGTH; a.v.type = 3;
    RECORD(&c, "armed stage owner op allocate");
    r = call(54, fd, 0xc0288001UL, (long)&a.v, 0, 0, 0); r.guards = INTACT(a);
    logcall(&c, "owner", "allocate", r);
    if (!success(r) || a.v.start > 0x7fffffffffffffffUL - LENGTH || (a.v.start & 0x3fff)) {
        allocation_unknown = !r.cf; /* Never release a corrupt/untrusted token. */
        goto cleanup;
    }
    token = a.v.start; allocated = 1;
    RECORD(&c, "allocation token %lx length %lx", token, LENGTH);
    RECORD(&c, "armed stage owner op map");
    r = call(477, 0, LENGTH, 0x33, 1 | (21U << 24), fd, (long)token);
    logcall(&c, "owner", "map", r);
    if (!r.cf && address(r.rc)) owner_va = r.rc;
    struct queries q = query(fd, token, container, owner_va);
    logquery(&c, "allocated", q);
    if (!query_guards(q) || !budget(&c, "allocated", budget_id, 0)) goto cleanup;
    if (q.rw && address(owner_va)) {
        volatile u64 *p = (volatile u64 *)owner_va;
        p[0] = FIRST; p[LENGTH / sizeof(u64) - 1] = LAST; initialized = 1;
    }
    RECORD(&c, "sentinel stage owner_initialized checked %u matched %u", initialized, initialized);
    for (unsigned i = 0; i < 2; i++) {
        const char *stage = i ? "transfer2" : "transfer1";
        GUARD(struct transfer) tr;
        INIT(tr); tr.v.token = token; tr.v.len = LENGTH; tr.v.selector = (unsigned)ptype;
        RECORD(&c, "armed stage %s op transfer", stage);
        r = call(54, fd, 0xc018800dUL, (long)&tr.v, 0, 0, 0); r.guards = INTACT(tr);
        logcall(&c, stage, "transfer", r);
        RECORD(&c, "transfer stage %s selector %ld echo_same %d", stage, ptype,
            tr.v.token == token && tr.v.len == LENGTH && tr.v.selector == (unsigned)ptype);
        if (!r.guards) goto cleanup;
        q = query(fd, token, container, owner_va); logquery(&c, stage, q);
        if (!query_guards(q) || !budget(&c, stage, budget_id, 0)) goto cleanup;
    }
    RECORD(&c, "armed stage deny op protect");
    r = protect(fd, token, 0, 0); logcall(&c, "deny", "protect", r);
    if (!r.guards) goto cleanup;
    q = query(fd, token, container, owner_va); logquery(&c, "denied", q);
    if (!query_guards(q) || !exchange(&c, from[0], to[1], PREGRANT, token, container, initialized, &report)) goto cleanup;
    RECORD(&c, "armed stage grant op protect_child");
    r = protect(fd, token, (int)child, 0x33); logcall(&c, "grant", "protect_child", r);
    if (!r.guards) goto cleanup;
    q = query(fd, token, container, owner_va); logquery(&c, "owner_granted", q);
    if (!query_guards(q) || !budget(&c, "granted", budget_id, 0) ||
        !exchange(&c, from[0], to[1], GRANTED, token, container, initialized, &report)) goto cleanup;
    /* Query again AFTER the child handshake, before reading its ack. */
    q = query(fd, token, container, owner_va); logquery(&c, "owner_ack", q);
    if (!query_guards(q)) goto cleanup;
    unsigned checked = initialized && report.ack && q.rw && address(owner_va), matched = 0;
    if (checked) matched = *(volatile u64 *)owner_va == ACK;
    RECORD(&c, "sentinel stage owner_ack checked %u matched %u", checked, matched);
    RECORD(&c, "armed stage downgrade op protect_child");
    r = protect(fd, token, (int)child, 0x11); logcall(&c, "downgrade", "protect_child", r);
    if (!r.guards) goto cleanup;
    q = query(fd, token, container, owner_va); logquery(&c, "owner_downgraded", q);
    if (!query_guards(q) || !exchange(&c, from[0], to[1], DOWNGRADE, token, container, initialized, &report)) goto cleanup;
    RECORD(&c, "armed stage revoke op protect_child");
    r = protect(fd, token, (int)child, 0); logcall(&c, "revoke", "protect_child", r);
    if (!r.guards) goto cleanup;
    q = query(fd, token, container, owner_va); logquery(&c, "owner_revoked", q);
    if (!query_guards(q) || !exchange(&c, from[0], to[1], REVOKE, token, container, initialized, &report)) goto cleanup;
    complete = exchange(&c, from[0], to[1], FINISH, token, container, initialized, &report);
cleanup:
    /* Keep the child PID pinned until every operation naming it has ended.
     * Closing our command end also makes a waiting child observe EOF. */
    cleanup_ok &= (unsigned)close_owned(&to[1]); cleanup_ok &= (unsigned)close_owned(&to[0]);
    cleanup_ok &= (unsigned)close_owned(&from[1]);
    if (child > 0) reaped = (unsigned)reap(&c, child);
    cleanup_ok &= (unsigned)close_owned(&from[0]);
    if (allocated && reaped) {
        GUARD(struct release) rel;
        INIT(rel); rel.v.token = token; rel.v.len = LENGTH;
        RECORD(&c, "armed stage cleanup op release");
        r = call(54, fd, 0x80108002UL, (long)&rel.v, 0, 0, 0); r.guards = INTACT(rel);
        logcall(&c, "cleanup", "release", r);
        if (success(r)) {
            allocated = 0;
            logquery(&c, "released", query(fd, token, container, owner_va));
        }
        if (!success(r)) complete = 0;
        if (!budget(&c, "released", budget_id, 0)) complete = 0;
    }
    if (address(owner_va)) logcall(&c, "cleanup", "owner_unmap", call(73, owner_va, LENGTH, 0, 0, 0, 0));
    if (fd >= 0) {
        r = call(6, fd, 0, 0, 0, 0, 0); logcall(&c, "cleanup", "owner_close", r);
        cleanup_ok &= (unsigned)success(r);
    }
    if (changed_pipe) {
        r = INTACT(old_pipe) ? call(416, 13, (long)&old_pipe.v, 0, 0, 0, 0) : skipped();
        logcall(&c, "cleanup", "restore_sigpipe", r); cleanup_ok &= (unsigned)success(r);
    }
    if (changed_chld) {
        r = INTACT(old_chld) ? call(416, 20, (long)&old_chld.v, 0, 0, 0, 0) : skipped();
        logcall(&c, "cleanup", "restore_sigchld", r); cleanup_ok &= (unsigned)success(r);
    }
    complete &= cleanup_ok && !c.cut;
    ps4abi_record("dmem_share", "done sequence_complete %u reaped %u allocation_retained %u allocation_unknown %u cleanup_ok %u cut %u records %u",
        complete, reaped, allocated || allocation_unknown, allocation_unknown, cleanup_ok, c.cut, c.records + 1);
}
