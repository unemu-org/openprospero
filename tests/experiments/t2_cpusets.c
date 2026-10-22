/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.15: read-only PS4 11.00 cpuset questions. The supervisor runs this.
 * Only getpid (20), cpuset_getid (486), cpuset_getaffinity (487); no setters,
 * set creation, process enumeration or device access. The framework logs results.
 * Probe numeric set ids 1..5, own PID, self PID/TID, and the returned base set.
 * Levels/whiches and the 16-byte mask are hypotheses from the source reading in
 * docs/research/t2-cpuset.md, not baked-in expected console answers. A GoldHEN
 * host describes its elevated system process, not a retail game process.
 * No pointer tables or writable globals: the linked payload needs no relocation.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

#define SYS_GETPID 20
#define SYS_CPUSET_GETID 486
#define SYS_CPUSET_GETAFFINITY 487
#define CPU_LEVEL_CPUSET 2
#define CPU_WHICH_TID 1
#define CPU_WHICH_PID 2
#define CPU_WHICH_CPUSET 3

static long sys5(long nr, long a, long b, long c, long d, long e, int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r9", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static void query(long level, long which, long id)
{
    struct {
        ps4abi_u32 before;
        int value;
        ps4abi_u32 after;
    } setid;
    ps4abi_u64 mask[4];
    long rc;
    int failed;

    setid.before = 0x12345678;
    setid.value = -1;
    setid.after = 0x87654321;
    rc = sys5(SYS_CPUSET_GETID, level, which, id, (long)&setid.value, 0, &failed);
    ps4abi_record("cpusets", "getid level %ld which %ld id %ld rc %ld carry %d setid %d guards %08x %08x",
                  level, which, id, rc, failed, setid.value, setid.before, setid.after);

    mask[0] = 0x123456789abcdef0UL;
    mask[1] = 0xa5a5a5a5a5a5a5a5UL;
    mask[2] = 0xa5a5a5a5a5a5a5a5UL;
    mask[3] = 0x0fedcba987654321UL;
    rc = sys5(SYS_CPUSET_GETAFFINITY, level, which, id, 16, (long)&mask[1], &failed);
    ps4abi_record("cpusets", "getaffinity level %ld which %ld id %ld size 16 rc %ld carry %d lo %016lx hi %016lx guards %016lx %016lx",
                  level, which, id, rc, failed, mask[1], mask[2], mask[0], mask[3]);
}

void ps4abi_main(void)
{
    long pid, rc, level, id;
    int failed, base = -1;

    pid = sys5(SYS_GETPID, 0, 0, 0, 0, 0, &failed);
    ps4abi_record("cpusets", "getpid rc %ld carry %d", pid, failed);
    if (failed)
        return;
    for (level = 1; level <= 3; level++) {
        for (id = 1; id <= 5; id++)
            query(level, CPU_WHICH_CPUSET, id);
        query(level, CPU_WHICH_PID, pid);
        query(level, CPU_WHICH_PID, -1);
        query(level, CPU_WHICH_TID, -1);
    }
    rc = sys5(SYS_CPUSET_GETID, CPU_LEVEL_CPUSET, CPU_WHICH_PID, -1,
              (long)&base, 0, &failed);
    ps4abi_record("cpusets", "base rc %ld carry %d setid %d", rc, failed, base);
    if (!failed && rc == 0 && base >= 0)
        query(CPU_LEVEL_CPUSET, CPU_WHICH_CPUSET, base);
}
