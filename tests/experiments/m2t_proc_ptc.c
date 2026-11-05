/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * M2t-1 worker P: read-only kern.proc.ptc experiment, not a measured contract.
 * Method and privacy: docs/research/m2t-proc-ptc.md. Raw calls: 202 and 232
 * only. The new argument of 202 is used solely for name2oid {0,3}.
 * M2T_PTC_PRIVATE stays zero until the owner decides O7. No raw data belongs
 * in the repository before that decision, including captures from this switch.
 * ps4-abi table
 */
#include "ps4abi.h"

#ifndef M2T_PTC_PRIVATE
#define M2T_PTC_PRIVATE 0
#endif
#define CAP 64
#define MAX_MIB 24
#define SENTINEL 0xa5
#define NS 1000000000UL

struct leaf { int mib[MAX_MIB]; unsigned count; };
struct buffer { unsigned char before[16], bytes[CAP], after[16]; };
struct reading { ps4abi_u64 value; int valid; };
struct interval { ps4abi_u64 lo, hi; int valid; };

#ifndef M2T_PTC_TEST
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

/* Bound the syscall, rather than letting the CPU move RDTSC across it. */
static ps4abi_u64 tsc(void)
{
    unsigned lo, hi;
    __asm__ volatile("lfence\n\trdtsc\n\tlfence"
                     : "=a"(lo), "=d"(hi) : : "memory");
    return (ps4abi_u64)hi << 32 | lo;
}
#endif

static void fill(void *p, ps4abi_size n)
{
    unsigned char *b = p;
    while (n--) *b++ = SENTINEL;
}

static unsigned changed(const void *p, ps4abi_size n)
{
    const unsigned char *b = p;
    unsigned count = 0;
    while (n--) count += *b++ != SENTINEL;
    return count;
}

static unsigned outside(const struct buffer *b)
{
    return changed(b->before, sizeof b->before) + changed(b->after, sizeof b->after);
}

static long query(const struct leaf *leaf, void *old, ps4abi_size *size, int *cf)
{
    /* All leaf calls are reads, including old == NULL size queries. */
    return raw6(202, (long)leaf->mib, leaf->count, (long)old, (long)size, 0, 0, cf);
}

static int lookup(const char *name, struct leaf *leaf)
{
    const int name2oid[2] = {0, 3};
    struct { unsigned char before[16]; int mib[MAX_MIB]; unsigned char after[16]; } b;
    ps4abi_size len = sizeof b.mib, name_len = 0;
    int cf;
    long rc;
    unsigned guards;
    while (name[name_len]) name_len++;
    fill(&b, sizeof b);
    leaf->count = 0;
    rc = raw6(202, (long)name2oid, 2, (long)b.mib, (long)&len,
              (long)name, name_len, &cf);
    guards = changed(b.before, sizeof b.before) + changed(b.after, sizeof b.after);
    int valid = !cf && rc == 0 && guards == 0 && len >= sizeof(int) &&
        len <= sizeof b.mib && len % sizeof(int) == 0;
    ps4abi_record("ptc", "name %s op name2oid rc %ld cf %d size %lu outside %u valid %d",
                  name, rc, cf, len, guards, valid);
    if (!valid) return 0;
    leaf->count = len / sizeof(int);
    for (unsigned i = 0; i < leaf->count; i++) {
        leaf->mib[i] = b.mib[i];
#if M2T_PTC_PRIVATE
        ps4abi_record("ptc_private", "name %s mib_index %u component %d", name, i, b.mib[i]);
#endif
    }
    return 1;
}

static void size_query(const char *name, const struct leaf *leaf)
{
    ps4abi_size size = 0;
    int cf;
    long rc = query(leaf, 0, &size, &cf);
    ps4abi_record("ptc", "name %s op size rc %ld cf %d size %lu", name, rc, cf, size);
}

