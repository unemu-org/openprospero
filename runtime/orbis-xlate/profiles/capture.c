/* SPDX-License-Identifier: BSD-2-Clause
 * Own native amd64 probe. Run only in the supervisor's effective reference VM.
 * Emits the existing C1 text format; stderr/status are mandatory evidence.
 */
#include <stdint.h>
#include <stdio.h>

struct regs { uint32_t a, b, c, d; };
static struct regs cpuid(uint32_t leaf, uint32_t sub)
{
    struct regs r;
    __asm__ volatile("cpuid" : "=a"(r.a), "=b"(r.b), "=c"(r.c), "=d"(r.d)
        : "a"(leaf), "c"(sub));
    return r;
}
static int same(struct regs a, struct regs b)
{
    return a.a == b.a && a.b == b.b && a.c == b.c && a.d == b.d;
}
static void row(const char *kind, uint32_t leaf, int sub, struct regs r)
{
    printf("%s=0x%x,", kind, leaf);
    if (sub >= 0) printf("0x%x,", (unsigned)sub);
    printf("0x%x,0x%x,0x%x,0x%x\n", r.a, r.b, r.c, r.d);
}
static int snapshot(uint32_t leaf)
{
    struct regs first = cpuid(leaf, 0);
    if (leaf == 0xb || leaf == 0x1f) {
        unsigned terminal = 0;
        while (terminal < 256 && (cpuid(leaf, terminal).c & 0xff00)) {
            row("indexed", leaf, (int)terminal, cpuid(leaf, terminal));
            ++terminal;
        }
        if (terminal == 256) return 1;
        struct regs end = cpuid(leaf, terminal);
        if (terminal == 0 && same(first, (struct regs){0}) &&
            same(cpuid(leaf, 1), (struct regs){0})) {
            row("constant", leaf, -1, first);
        } else if (end.a == 0 && end.b == 0 && end.c == terminal) {
            /* Verify every derived tail entry against the actual probe. */
            for (unsigned sub = terminal; sub <= 255; ++sub)
                if (!same(cpuid(leaf, sub), (struct regs){0, 0, sub, end.d}))
                    return 1;
            row("topology", leaf, (int)terminal, end);
        } else return 1;
        return 0;
    }
    switch (leaf) {
    case 4: case 7: case 0xd: case 0xf: case 0x10: case 0x12:
    case 0x14: case 0x17: case 0x18: case 0x8000001d: case 0x80000020:
        /* Capture sparse holes and invalid replies too, rather than guessing
         * that the first zero ends a sparse enumeration. */
        for (unsigned sub = 0; sub <= 255; ++sub)
            row("indexed", leaf, (int)sub, cpuid(leaf, sub));
        row("invalid", leaf, -1, cpuid(leaf, 256));
        break;
    default:
        row("constant", leaf, -1, first);
    }
    return 0;
}
int main(void)
{
    struct regs basic = cpuid(0, 0), ext = cpuid(0x80000000, 0);
    struct regs one = cpuid(1, 0);
    if (basic.a > 255 || ext.a < 0x80000000 || ext.a > 0x800000ff ||
        (one.c & (3u << 26)) != (3u << 26)) return 1;
    uint32_t lo, hi;
    __asm__ volatile("xgetbv" : "=a"(lo), "=d"(hi) : "c"(0));
    puts("c1_cpuid=1\nprofile=EPYC-Rome-v1");
    printf("xcr0=0x%llx\n", (unsigned long long)(((uint64_t)hi << 32) | lo));
    struct regs fallback = cpuid(basic.a + 1, 0);
    /* QEMU 11.1.2 target/i386/cpu.c:8624-8641 redirects overflow in every
     * range to the highest BASIC leaf, retaining count (input ECX). There is
     * no highest-extended redirect. O6 has no Centaur leaves. */
    const uint32_t outside[] = {basic.a + 1, 0x40000002, 0x7fffffff,
        ext.a + 1, 0xbfffffff, 0xc0000000, 0xffffffff};
    const uint32_t subs[] = {0, 1, 2, 3, 63, 255, 256, 0xffffffff};
    int fixed = 1, highest = 1;
    for (unsigned l = 0; l < sizeof(outside)/sizeof(outside[0]); ++l)
        for (unsigned s = 0; s < sizeof(subs)/sizeof(subs[0]); ++s)
        {
            struct regs r = cpuid(outside[l], subs[s]);
            fixed &= same(r, fallback);
            highest &= same(r, cpuid(basic.a, subs[s]));
        }
    if (!fixed && !highest) {
        fputs("CPUID capture: unknown out-of-range policy\n", stderr);
        return 2;
    }
    /* Prefer the redirect when both fit (e.g. a constant highest leaf). */
    printf("out_of_range=%s\n", highest ? "highest-basic" : "fixed");
    printf("fallback=0x%x,0x%x,0x%x,0x%x\n", fallback.a, fallback.b, fallback.c, fallback.d);
    for (uint32_t leaf = 0; leaf <= basic.a; ++leaf)
        if (snapshot(leaf)) return 3;
    for (uint32_t leaf = 0x80000000; leaf <= ext.a; ++leaf)
        if (snapshot(leaf)) return 3;
    if (one.c & (1u << 31)) {
        uint32_t max = cpuid(0x40000000, 0).a;
        if (max >= 0x40000000 && max <= 0x400000ff)
            for (uint32_t leaf = 0x40000000; leaf <= max; ++leaf)
                row("constant", leaf, -1, cpuid(leaf, 0));
        else if (max != 0) return 4;
    }
    return ferror(stdout) ? 5 : 0;
}
