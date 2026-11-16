/* SPDX-License-Identifier: BSD-2-Clause
 * Own M2t-3 PRX: exactly one absent strong FUNC import, an ordinary lld PLT,
 * and no init/fini, reload, unload, libc or signal-handler dependency.
 *
 * Packet H build contract (adapt build.py's build_dynlib common/link flags):
 * 1. Compile this source with -DXLATE_LAZY_BUILD_PROVIDER -fPIC -shared.
 *    Convert with orbis-elf --module-name m2t3absent --export xlate_lazy_missing
 *    --emit-import-db into an ISOLATED fixture NID DB; generate its import stub.
 *    This provider and its ELF/OELF/SELF must NEVER be staged in IMAGE_EXTRA.
 * 2. Compile this source WITHOUT that define, -fPIC -shared -fplt
 *    -Wl,--no-undefined, linking only the generated m2t3absent.so stub. Convert
 *    with --module-name xlate_lazy --export xlate_lazy_inspect
 *    --export xlate_lazy_call and that DB. Stage ONLY xlate_lazy.prx in
 *    /root/orbis/dynlib/. No NID rewriting or firmware-derived bytes are needed.
 * 3. Check finished metadata: one undefined STB_GLOBAL/STT_FUNC, one JMPREL
 *    R_X86_64_JMP_SLOT for xlate_lazy_missing, zero other strong imports;
 *    DT_NEEDED/provider/library m2t3absent, absent on every loader search path.
 *    Keep lld's context-bearing PLT; no -z now, -fno-plt or PLT relaxation.
 */
#include "xlate_lazy.h"

__attribute__((section(".data.sce_module_param"), aligned(16), used))
static struct {
    unsigned long size;
    unsigned int magic, version;
    unsigned long sdk;
} module_param = {24, 0x3c13f4bf, 1, 0x01000051};

#ifdef XLATE_LAZY_BUILD_PROVIDER
/* Build-time stub generation only. A staged provider invalidates the test.
 * orbis-elf requires DT_PLTGOT, and lld emits it only with a PLT: the
 * interposable self call (built with -fsemantic-interposition) gives one. */
int xlate_lazy_provider_value(void);
__attribute__((noinline)) int xlate_lazy_provider_value(void) { return 99; }
int xlate_lazy_missing(void) { return xlate_lazy_provider_value(); }
#else
extern int xlate_lazy_missing(void);

static unsigned int word32(const unsigned char *p)
{
    return (unsigned int)p[0] | (unsigned int)p[1] << 8 |
        (unsigned int)p[2] << 16 | (unsigned int)p[3] << 24;
}

int xlate_lazy_inspect(struct xlate_lazy_state *s)
{
    const unsigned char *plt, *zero;
    unsigned long context, dispatcher;

    __asm__("leaq xlate_lazy_missing@PLT(%%rip), %0" : "=r"(plt));
    /* Interpret only the own conventional PLT shape accepted by
     * sce_dynlib_plt_record. These are instruction encodings, not a capture. */
    if (plt[0] != 0xff || plt[1] != 0x25 || plt[6] != 0x68 || plt[11] != 0xe9)
        return 1;
    zero = plt + 16 + (int)word32(plt + 12);
    if (zero[0] != 0xff || zero[1] != 0x35 || zero[6] != 0xff || zero[7] != 0x25)
        return 2;
    context = (unsigned long)(zero + 6) + (long)(int)word32(zero + 2);
    dispatcher = (unsigned long)(zero + 12) + (long)(int)word32(zero + 8);
    if ((context & 7) != 0 || dispatcher != context + 8)
        return 3;
    s->slot = (unsigned long)(plt + 6) + (long)(int)word32(plt + 2);
    if ((s->slot & 7) != 0)
        return 4;
    s->pending = *(const volatile unsigned long *)s->slot;
    s->continuation = (unsigned long)(plt + 6);
    s->plt0 = (unsigned long)zero;
    s->resolver = *(const volatile unsigned long *)dispatcher;
    s->ordinal = word32(plt + 7);
    s->handle = *(const volatile unsigned long *)context;
    return 0;
}

__attribute__((noinline)) int xlate_lazy_call(void)
{
    return xlate_lazy_missing();
}
#endif