static struct reading read_leaf(const char *name, const struct leaf *leaf,
                                const char *who, unsigned round, struct interval *ticks,
                                struct reading *previous_tsc)
{
    struct buffer b;
    struct reading r = {0, 0};
    ps4abi_size size = CAP;
    int cf;
    long rc;
    fill(&b, sizeof b);
    ticks->lo = tsc();
    rc = query(leaf, b.bytes, &size, &cf);
    ticks->hi = tsc();
    int bracket_ordered = ticks->hi >= ticks->lo;
    int previous_comparable = previous_tsc->valid;
    int previous_ordered = previous_comparable && ticks->lo >= previous_tsc->value;
    ticks->valid = bracket_ordered && (!previous_comparable || previous_ordered);
    /* Retain the observed endpoint even if the syscall or ordering failed. */
    previous_tsc->value = ticks->hi;
    previous_tsc->valid = 1;
    r.valid = !cf && rc == 0 && size == sizeof r.value && outside(&b) == 0;
    if (r.valid)
        for (unsigned i = 0; i < sizeof r.value; i++)
            r.value |= (ps4abi_u64)b.bytes[i] << (8 * i);
    ps4abi_record("ptc", "name %s who %s round %u op read rc %ld cf %d size %lu "
                  "outside %u valid_u64 %d tsc_ordered %d tsc_bracket_ordered %d "
                  "tsc_previous_comparable %d tsc_previous_ordered %d",
                  name, who, round, rc, cf, size, outside(&b), r.valid, ticks->valid,
                  bracket_ordered, previous_comparable, previous_ordered);
#if M2T_PTC_PRIVATE
    /* Bounded even if the kernel reports more bytes than the capacity. */
    for (unsigned i = 0; i < (size < CAP ? size : CAP); i++)
        ps4abi_record("ptc_private", "name %s who %s round %u byte %u value %02x",
                      name, who, round, i, (unsigned)b.bytes[i]);
    ps4abi_record("ptc_private", "name %s who %s round %u tsc_before %lu tsc_after %lu",
                  name, who, round, ticks->lo, ticks->hi);
#endif
    return r;
}

static struct reading clock_read(int id, const char *who, unsigned round, const char *edge)
{
    struct { unsigned char before[16]; long ts[2]; unsigned char after[16]; } b;
    struct reading r = {0, 0};
    int cf;
    long rc;
    fill(&b, sizeof b);
    rc = raw6(232, id, (long)b.ts, 0, 0, 0, 0, &cf);
    unsigned guards = changed(b.before, sizeof b.before) + changed(b.after, sizeof b.after);
    r.valid = !cf && rc == 0 && !guards && b.ts[0] >= 0 && b.ts[1] >= 0 &&
        b.ts[1] < (long)NS && (ps4abi_u64)b.ts[0] <= (~0UL - (ps4abi_u64)b.ts[1]) / NS;
    if (r.valid) r.value = (ps4abi_u64)b.ts[0] * NS + b.ts[1];
    ps4abi_record("ptc", "who %s round %u op clock id %d edge %s rc %ld cf %d outside %u valid %d",
                  who, round, id, edge, rc, cf, guards, r.valid);
#if M2T_PTC_PRIVATE
    if (r.valid)
        ps4abi_record("ptc_private", "who %s round %u clock %d edge %s sec %ld nsec %ld",
                      who, round, id, edge, b.ts[0], b.ts[1]);
#endif
    return r;
}

/* Split the quotient so ticks * 1e9 cannot overflow. Reject unrealistic
 * frequencies rather than overflowing the remainder multiplication. */
static int elapsed(ps4abi_u64 ticks, ps4abi_u64 freq, ps4abi_u64 *ns)
{
    if (!freq || freq > ~0UL / NS || ticks / freq > ~0UL / NS) return 0;
    ps4abi_u64 whole = (ticks / freq) * NS, part = (ticks % freq) * NS / freq;
    if (part > ~0UL - whole) return 0;
    *ns = whole + part;
    return 1;
}

static void compare(const char *who, unsigned round, int id, const struct interval *age,
                    struct reading before, struct reading after)
{
    int valid = age->valid && before.valid && after.valid && before.value <= after.value;
    ps4abi_u64 gap = 0;
    int overlap = 0, age_before = 0;
    if (valid) {
        age_before = age->hi < before.value;
        if (age_before) gap = before.value - age->hi;
        else if (after.value < age->lo) gap = age->lo - after.value;
        else overlap = 1;
    }
    ps4abi_record("ptc", "who %s round %u op compare clock %d valid %d overlap %d "
                  "age_before_clock %d within_1ms %d within_10ms %d within_100ms %d within_1s %d",
                  who, round, id, valid, overlap, age_before, valid && gap <= 1000000,
                  valid && gap <= 10000000, valid && gap <= 100000000, valid && gap <= NS);
}

