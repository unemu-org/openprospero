/* SPDX-License-Identifier: BSD-2-Clause
 * Own dynamic libkernel time witness, built with the existing orbsdk recipe.
 * Imports use SDK names/stubs, never offsets. H owns build/registry changes.
 *
 * One 42-u64 write to stdout, no raw times, addresses, MIB IDs or TSC_AUX:
 *   0 magic 0x54494d453354, 1 version=1, 2 acceptance cap=1000000 ns;
 *   3 lookup/size/read, 4 errors, 5 original-libkernel cached frequency;
 *   6..11 main, 12..17 child, 18..23 main after join, each:
 *     fixed PTC/F; ordered+adjacent non-decrease; RDTSC+RDTSCP progress;
 *     clock15 bracket; libkernel process microseconds bracket;
 *     libkernel elapsed-counter bracket.
 *   24..41: (bracket width ns, distance outside bracket ns) for each of
 *     the nine accepted samples, in phase/kind order. Both must be <= cap;
 *     these bounded metrics vary between runs and need H's time validator.
 * Every predicate must be 1. Missing/short output or nonzero exit fails.
 * Four samples per phase/kind, even after success: wide brackets are
 * inconclusive; at least one narrow bracket is required and all narrow
 * samples must satisfy the bound. The record keeps the first narrow sample.
 * No strict adjacent-read claim; strict progress follows a 2 ms sleep.
 */
typedef unsigned long u64;
typedef unsigned long usize;
typedef void *Pthread;
typedef void *PthreadAttr;
extern int scePthreadCreate(Pthread *, const PthreadAttr *,
    void *(*)(void *), void *, const char *);
extern int scePthreadJoin(Pthread, void **);
extern int sceKernelUsleep(unsigned);
extern u64 sceKernelGetProcessTime(void);
extern u64 sceKernelGetProcessTimeCounter(void);
extern u64 sceKernelGetProcessTimeCounterFrequency(void);
extern int sysctlbyname(const char *, void *, usize *, const void *, usize);

#define CAP_NS 1000000UL
#define MAX_MIB 24
#define EPERM_ 1
#define ENOMEM_ 12
#define EFAULT_ 14
#define EINVAL_ 22

/* Host tests inject authored counters and syscall responses. */
#ifndef XLATE_TIME_HOST
static long raw6(long nr, long a, long b, long c, long d, long e, long f, int *cf)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall; setc %1" : "+a"(nr), "=qm"(carry)
        : "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9)
        : "rcx", "r11", "cc", "memory");
    *cf = carry;
    return nr;
}

static u64 counter(int serial)
{
    unsigned lo, hi;
    if (serial) {
        unsigned aux;
        __asm__ volatile("rdtscp; lfence" : "=a"(lo), "=d"(hi), "=c"(aux)
            : : "memory");
    } else {
        __asm__ volatile("lfence; rdtsc; lfence" : "=a"(lo), "=d"(hi)
            : : "memory");
    }
    return ((u64)hi << 32) | lo;
}
#endif

struct leaf { int mib[MAX_MIB]; unsigned count; };
static struct leaf ptc_leaf, freq_leaf;
static u64 ptc, freq, last;
static u64 records[42] = {0x54494d453354UL, 1, CAP_NS};

static usize length(const char *s)
{
    usize n = 0;
    while (s[n]) n++;
    return n;
}

static long query(const struct leaf *leaf, unsigned count, void *out,
    usize *size, const void *in, usize in_size, int *cf)
{
    return raw6(202, (long)leaf->mib, count, (long)out, (long)size,
        (long)in, in_size, cf);
}

static int lookup(const char *name, struct leaf *leaf)
{
    const int op[2] = {0, 3};
    usize bytes = sizeof(leaf->mib);
    int cf;
    long rc = raw6(202, (long)op, 2, (long)leaf->mib, (long)&bytes,
        (long)name, length(name), &cf);
    if (cf || rc || bytes < 8 || bytes > sizeof(leaf->mib) || bytes % 4)
        return 0;
    leaf->count = bytes / 4; /* MIB component count, never the leaf number. */
    return leaf->count < MAX_MIB;
}

static int read_leaf(const struct leaf *leaf, u64 *value)
{
    usize size = sizeof(*value);
    int cf;
    long rc = query(leaf, leaf->count, value, &size, 0, 0, &cf);
    return !cf && !rc && size == 8;
}

static int leaf_errors(struct leaf *leaf)
{
    struct { u64 value, guard; } out = {~0UL, 0x12345678};
    usize size = 0;
    int cf;
    long rc = query(leaf, leaf->count, 0, &size, 0, 0, &cf);
    if (cf || rc || size != 8) return 0;
    size = 7;
    rc = query(leaf, leaf->count, &out.value, &size, 0, 0, &cf);
    if (!cf || rc != ENOMEM_ || size != 7 || out.guard != 0x12345678 ||
        (out.value >> 56) != 0xff) return 0;
    size = 8;
    rc = query(leaf, leaf->count, &out.value, &size, &out.guard, 8, &cf);
    if (!cf || rc != EPERM_) return 0;
    leaf->mib[leaf->count] = 0;
    rc = query(leaf, leaf->count + 1, &out.value, &size, 0, 0, &cf);
    if (!cf || rc != EINVAL_) return 0;
    rc = query(leaf, leaf->count, (void *)1, &size, 0, 0, &cf);
    if (!cf || rc != EFAULT_) return 0;
    rc = query(leaf, leaf->count, &out.value, (usize *)1, 0, 0, &cf);
    return cf && rc == EFAULT_;
}

