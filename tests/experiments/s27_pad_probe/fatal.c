/* SPDX-License-Identifier: BSD-2-Clause
 * Fatal paths use only the already-open probe result file and klog. No fopen,
 * environment-selected path, generic compatibility reporter or signal setup.
 */
#include "host.h"
#include <stdlib.h>

volatile int __abort_lock[1];
static int reporting;

_Noreturn void abort(void)
{
    ps4abi_host_incomplete("fatal");
    if (!__atomic_exchange_n(&reporting, 1, __ATOMIC_RELAXED))
        ps4abi_note("s27 fatal: abort; capture incomplete");
    _Exit(134);
}

_Noreturn void __assert_fail(const char *expr, const char *file, int line, const char *func)
{
    (void)expr; (void)file; (void)line; (void)func;
    abort();
}

_Noreturn void abort_message(const char *format, ...)
{
    (void)format;
    abort();
}