struct trial {
    struct leaf ptc;
    struct reading freq, first, previous_tsc;
    unsigned child_done;
};

static void sample(struct trial *trial, const char *who, unsigned round)
{
    struct interval ticks, age = {0, 0, 0};
    struct reading c15a = clock_read(15, who, round, "before");
    struct reading c4a = clock_read(4, who, round, "before");
    struct reading ptc = read_leaf("kern.proc.ptc", &trial->ptc, who, round, &ticks,
                                   &trial->previous_tsc);
    struct reading c4b = clock_read(4, who, round, "after");
    struct reading c15b = clock_read(15, who, round, "after");
    int comparable = ptc.valid && trial->first.valid;
    if (round == 0) trial->first = ptc;
    ps4abi_record("ptc", "who %s round %u op constant comparable %d equal %d base_not_after_tsc %d",
                  who, round, comparable, comparable && ptc.value == trial->first.value,
                  ptc.valid && ticks.valid && ptc.value <= ticks.lo);
    if (ptc.valid && trial->freq.valid && ticks.valid && ptc.value <= ticks.lo)
        age.valid = elapsed(ticks.lo - ptc.value, trial->freq.value, &age.lo) &&
                    elapsed(ticks.hi - ptc.value, trial->freq.value, &age.hi);
    compare(who, round, 15, &age, c15a, c15b);
    compare(who, round, 4, &age, c4a, c4b);
}

static void *child(void *arg)
{
    struct trial *trial = arg;
    sample(trial, "child", 3);
    __atomic_store_n(&trial->child_done, 1, __ATOMIC_RELEASE);
    return 0;
}

void ps4abi_main(void)
{
    struct leaf freq;
    struct interval ticks;
    struct trial trial;
    ps4abi_u64 tid = 0;
    int (*create)(void *, const void *, void *(*)(void *), void *, const char *);
    int (*join)(ps4abi_u64, void **);
    trial.freq.valid = trial.first.valid = trial.previous_tsc.valid = 0;
    trial.child_done = 0;
    ps4abi_record("ptc", "read_only 1 private %d; unmeasured; app first, payload contrast", M2T_PTC_PRIVATE != 0);
    if (lookup("machdep.tsc_freq", &freq)) {
        size_query("machdep.tsc_freq", &freq);
        trial.freq = read_leaf("machdep.tsc_freq", &freq, "main", 0, &ticks,
                               &trial.previous_tsc);
    }
    ps4abi_record("ptc", "op frequency usable %d", trial.freq.valid && trial.freq.value != 0);
    if (!lookup("kern.proc.ptc", &trial.ptc)) return;
    size_query("kern.proc.ptc", &trial.ptc);
    for (unsigned round = 0; round < 3; round++) sample(&trial, "main", round);
    create = (int (*)(void *, const void *, void *(*)(void *), void *, const char *))
        ps4abi_resolve("scePthreadCreate");
    join = (int (*)(ps4abi_u64, void **))ps4abi_resolve("scePthreadJoin");
    ps4abi_record("ptc", "op thread_symbols create %d join %d", create != 0, join != 0);
    if (create && join) {
        /* Create publishes the main endpoint to the child. Only the child
         * samples after this handoff; join/completion below orders its end. */
        int rc = create(&tid, 0, child, &trial, "m2t_proc_ptc");
        ps4abi_record("ptc", "op create rc %d", rc);
        if (!rc) {
            rc = join(tid, 0);
            ps4abi_record("ptc", "op join rc %d", rc);
            /* Even a failed join must not leave a child using our stack or
             * logging past run.end. No unapproved timeout/exit syscall. */
            while (!__atomic_load_n(&trial.child_done, __ATOMIC_ACQUIRE))
                __asm__ volatile("pause" ::: "memory");
        }
    }
}
