/* SPDX-License-Identifier: BSD-2-Clause
 * Our dynamic image: libkernel pthread creation, join and executable TLS.
 * Signatures follow the orbsdk libkernel.h declarations.
 */
#ifdef XLATE_C1_TIMING
#include "xlate_c1_protocol.h"
#endif
typedef void *Pthread;
typedef void *PthreadAttr;
extern int scePthreadCreate(Pthread *, const PthreadAttr *,
    void *(*)(void *), void *, const char *);
extern int scePthreadJoin(Pthread, void **);

#ifndef XLATE_C1_TIMING
#include "xlate_join_exit.h"
#endif

static volatile __thread unsigned long tls_value = 0x1234;

static void *child(void *arg)
{
    (void)arg;
#ifndef XLATE_C1_TIMING
    if (xlate_join_identity()) {
        xlate_join_complete(1);
        return (void *)1;
    }
#endif
    if (tls_value != 0x1234) {
#ifndef XLATE_C1_TIMING
        xlate_join_complete(1);
#endif
        return (void *)1;
    }
    tls_value = 0x5678;
#ifndef XLATE_C1_TIMING
    xlate_join_complete(0);
#endif
    return (void *)tls_value;
}

int main(void)
{
#ifdef XLATE_C1_TIMING
    xlate_c1_marker(1, C1_INIT_THREAD);
    xlate_c1_marker(2, C1_INIT_THREAD);
#endif
    Pthread thread;
    void *value = (void *)0;
    if (tls_value != 0x1234)
        return 1;
    if (scePthreadCreate(&thread, (const PthreadAttr *)0, child, (void *)0,
        "xlate-lk-child") != 0)
        return 2;
#ifndef XLATE_C1_TIMING
    if (xlate_join_retired())
        return 6;
#endif
    if (scePthreadJoin(thread, &value) != 0)
        return 3;
    if (value != (void *)0x5678)
        return 4;
    if (tls_value != 0x1234)
        return 5;
#ifdef XLATE_C1_TIMING
    xlate_c1_marker(3, C1_INIT_THREAD);
#else
    static const char marker;
    unsigned long result = 4;
    __asm__ volatile("syscall" : "+a"(result)
        : "D"(~0UL), "S"(&marker), "d"(0x4f50UL)
        : "rcx", "r11", "cc", "memory");
#endif
    return 0;
}
