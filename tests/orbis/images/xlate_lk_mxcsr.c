/* SPDX-License-Identifier: BSD-2-Clause
 * Own orbsdk dynamic witness; build with build_orbsdk_image, original
 * libkernel and libSceLibcInternal. No host-libc strtod or fallback is linked.
 * The module layouts come from the existing user-visible contract header.
 *
 * One stdout write: 39 little-endian u64 words, schema MXR1:
 *   0 magic (0x3152584d), 1/2 main entry MXCSR/FPUCW,
 *   3/4 child entry MXCSR/FPUCW, 5 child completed, 6 libc binding verified,
 *   7/8 restored MXCSR/FPUCW, 9 failure bits, 10 N1 PS4-status match bitmap;
 *   four seven-word rows: requested MXCSR, first/second double bits,
 *   post-call MXCSR controls (all bits except 0..5), sticky bits (0..5),
 *   FPUCW, both strings fully consumed.
 * Rows use entry, FTZ/DAZ off, on, off, through ONE indirect strtod site.
 * Numeric pairs: (0,0), (0x000fffffffffffff,1), (0,0),
 * (0x000fffffffffffff,1). Main/child defaults: 0x9fc0 / 0x037f.
 *
 * N1: fresh arithmetic sticky flags are a separate observation, NOT a pass
 * condition or an exact t1 equivalence claim. The recorded PS4 t1_mxcsr
 * oracle has post-strtod sticky bits 0x30 in its entry/off/on rows. The
 * fourth (repeated off) row is a same-site regression, not a console sample;
 * only the first three rows contribute to word 10 (full match = 7).
 * H must retain these raw status observations and report N1 explicitly.
 *
 * Failure bits: 0 main defaults, 1 child create, 2 child join/completion,
 * 3 child defaults, 4 module/symbol binding, 5 numeric/parse result,
 * 6 post-call controls/FPUCW, 7 exact entry restoration.
 * Exit: 0 pass under N1, 1 failed predicate, 2 failed/short stdout write.
 * VM evidence must show the resolved libc calls execute as guest code;
 * missing output, untranslated fallback or translator exit 70 fails.
 */
#include "xlate_join_exit.h"
#include <stdint.h>
#include <stddef.h>
#ifndef __offsetof
#define __offsetof(type, member) __builtin_offsetof(type, member)
#endif
#include <compat/sce/sce_dynlib.h>

/* Signatures follow orbsdk's libkernel.h, as in xlate_lk_thr.c. */
typedef void *Pthread;
typedef void *PthreadAttr;
extern int scePthreadCreate(Pthread *, const PthreadAttr *,
    void *(*)(void *), void *, const char *);
extern int scePthreadJoin(Pthread, void **);
extern int sceKernelGetModuleList(uint32_t *, size_t, size_t *);
extern int sceKernelGetModuleInfo(uint32_t, struct sce_module_info *);
extern int sceKernelDlsym(int, const char *, void **);
typedef double (*Strtod)(const char *, char **);

#define FLUSH (0x8000u | 0x0040u)
#define STICKY 0x003fu

struct fp_state {
    unsigned mxcsr;
    unsigned short cw;
};

struct row {
    uint64_t requested, bits[2], controls, sticky, cw, consumed;
};

static struct {
    uint64_t magic, entry_mxcsr, entry_cw, child_mxcsr, child_cw;
    uint64_t child_completed, libc_bound, restored_mxcsr, restored_cw;
    uint64_t failures, n1_ps4_status_match;
    struct row rows[4];
} record = { .magic = 0x3152584d };
_Static_assert(sizeof(struct row) == 7 * sizeof(uint64_t), "MXR1 row padding");
_Static_assert(sizeof(record) == 39 * sizeof(uint64_t), "MXR1 record padding");

static struct fp_state read_fp(void)
{
    struct fp_state s;
    __asm__ volatile("stmxcsr %0; fnstcw %1"
        : "=m"(s.mxcsr), "=m"(s.cw) : : "memory");
    return s;
}

static void write_mxcsr(unsigned value)
{
    __asm__ volatile("ldmxcsr %0" : : "m"(value) : "memory");
}

static void restore_fp(struct fp_state s)
{
    __asm__ volatile("ldmxcsr %0; fldcw %1"
        : : "m"(s.mxcsr), "m"(s.cw) : "memory");
}

static void *child(void *arg)
{
    (void)arg;
    if (xlate_join_identity()) {
        xlate_join_complete(1);
        return (void *)1;
    }
    struct fp_state s = read_fp();
    record.child_mxcsr = s.mxcsr;
    record.child_cw = s.cw;
    record.child_completed = 1;
    xlate_join_complete(0);
    return (void *)0x4d58;
}

static int same_name(const char *name, const char *want)
{
    while (*want && *name == *want) {
        ++name;
        ++want;
    }
    return *name == 0 && *want == 0;
}

