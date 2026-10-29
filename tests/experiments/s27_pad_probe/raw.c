/* SPDX-License-Identifier: BSD-2-Clause
 * Orbis syscall result, before any libc/library conversion. Own calls only.
 */
#include "raw.h"
struct raw raw3(long nr, long a, long b, long c)
{
    struct raw r;
    __asm__ volatile("syscall; setc %1" : "+a"(nr), "=qm"(r.cf)
        : "D"(a), "S"(b), "d"(c) : "rcx", "r11", "r8", "r9", "r10", "memory", "cc");
    r.rc = nr;
    return r;
}
