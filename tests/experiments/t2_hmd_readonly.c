/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 60000000
 * Owner-approved HMD category, 2026-10-26; supervisor runs on disconnected PS VR.
 * READ: libSceHmd initializer +0xbf0 opens these four paths in order, then
 * maps hmd_dist read-only/shared at offset zero. No ioctls or fd data I/O.
 * Additional approved case: second hmd_cmd open while the first is held.
 * All state is on the stack; no pointer tables or writable static data.
 * No retries, credential changes, other devices, library init or kernel reads.
 * See t2_hmd_readonly.md for redaction, interference risk and incomplete runs.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

#define PAGE_BYTES 0x4000u
#define PAGE_WORDS (PAGE_BYTES / 4u)

static long sys6(long nr, long a, long b, long c, long d, long e, long f,
                 int *failed)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=qm"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"(a), "S"(b), "d"(c) : "rcx", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static int close_one(long fd, const char *path, int duplicate)
{
    int failed;
    ps4abi_record("hmd", "close-enter path %s fd %ld duplicate %d", path, fd, duplicate);
    long rc = ps4abi_syscall3(6, fd, 0, 0, &failed);
    ps4abi_record("hmd", "close-return path %s fd %ld duplicate %d rc %ld errno %ld carry %d",
        path, fd, duplicate, failed ? -1L : rc, failed ? rc : 0L, failed);
    return !failed && rc == 0;
}

static int printable(unsigned char c)
{
    return c >= 0x20 && c <= 0x7e;
}

/* Conservatively hide any word overlapping two printable ASCII or UTF-16LE
 * characters. This includes short serial-like strings across word boundaries.
 * Unknown large numeric words are hidden separately, even if they are flags. */
static int textlike(const ps4abi_u32 *words, unsigned offset)
{
    const unsigned char *bytes = (const unsigned char *)words;
    unsigned start = offset > 3 ? offset - 3 : 0;
    for (unsigned i = start; i < offset + 4 && i + 1 < PAGE_BYTES; i++) {
        if (i + 2 > offset && printable(bytes[i]) && printable(bytes[i + 1]))
            return 1;
        if (i + 3 < PAGE_BYTES && printable(bytes[i]) && bytes[i + 1] == 0 &&
            printable(bytes[i + 2]) && bytes[i + 3] == 0)
            return 1;
    }
    return 0;
}

void ps4abi_main(void)
{
    const char paths[4][16] = {
        "/dev/hmd_cmd", "/dev/hmd_snsr", "/dev/hmd_3da", "/dev/hmd_dist"
    };
    long fds[4] = {-1, -1, -1, -1};
    ps4abi_u32 words[PAGE_WORDS];
    unsigned opened = 0, scanned = 0, nonzero = 0, redacted = 0;
    int failed, cleanup_ok = 1, mapped = 0;
    long mapping = 0, rc;

    ps4abi_record("hmd", "begin disconnected-required 1 no-ioctls 1 no-fd-data-io 1 no-retries 1");
    for (unsigned i = 0; i < 4; i++) {
        ps4abi_record("hmd", "open-enter path %s flags 2 duplicate 0", paths[i]);
        rc = ps4abi_syscall3(5, (long)paths[i], 2, 0, &failed);
        ps4abi_record("hmd", "open-return path %s fd %ld errno %ld carry %d duplicate 0",
            paths[i], failed ? -1L : rc, failed ? rc : 0L, failed);
        if (failed)
            goto cleanup;
        fds[i] = rc;
        opened++;
        if (i == 0) {
            ps4abi_record("hmd", "open-enter path %s flags 2 duplicate 1 first-fd %ld", paths[0], fds[0]);
            rc = ps4abi_syscall3(5, (long)paths[0], 2, 0, &failed);
            ps4abi_record("hmd", "open-return path %s fd %ld errno %ld carry %d duplicate 1",
                paths[0], failed ? -1L : rc, failed ? rc : 0L, failed);
            /* EBUSY etc. is an observation, not a reason to retry or skip sns. */
            if (!failed && !close_one(rc, paths[0], 1)) {
                cleanup_ok = 0;
                goto cleanup;
            }
        }
    }

    ps4abi_record("hmd", "mmap-enter fd %ld length 0x4000 prot 1 flags 1 offset 0", fds[3]);
    rc = sys6(477, 0, PAGE_BYTES, 1, 1, fds[3], 0, &failed);
    ps4abi_record("hmd", "mmap-return result 0x%lx errno %ld carry %d",
        failed ? ~0UL : (ps4abi_u64)rc, failed ? rc : 0L, failed);
    if (failed)
        goto cleanup;
    mapping = rc;
    mapped = 1;

    /* A bounded single pass over our read-only mapping. Device state can
     * change during the copy: this is not an atomic or stable-page claim. */
    ps4abi_record("hmd", "page-copy-enter bytes 0x4000 word-bytes 4");
    for (unsigned i = 0; i < PAGE_WORDS; i++)
        words[i] = ((volatile const ps4abi_u32 *)(ps4abi_u64)mapping)[i];
    scanned = PAGE_WORDS;
    ps4abi_record("hmd", "page-copy-return words %u raw-max 0xffff text-redaction 1", scanned);
    for (unsigned i = 0; i < PAGE_WORDS; i++) {
        if (words[i] == 0)
            continue;
        nonzero++;
        if (words[i] > 0xffffu || textlike(words, i * 4)) {
            redacted++;
            ps4abi_record("hmd", "word offset 0x%04x nonzero 1 value-redacted 1", i * 4);
        } else {
            ps4abi_record("hmd", "word offset 0x%04x value 0x%08x", i * 4, words[i]);
        }
    }
    ps4abi_record("hmd", "page-summary words %u zero %u nonzero %u redacted %u",
        scanned, scanned - nonzero, nonzero, redacted);
    for (unsigned i = 0; i < PAGE_WORDS; i++)
        ((volatile ps4abi_u32 *)words)[i] = 0;

cleanup:
    if (mapped) {
        ps4abi_record("hmd", "munmap-enter length 0x4000");
        rc = ps4abi_syscall3(73, mapping, PAGE_BYTES, 0, &failed);
        ps4abi_record("hmd", "munmap-return rc %ld errno %ld carry %d",
            failed ? -1L : rc, failed ? rc : 0L, failed);
        if (failed || rc != 0)
            cleanup_ok = 0;
    }
    for (unsigned i = opened; i > 0; i--)
        if (!close_one(fds[i - 1], paths[i - 1], 0))
            cleanup_ok = 0;
    ps4abi_record("hmd", "end opened %u page-words %u cleanup-ok %d", opened, scanned, cleanup_ok);
}
