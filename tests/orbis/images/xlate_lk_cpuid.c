/* SPDX-License-Identifier: BSD-2-Clause
 * Own dynamic CPUID/RDTSCP witness. Two live guest threads, unmasked IDs.
 * No libc calls: original libkernel supplies thread and startup paths.
 */
typedef void *Pthread;
typedef void *PthreadAttr;
extern int scePthreadCreate(Pthread *, const PthreadAttr *,
    void *(*)(void *), void *, const char *);
extern int scePthreadJoin(Pthread, void **);

struct regs { unsigned a, b, c, d; };
/* Binary stdout: 4 header u32s, then four 200-byte samples. Each sample has
 * role, phase, AUX-before, AUX-after, XCR0-lo, XCR0-hi, then 11 CPUID tuples.
 * Tuple order: 0/0, 1/0, B/{0,1,2,3,255}, 1F/{0,255}, 80000001/0,
 * 8000001E/0. No timestamp or pointer is emitted. */
struct sample {
    unsigned role, phase, aux_before, aux_after, xcr0_lo, xcr0_hi;
    struct regs leaves[11];
};
static struct {
    unsigned magic, version, count, sample_bytes;
    struct sample samples[4];
} output = {0x33504358, 1, 4, sizeof(struct sample), {{0}}};
static unsigned stage;
static long child_tid;

/* Own direct syscalls, with unused arguments fixed for the full signature. */
static long raw2(long nr, long a, long b, unsigned char *failed)
{
    register long r10 __asm__("r10") = 0;
    register long r8 __asm__("r8") = 0;
    register long r9 __asm__("r9") = 0;
    unsigned char carry;
    __asm__ volatile("syscall; setc %1" : "+a"(nr), "=qm"(carry)
        : "D"(a), "S"(b), "d"(0L), "r"(r10), "r"(r8), "r"(r9)
        : "rcx", "r11", "cc", "memory");
    *failed = carry;
    return nr;
}

static struct regs cpuid(unsigned leaf, unsigned sub)
{
    struct regs r;
    __asm__ volatile("cpuid" : "=a"(r.a), "=b"(r.b), "=c"(r.c), "=d"(r.d)
        : "a"(leaf), "c"(sub) : "memory");
    return r;
}
static unsigned aux(void)
{
    unsigned lo, hi, id;
    __asm__ volatile("rdtscp" : "=a"(lo), "=d"(hi), "=c"(id) :: "memory");
    return id;
}
static int capture(unsigned index, unsigned role, unsigned phase)
{
    static const unsigned leaves[11] = {0, 1, 0xb, 0xb, 0xb, 0xb, 0xb,
        0x1f, 0x1f, 0x80000001, 0x8000001e};
    static const unsigned subs[11] = {0, 0, 0, 1, 2, 3, 255, 0, 255, 0, 0};
    struct sample *s = &output.samples[index];
    s->role = role;
    s->phase = phase;
    for (unsigned attempt = 0; attempt < 16; ++attempt) {
        s->aux_before = aux();
        for (unsigned i = 0; i < 11; ++i)
            s->leaves[i] = cpuid(leaves[i], subs[i]);
        __asm__ volatile("xgetbv" : "=a"(s->xcr0_lo), "=d"(s->xcr0_hi)
            : "c"(0) : "memory");
        s->aux_after = aux();
        if (s->aux_before == s->aux_after)
            return 0;
    }
    return 1; /* Persistent migration is inconclusive, never passing evidence. */
}
static int wait_stage(unsigned wanted)
{
    /* No speed-dependent sleep syscalls. The session watchdog bounds a lost
     * handoff; stage 4 publishes child failure instead of leaving us polling.
     * Acquire/release keeps both contexts live across the parent sample. */
    unsigned observed;
    do {
        observed = __atomic_load_n(&stage, __ATOMIC_ACQUIRE);
    } while (observed < wanted);
    return observed != wanted;
}
static void *child(void *arg)
{
    (void)arg;
    unsigned char failed;
    /* syscalls.master: 432 thr_self; publish the result with stage 1. */
    long rc = raw2(432, (long)&child_tid, 0, &failed);
    if (failed || rc || child_tid <= 0 || capture(1, 1, 0)) {
        __atomic_store_n(&stage, 4, __ATOMIC_RELEASE);
        return (void *)1;
    }
    __atomic_store_n(&stage, 1, __ATOMIC_RELEASE);
    if (wait_stage(2) || capture(3, 1, 1)) {
        __atomic_store_n(&stage, 4, __ATOMIC_RELEASE);
        return (void *)2;
    }
    __atomic_store_n(&stage, 3, __ATOMIC_RELEASE);
    return (void *)0;
}
int main(void)
{
    /* Fail before issuing optional instructions if the effective host lacks
     * their advertised contract. No invariant-TSC requirement is imposed. */
    struct regs ext = cpuid(0x80000000, 0), one = cpuid(1, 0);
    if (ext.a < 0x80000001 || !(cpuid(0x80000001, 0).d & (1u << 27)) ||
        (one.c & (3u << 26)) != (3u << 26)) return 10;
    if (capture(0, 0, 0)) return 11;
    Pthread thread;
    void *result = (void *)1;
    if (scePthreadCreate(&thread, (const PthreadAttr *)0, child, (void *)0,
        "xlate-cpu-child") != 0) return 12;
    if (wait_stage(1) || capture(2, 0, 1)) return 13;
    __atomic_store_n(&stage, 2, __ATOMIC_RELEASE);
    if (wait_stage(3)) return 16;
    /* Do not race libkernel's join lock against the child's exit path.
     * One fixed grace sleep (240), then signal-zero thr_kill (433) must
     * report ESRCH before join. The sleep is not completion evidence: a
     * child still live after this bounded allowance fails without a record.
     * No retry loop or scheduling-dependent syscall count is accepted. */
    static const long grace[2] = {1, 0};
    unsigned char failed;
    long rc = raw2(240, (long)grace, 0, &failed);
    if (failed || rc) return 17;
    rc = raw2(433, child_tid, 0, &failed);
    if (!failed || rc != 3) return 18; /* ESRCH, not success or another error. */
    if (scePthreadJoin(thread, &result) != 0 || result != (void *)0) return 14;
    unsigned long written = 4;
    __asm__ volatile("syscall; setc %1" : "+a"(written), "=qm"(failed)
        : "D"(1UL), "S"(&output), "d"((unsigned long)sizeof(output))
        : "rcx", "r11", "cc", "memory");
    if (failed || written != sizeof(output)) return 15;
    static const char marker;
    unsigned long marked = 4;
    __asm__ volatile("syscall" : "+a"(marked)
        : "D"(~0UL), "S"(&marker), "d"(0x4f50UL)
        : "rcx", "r11", "cc", "memory");
    return 0;
}
