/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Retail limit probe, not run by the worker. Only our own process/registrations:
 * raw Orbis 557/558: calibrate name length, then types 0x101 (mutex),
 * 0x102 (condition), then alternating.
 * No real pthread objects, other-process access, identity changes or hooks.
 * Counts/errno/IDs only; never print names, content, addresses or private data.
 * ABI/evidence and supervisor run command: docs/research/t2-namedobj-limit.md.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

#define LIMIT 70000U
struct owned {
    long id;
    ps4abi_u64 content[8];
};
#define MAP_SIZE ((sizeof(struct owned) * LIMIT + 0x3fffUL) & ~0x3fffUL)

#ifndef T2_NAMEDOBJ_LIMIT_TEST
static long raw6(long nr, long a, long b, long c, long d, long e, long f,
                 int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=r"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"(a), "S"(b), "d"(c)
        : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}
#endif

static unsigned kind(unsigned phase, unsigned index)
{
    return phase == 0 ? 0x101 : phase == 1 ? 0x102 : 0x101 + (index & 1);
}

/* Test all lengths, including after the first rejection; do not assume a
 * boundary from one failure. Each accepted registration is deleted at once. */
static unsigned name_limit(struct owned *scratch, int *retained)
{
    char name[65];
    unsigned longest = 0, usable = 0, tested = 0, created = 0, deleted = 0;
    unsigned first_rejected = 0, delete_errors = 0, unexpected = 0;
    long first_errno = 0, first_delete_errno = 0;
    int cf;

    *retained = 0;
    for (unsigned length = 1; length <= 64; length++) {
        long id, rc;
        for (unsigned i = 0; i < length; i++)
            name[i] = 'n';
        name[length] = 0;
        tested++;
        id = raw6(557, (long)name, (long)scratch->content, 0x101, 0, 0, 0, &cf);
        if (cf) {
            if (!first_rejected) {
                first_rejected = length;
                first_errno = id;
            }
            unexpected += id != 63; /* Only ENAMETOOLONG measures this boundary. */
            continue;
        }
        created++;
        longest = length;
        if (length <= 6)
            usable = length;
        rc = raw6(558, id, 0x101, 0, 0, 0, 0, &cf);
        if (cf || rc) {
            delete_errors++;
            if (!first_delete_errno)
                first_delete_errno = cf ? rc : -1;
            rc = raw6(558, id, 0x101, 0, 0, 0, 0, &cf);
        }
        if (cf || rc) {
            *retained = 1;
            break;
        }
        deleted++;
    }
    ps4abi_record("namedobj_limit", "stage name_length type %u tested %u scan_cap %u "
                  "longest_accepted %u first_rejected_length %u first_rejected_errno %ld "
                  "created %u deleted %u delete_errors %u first_delete_errno %ld "
                  "remaining %d unexpected_errors %u",
                  0x101U, tested, 64U, longest, first_rejected, first_errno,
                  created, deleted, delete_errors, first_delete_errno, *retained, unexpected);
    return *retained || unexpected ? 0 : usable;
}

static void unique_name(char *name, unsigned phase, unsigned index,
                        unsigned length)
{
    unsigned prefix = length == 6 ? 2 : 0;
    /* Usually nm0000/nc0000/nx0000: six bytes, four base36 digits. For a
     * smaller measured limit use only digits and bound the namespace below. */
    if (prefix) {
        name[0] = 'n';
        name[1] = "mcx"[phase];
    }
    name[length] = 0;
    for (unsigned i = length; i > prefix; i--) {
        name[i - 1] = "0123456789abcdefghijklmnopqrstuvwxyz"[index % 36];
        index /= 36;
    }
}

void ps4abi_main(void)
{
    struct owned *objects;
    long map, rc;
    unsigned length, phase_cap = 1;
    int cf, retained;

    /* RW, MAP_PRIVATE|MAP_ANON; no MAP_FIXED, no persistent/global BSS. */
    map = raw6(477, 0, MAP_SIZE, 3, 0x1002, -1, 0, &cf);
    if (cf) {
        ps4abi_record("namedobj_limit", "setup mmap_errno %ld", map);
        return;
    }
    objects = (struct owned *)map;
    length = name_limit(objects, &retained);
    if (retained) {
        ps4abi_record("namedobj_limit", "incomplete 1 backing_retained 1");
        return;
    }
    for (unsigned i = 0; i < (length == 6 ? 4 : length); i++)
        phase_cap *= 36;
    if (phase_cap > LIMIT)
        phase_cap = LIMIT;
    ps4abi_record("namedobj_limit", "stage capacity_setup name_length %u "
                  "phase_cap %u safety_cap %u namespace_limited %d skipped %d",
                  length, phase_cap, LIMIT, phase_cap < LIMIT, length == 0);
    for (unsigned phase = 0; length && phase < 3; phase++) {
        unsigned count = 0, deleted = 0, errors = 0, remaining = 0;
        long failure_errno = 0, failure_rax = 0, last_id = -1;
        long first_failure_index = -1;
        int first_delete_errno = 0;
        char name[7];

        while (count < phase_cap) {
            unique_name(name, phase, count, length);
            rc = raw6(557, (long)name, (long)objects[count].content,
                      kind(phase, count), 0, 0, 0, &cf);
            if (cf) {
                first_failure_index = count; /* zero-based attempted name index */
                failure_errno = failure_rax = rc;
                break;
            }
            /* Record the exact returned ID, even zero or outside our ABI range.
             * A successful syscall is owned and must be offered to 558. */
            objects[count++].id = last_id = rc;
        }
        ps4abi_record("namedobj_limit", "phase %u count %u safety_cap %u phase_cap %u cap_reached %d "
                      "errno %ld first_failure_index %ld first_failure_id %d "
                      "first_failure_rax %ld last_success_id %ld",
                      phase, count, LIMIT, phase_cap, count == phase_cap, failure_errno,
                      first_failure_index, -1, failure_rax, last_id);
        /* 557 assigns no ID on failure: first_failure_id=-1 means unavailable,
         * not an inferred next ID. The attempt index identifies the failed call. */
        for (unsigned i = count; i > 0; i--) {
            unsigned index = i - 1;
            rc = raw6(558, objects[index].id, kind(phase, index), 0, 0, 0, 0, &cf);
            if (cf || rc) {
                errors++;
                if (!first_delete_errno)
                    first_delete_errno = cf ? (int)rc : -1;
                /* One bounded retry; still attempt all our other deletions. */
                rc = raw6(558, objects[index].id, kind(phase, index), 0, 0, 0, 0, &cf);
            }
            if (cf || rc)
                remaining++;
            else
                deleted++;
        }
        ps4abi_record("namedobj_limit", "phase %u cleanup_created %u deleted %u "
                      "delete_errors %u first_delete_errno %d remaining %u",
                      phase, count, deleted, errors, first_delete_errno, remaining);
        if (remaining) {
            /* Keep our content backing live if a deletion could not complete. */
            ps4abi_record("namedobj_limit", "incomplete 1 backing_retained 1");
            return;
        }
    }
    rc = raw6(73, map, MAP_SIZE, 0, 0, 0, 0, &cf);
    ps4abi_record("namedobj_limit", "complete 1 munmap_errno %ld", cf ? rc : 0L);
}
