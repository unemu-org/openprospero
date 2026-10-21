/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-5ry.35 console experiment: the floating-point control state of a PS4 11.00 title. t1_sonylib
 * found that the console's libSceLibcInternal strtod returns 0 for decimal subnormals where the
 * VM returns the subnormal; flush-to-zero (MXCSR.FTZ, bit 15) or denormals-are-zero (DAZ, bit 6)
 * would explain it. Lines:
 *
 *  X1 MXCSR (stmxcsr) and the x87 control word (fnstcw) at experiment entry
 *  X2 the same in a thread from scePthreadCreate, and X3 from pthread_create (both resolved
 *     from libkernel by name, joined at once)
 *  X4 the bits of strtod("2.2250738585072011e-308") and strtod("4.9406564584124654e-324") from
 *     libSceLibcInternal (handle found by name in the module list, 592/608), then MXCSR again:
 *     does the library change it?
 *  X5 the same two strtod calls after ldmxcsr with FTZ and DAZ cleared, and again with both
 *     set, each followed by MXCSR; the entry value is restored afterwards and X6 prints it.
 *
 * Expected output: tests/experiments/t1_mxcsr.app.expected (PS4 11.00 console record, 2026-10-21).
 */
#include "dynlib_common.h"

#define MX_MAX_MODULES 128
#define MX_FTZ 0x8000u
#define MX_DAZ 0x0040u

struct mx_state {
    unsigned mxcsr;
    unsigned short fcw;
};

static struct mx_state mx_thread_state;

static void mx_read(struct mx_state *s)
{
    unsigned m = 0;
    unsigned short c = 0;
    __asm__ volatile("stmxcsr %0" : "=m"(m));
    __asm__ volatile("fnstcw %0" : "=m"(c));
    s->mxcsr = m;
    s->fcw = c;
}

static void mx_write(unsigned m)
{
    __asm__ volatile("ldmxcsr %0" : : "m"(m));
}

static void *mx_thread(void *arg)
{
    (void)arg;
    mx_read(&mx_thread_state);
    return 0;
}

static void mx_print(const char *what, const struct mx_state *s)
{
    ps4abi_record("mxcsr", "%s mxcsr 0x%08x ftz %d daz %d fcw 0x%04x", what, s->mxcsr,
                  (s->mxcsr & MX_FTZ) != 0, (s->mxcsr & MX_DAZ) != 0, (unsigned)s->fcw);
}

static int mx_names(const char *got, const char *file)
{
    while (*got && *got == *file) {
        got++;
        file++;
    }
    return *got == 0 && (*file == 0 || (file[0] == '.' && file[1] == 's' && file[2] == 'p' &&
                                         file[3] == 'r' && file[4] == 'x' && file[5] == 0));
}

/* 608's name is the file name on the console and the module name in the VM (t1_sonylib.c). */
static int mx_find(const char *name)
{
    static struct s04_info_ex info;
    int handles[MX_MAX_MODULES];
    ps4abi_u64 count = 0, i;
    int failed;
    long rc = s04_sys4(592, (long)handles, MX_MAX_MODULES, (long)&count, 0, &failed);
    if (failed || rc || count > MX_MAX_MODULES)
        return -1;
    for (i = 0; i < count; i++) {
        s04_zero(&info, sizeof info);
        info.size = sizeof info;
        rc = s04_sys4(608, handles[i], 1, (long)&info, 0, &failed);
        if (!failed && rc == 0 && mx_names(info.name, name))
            return handles[i];
    }
    return -1;
}

static ps4abi_u64 mx_bits(double x)
{
    union { double d; ps4abi_u64 u; } b;
    b.d = x;
    return b.u;
}

static void mx_strtod(const char *what, double (*sd)(const char *, char **))
{
    struct mx_state s;
    ps4abi_u64 a = mx_bits(sd("2.2250738585072011e-308", 0));
    ps4abi_u64 b = mx_bits(sd("4.9406564584124654e-324", 0));
    mx_read(&s);
    ps4abi_record("mxcsr", "%s strtod 2.2250738585072011e-308 bits %016lx 4.9406564584124654e-324 "
                  "bits %016lx", what, a, b);
    mx_print(what, &s);
}

void ps4abi_main(void)
{
    struct mx_state entry, s;
    int (*create)(void *, const void *, void *(*)(void *), void *, const char *);
    int (*join)(ps4abi_u64, void **);
    int (*pcreate)(ps4abi_u64 *, const void *, void *(*)(void *), void *);
    int (*pjoin)(ps4abi_u64, void **);
    int (*dlsym)(int, const char *, void **);
    double (*sd)(const char *, char **) = 0;
    ps4abi_u64 tid;
    int rc, h;

    mx_read(&entry);
    mx_print("X1 entry", &entry);

    create = (int (*)(void *, const void *, void *(*)(void *), void *, const char *))
        ps4abi_resolve("scePthreadCreate");
    join = (int (*)(ps4abi_u64, void **))ps4abi_resolve("scePthreadJoin");
    if (create && join) {
        tid = 0;
        mx_thread_state.mxcsr = 0xffffffffu;
        mx_thread_state.fcw = 0xffff;
        rc = create(&tid, 0, mx_thread, 0, "t1_mxcsr");
        if (rc == 0)
            rc = join(tid, 0);
        ps4abi_record("mxcsr", "X2 scePthreadCreate/Join rc 0x%08x", (unsigned)rc);
        if (rc == 0)
            mx_print("X2 scePthread", &mx_thread_state);
    } else {
        ps4abi_record("mxcsr", "X2 scePthreadCreate or scePthreadJoin did not resolve");
    }

    pcreate = (int (*)(ps4abi_u64 *, const void *, void *(*)(void *), void *))
        ps4abi_resolve("pthread_create");
    pjoin = (int (*)(ps4abi_u64, void **))ps4abi_resolve("pthread_join");
    if (pcreate && pjoin) {
        tid = 0;
        mx_thread_state.mxcsr = 0xffffffffu;
        mx_thread_state.fcw = 0xffff;
        rc = pcreate(&tid, 0, mx_thread, 0);
        if (rc == 0)
            rc = pjoin(tid, 0);
        ps4abi_record("mxcsr", "X3 pthread_create/join rc %d", rc);
        if (rc == 0)
            mx_print("X3 pthread", &mx_thread_state);
    } else {
        ps4abi_record("mxcsr", "X3 pthread_create or pthread_join did not resolve");
    }

    dlsym = (int (*)(int, const char *, void **))ps4abi_resolve("sceKernelDlsym");
    h = mx_find("libSceLibcInternal.sprx");
    if (dlsym && h >= 0) {
        void *p = 0;
        rc = dlsym(h, "strtod", &p);
        if (rc == 0)
            sd = (double (*)(const char *, char **))p;
    }
    if (sd == 0) {
        ps4abi_record("mxcsr", "X4 strtod of libSceLibcInternal not found");
        return;
    }
    mx_strtod("X4 as started", sd);
    mx_read(&s);
    mx_write(s.mxcsr & ~(MX_FTZ | MX_DAZ));
    mx_strtod("X5 ftz daz cleared", sd);
    mx_write(s.mxcsr | MX_FTZ | MX_DAZ);
    mx_strtod("X5 ftz daz set", sd);
    mx_write(entry.mxcsr);
    mx_read(&s);
    mx_print("X6 restored", &s);
}