static int elapsed_ns(u64 ticks, u64 *ns)
{
    u64 seconds = ticks / freq;
    if (seconds > (~0UL - 1000000000UL) / 1000000000UL) return 0;
    *ns = seconds * 1000000000UL +
        ((ticks % freq) * 1000000000UL) / freq;
    return 1;
}

/* Fixed work keeps the syscall sequence independent of translation speed.
 * Each usable sample must fit its OWN bracket, within the chosen cap. */
static int sample(unsigned phase_index, int kind)
{
    int accepted = 0;
    for (unsigned attempt = 0; attempt < 4; attempt++) {
        u64 a = counter(0), value;
        if (kind == 0) {
            long ts[2] = {0, 0};
            int cf;
            long rc = raw6(232, 15, (long)ts, 0, 0, 0, 0, &cf);
            if (cf || rc || ts[0] < 0 || ts[1] < 0 || ts[1] >= 1000000000 ||
                (u64)ts[0] > (~0UL - (u64)ts[1]) / 1000000000UL) return 0;
            value = (u64)ts[0] * 1000000000UL + (u64)ts[1];
        } else if (kind == 1) {
            value = sceKernelGetProcessTime();
            if (value > ~0UL / 1000) return 0;
            value *= 1000; /* Public helper returns microseconds. */
        } else {
            value = sceKernelGetProcessTimeCounter();
            if (!elapsed_ns(value, &value)) return 0;
        }
        u64 b = counter(1), lo, hi;
        if (a < ptc || b < a || a < last ||
            !elapsed_ns(a - ptc, &lo) || !elapsed_ns(b - ptc, &hi)) return 0;
        last = b;
        if (hi - lo > CAP_NS) continue;
        u64 distance = value < lo ? lo - value : value > hi ? value - hi : 0;
        unsigned offset = 24 + (phase_index * 3 + (unsigned)kind) * 2;
        if (distance > CAP_NS) return 0;
        if (!accepted) {
            records[offset] = hi - lo;
            records[offset + 1] = distance;
            accepted = 1;
        }
    }
    return accepted;
}

static int phase(unsigned index)
{
    u64 *out = &records[6 + index * 6], base, f;
    out[0] = read_leaf(&ptc_leaf, &base) && read_leaf(&freq_leaf, &f) &&
        base == ptc && f == freq;
    u64 a = counter(0), b = counter(0), c = counter(1), d = counter(1);
    out[1] = a >= last && a >= ptc && b >= a && c >= b && d >= c;
    if (sceKernelUsleep(2000) != 0) return 0;
    u64 e = counter(0), g = counter(1);
    out[2] = e > b && g > d && e >= d && g >= e;
    last = g;
    out[3] = sample(index, 0);
    out[4] = sample(index, 1);
    out[5] = sample(index, 2);
    for (unsigned i = 0; i < 6; i++)
        if (out[i] != 1) return 0;
    return 1;
}

static void *child(void *arg)
{
    (void)arg;
    return phase(1) ? (void *)0x1234 : (void *)0;
}

int main(void)
{
    if (!lookup("kern.proc.ptc", &ptc_leaf) ||
        !lookup("machdep.tsc_freq", &freq_leaf) ||
        !read_leaf(&ptc_leaf, &ptc) || !read_leaf(&freq_leaf, &freq) ||
        !freq || freq > ~0UL / 1000000000UL) return 1;
    u64 by_ptc = 0, by_freq = 0;
    usize size = 8;
    if (sysctlbyname("kern.proc.ptc", &by_ptc, &size, 0, 0) || size != 8 ||
        by_ptc != ptc) return 2;
    size = 8;
    if (sysctlbyname("machdep.tsc_freq", &by_freq, &size, 0, 0) || size != 8 ||
        by_freq != freq) return 2;
    records[3] = 1;
    records[4] = leaf_errors(&ptc_leaf) && leaf_errors(&freq_leaf);
    records[5] = sceKernelGetProcessTimeCounterFrequency() == freq;
    if (!records[4] || !records[5] || !phase(0)) return 3;
    Pthread thread;
    void *result = 0;
    if (scePthreadCreate(&thread, (const PthreadAttr *)0, child, (void *)0,
        "xlate-time") || scePthreadJoin(thread, &result) ||
        result != (void *)0x1234 || !phase(2)) return 4;
    int cf;
    long rc = raw6(4, 1, (long)records, sizeof(records), 0, 0, 0, &cf);
    return cf || rc != (long)sizeof(records) ? 5 : 0;
}