static Strtod resolve_strtod(void)
{
    uint32_t handles[SCE_DYNLIB_MAX_OBJS];
    size_t count = 0;
    if (sceKernelGetModuleList(handles, SCE_DYNLIB_MAX_OBJS, &count) != 0 ||
        count == 0 || count > SCE_DYNLIB_MAX_OBJS)
        return 0;
    for (size_t i = 0; i < count; ++i) {
        struct sce_module_info info = { .size = sizeof(info) };
        if (sceKernelGetModuleInfo(handles[i], &info) != 0 ||
            !same_name(info.name, "libSceLibcInternal.sprx"))
            continue;
        void *p = 0;
        if (sceKernelDlsym((int)handles[i], "strtod", &p) != 0 || !p ||
            info.segment_count > 4)
            return 0;
        /* A named-module lookup alone must not accept an executable/host
         * substitute. Require its entry to belong to this module's RX text.
         * Emit only the relation; no firmware address enters the record. */
        uintptr_t addr = (uintptr_t)p;
        for (unsigned j = 0; j < info.segment_count; ++j) {
            const struct sce_module_segment *s = &info.segments[j];
            if ((s->prot & 5) == 5 && addr >= s->addr &&
                addr - s->addr < s->size) {
                record.libc_bound = 1;
                return (Strtod)p;
            }
        }
        return 0;
    }
    return 0;
}

/* No inlining: every row and both strings reach this exact indirect call
 * instruction. Copy the returned representation without FP arithmetic. */
__attribute__((noinline))
static uint64_t convert(Strtod sd, const char *text, int *consumed)
{
    char *end = 0;
    double value = sd(text, &end);
    uint64_t bits;
    __builtin_memcpy(&bits, &value, sizeof(bits));
    *consumed = end != 0 && end != text && *end == 0;
    return bits;
}

int main(void)
{
    struct fp_state entry = read_fp();
    record.entry_mxcsr = entry.mxcsr;
    record.entry_cw = entry.cw;
    if (entry.mxcsr != 0x9fc0 || entry.cw != 0x037f)
        record.failures |= 1u << 0;

    Pthread thread;
    void *value = 0;
    record.child_mxcsr = record.child_cw = UINT64_MAX;
    if (scePthreadCreate(&thread, 0, child, 0, "xlate-mxcsr") != 0) {
        record.failures |= 1u << 1;
    } else if (xlate_join_retired() || scePthreadJoin(thread, &value) != 0) {
        /* A failed join leaves ownership uncertain; terminate this process
         * without reading or writing storage that the child might still use. */
        restore_fp(entry);
        return 1;
    } else if (value != (void *)0x4d58 || record.child_completed != 1) {
        record.failures |= 1u << 2;
    } else if (record.child_mxcsr != 0x9fc0 || record.child_cw != 0x037f) {
        record.failures |= 1u << 3;
    }

    Strtod sd = resolve_strtod();
    if (!sd) {
        record.failures |= 1u << 4;
    } else {
        const unsigned modes[4] = { entry.mxcsr, entry.mxcsr & ~FLUSH,
            entry.mxcsr | FLUSH, entry.mxcsr & ~FLUSH };
        for (unsigned i = 0; i < 4; ++i) {
            struct row *r = &record.rows[i];
            int a, b;
            r->requested = modes[i];
            write_mxcsr(modes[i]);
            r->bits[0] = convert(sd, "2.2250738585072011e-308", &a);
            r->bits[1] = convert(sd, "4.9406564584124654e-324", &b);
            struct fp_state post = read_fp();
            r->controls = post.mxcsr & ~STICKY;
            r->sticky = post.mxcsr & STICKY;
            r->cw = post.cw;
            r->consumed = a && b;
            if (i < 3 && r->sticky == 0x30)
                record.n1_ps4_status_match |= 1u << i;
            int gradual = i == 1 || i == 3;
            if (!r->consumed || r->bits[0] != (gradual ? UINT64_C(0x000fffffffffffff) : 0) ||
                r->bits[1] != (gradual ? 1u : 0u))
                record.failures |= 1u << 5;
            if (r->controls != (modes[i] & ~STICKY) || post.cw != entry.cw)
                record.failures |= 1u << 6;
        }
    }
    restore_fp(entry);
    struct fp_state restored = read_fp();
    record.restored_mxcsr = restored.mxcsr;
    record.restored_cw = restored.cw;
    if (restored.mxcsr != entry.mxcsr || restored.cw != entry.cw)
        record.failures |= 1u << 7;

    unsigned long result = 4;
    unsigned char carry;
    __asm__ volatile("syscall; setc %1" : "+a"(result), "=qm"(carry)
        : "D"(1UL), "S"(&record), "d"(sizeof(record))
        : "rcx", "r11", "r8", "r9", "r10", "cc", "memory");
    if (carry || result != sizeof(record))
        return 2;
    return record.failures != 0;
}
