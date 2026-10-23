/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.26: read current and initial boot settings and preserve both result channels.
 * Only syscall 532 read operations 2/4/6/7/8/9/0x19/0x1b are allowed below.
 * No control, event, reset, backup, log, initialization or write operations.
 * References and interpretation: docs/research/t2-regmgr.md.
 * Raw syscalls; no imports or pointer tables in the payload.
 * ps4-abi table
 */
#include "ps4abi.h"

static long regread(unsigned op, unsigned id, void *status, void *buf,
                    unsigned long size, int *failed)
{
    register long nr __asm__("rax") = 532;
    register long fourth __asm__("r10") = (long)buf;
    register long fifth __asm__("r8") = (long)size;
    unsigned char carry;

    if (!(op == 2 || op == 4 || op == 6 || op == 7 || op == 8 ||
          op == 9 || op == 0x19 || op == 0x1b)) {
        *failed = 1;
        return -1;
    }
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=qm"(carry), "+r"(fourth), "+r"(fifth)
                     : "D"((long)op), "S"((long)id), "d"(status)
                     : "rcx", "r9", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static void fill(void *p, unsigned char v, ps4abi_size n)
{
    volatile unsigned char *b = p;
    while (n--)
        *b++ = v;
}

static ps4abi_u64 word(const unsigned char *p, unsigned n)
{
    ps4abi_u64 v = 0;
    unsigned i;
    for (i = 0; i < n; i++)
        v |= (ps4abi_u64)p[i] << (i * 8);
    return v;
}

static void put(unsigned char *p, ps4abi_u64 v, unsigned n)
{
    unsigned i;
    for (i = 0; i < n; i++)
        p[i] = (unsigned char)(v >> (i * 8));
}

static void sample(unsigned op, unsigned id, ps4abi_u64 hash, unsigned size,
                   unsigned index, int null_value)
{
    struct {
        unsigned char before[16];
        unsigned char bytes[280];
        unsigned char after[16];
    } value;
    struct {
        ps4abi_u32 before, result, after;
    } status;
    unsigned i, changed = 0, checksum = 2166136261u;
    int f;
    long rc;

    if (size > sizeof value.bytes)
        return;
    fill(&value, 0xa5, sizeof value);
    status.before = 0x13579bdf;
    status.result = 0x5a5aa55a;
    status.after = 0x2468ace0;
    if (op == 0x19 || op == 0x1b) {
        put(value.bytes, hash, 8);
        put(value.bytes + 8, index, 4);
        put(value.bytes + 12, 0, 4);
        if (op == 0x1b)
            put(value.bytes + 16, size - 24, 8);
    }
    rc = regread(op, id, &status.result, null_value ? 0 : value.bytes, size, &f);
    for (i = 0; i < sizeof value.before; i++)
        changed += value.before[i] != 0xa5;
    for (i = size; i < sizeof value.bytes; i++)
        changed += value.bytes[i] != 0xa5;
    for (i = 0; i < sizeof value.after; i++)
        changed += value.after[i] != 0xa5;
    for (i = 0; i < size; i++)
        checksum = (checksum ^ value.bytes[i]) * 16777619u;
    ps4abi_record("regread", "op %x id %x hash %lx index %u len %u null %d "
                  "cf %d rax %ld status %x guards %x/%x outside %u checksum %x",
                  op, id, hash, index, size, null_value, f, rc, status.result,
                  status.before, status.after, changed, checksum);
    for (i = 0; i < size && i < 64; i += 8) {
        unsigned n = size - i < 8 ? size - i : 8;
        ps4abi_record("regread", "offset %u bytes %u le %lx",
                      i, n, word(value.bytes + i, n));
    }
}

void ps4abi_main(void)
{
    static const unsigned ids[] = {
        0x7802a200, 0x0b030000, 0x05070000, 0x7802c801, 0x02410000,
        0x7802c804, 0x14790000, 0x02020000, 0x02860100, 0x02820200,
        0x02820100, 0x02820800, 0x02828000, 0x02820500, 0x02820600,
        0x02040000, 0x0a080000, 0x5a020000, 0x6e010000, 0x6e040000,
        0x6e080000, 0x7802ba00
    };
    static const ps4abi_u64 hashes[] = {
        0x1ac46343411b3f40ULL, 0x503f69bde385a6acULL, 0x2d946f62aef8f878ULL,
        0x0c82671adf0eeb34ULL, 0x1be26343c3d71f40ULL,
        0x32ab6083911038b2ULL, 0x1867623ad98d3b92ULL
    };
    unsigned i;

    ps4abi_record("regread", "read-only; record host identity separately; no access escalation");
    for (i = 0; i < sizeof ids / sizeof ids[0]; i++) {
        sample(2, ids[i], 0, 4, 0, 0);
        sample(7, ids[i], 0, 4, 0, 0);
    }
    sample(4, 0x7802c802, 0, 256, 0, 0);
    sample(8, 0x7802c802, 0, 256, 0, 0);
    sample(4, 0x19800000, 0, 17, 0, 0);
    sample(8, 0x19800000, 0, 17, 0, 0);
    sample(6, 0x02820900, 0, 8, 0, 0);
    sample(9, 0x02820900, 0, 8, 0, 0);
    for (i = 0; i < sizeof hashes / sizeof hashes[0]; i++)
        sample(0x19, 0, hashes[i], 16, 0, 0);
    sample(0x1b, 0, 0x6b976df7f847ea43ULL, 41, 0, 0);
    /* Invalid/short reads distinguish errno, RegMgr status, and partial output. */
    sample(2, 0xffffffffu, 0, 4, 0, 0);
    sample(7, 0xffffffffu, 0, 4, 0, 0);
    sample(0x19, 0, 0xffffffffffffffffULL, 16, 0, 0);
    sample(2, 0x7802c801, 0, 0, 0, 0);
    sample(2, 0x7802c801, 0, 3, 0, 0);
    sample(2, 0x7802c801, 0, 8, 0, 0);
    sample(2, 0x7802c801, 0, 4, 0, 1);
    sample(4, 0x19800000, 0, 1, 0, 0);
    sample(4, 0x19800000, 0, 16, 0, 0);
}
