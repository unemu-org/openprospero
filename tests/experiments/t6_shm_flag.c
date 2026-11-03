/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Question: What does shm_open's SDK-selected 0x200000 bit change?
 * Context: op-q8o.6 blocker 5, PS4 11.00, experiment title TMPS10054.
 * See docs/research/t6-celeste-boot.md, Blocker 5.
 * SAFETY LIMIT: Seven raw 482 opens on exactly two probe-owned names;
 * at most seven owned fds, seven 0x1000 truncates and seven shared mappings,
 * one mapping at a time, immediately unmapped without reading/writing bytes.
 * Only raw 189 fstat, 92 fcntl getters, 480 ftruncate, 477 mmap, 73 munmap,
 * 6 close and 483 shm_unlink on these objects; raw 610(-1) for the stamp.
 * No other names, devices, services, module loads, auth changes or foreign
 * PIDs. Namespace creation/removal and owned-object sizing are the only
 * mutations beyond ordinary runner logging. Run one instance at a time.
 * CommonDialog's self app id needs sceLncUtilGetAppStatus (library/IPMI).
 * Instead reserve fixed probe prefix 6f705436 ("opT6"), NOT an app id:
 * /6f705436OpShmA and /6f705436OpShmB. Never use a CdlgShWk name.
 * Stop the matrix on guard damage or failed unmap; still close owned fds
 * and unlink both names. Cleanup failures mean an incomplete experiment.
 * Retail result 2026-11-03 (owner console, PS4 11.00, title TMPS10054):
 * t6_shm_flag.expected.
 * exp-host budget-us 10000000
 */

#include "dynlib_common.h"
#include "stamp.h"

#define TAG "t6_shm_flag"
#define EXTRA 0x200000
#define RDWR_CREATE 0x202
#define EXCL 0x800
#define LENGTH 0x1000
#define ENOENT_VALUE 2
#define CANARY 0xa5a5a5a5a5a5a5a5UL

extern int *__error(void);

/* Fixed strings avoid an app-id library call and any formatting dependency. */
static const char name_a[] = "/6f705436OpShmA";
static const char name_b[] = "/6f705436OpShmB";

struct result { long raw; int cf; };
/* Raw 189 uses the FreeBSD 9/11 stat layout, also assumed by t2_dev_list.
 * Do not use the build host's struct stat. Only successful guarded output
 * is decoded; offsets are an ABI assumption, not a measured retail fact. */
struct stat9 {
    unsigned dev, ino;
    unsigned short mode, nlink;
    unsigned uid, gid, rdev;
    struct { long sec, nsec; } atime, mtime, ctime;
    long size, blocks;
    unsigned blksize, flags, gen;
    int spare;
    struct { long sec, nsec; } birthtime;
};
struct guarded_stat { ps4abi_u64 before[2]; struct stat9 value; ps4abi_u64 after[2]; };
_Static_assert(sizeof(long) == 8 && sizeof(unsigned) == 4, "LP64 ABI");
_Static_assert(sizeof(struct stat9) == 120, "raw 189 stat buffer");
_Static_assert(__builtin_offsetof(struct stat9, mode) == 8, "st_mode offset");
_Static_assert(__builtin_offsetof(struct stat9, size) == 72, "st_size offset");
_Static_assert(__builtin_offsetof(struct guarded_stat, after) == 136, "adjacent tail guard");

static long raw6(long nr, long a, long b, long c, long d, long e, long f, int *cf)
{
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=qm"(carry), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"(a), "S"(b), "d"(c) : "rcx", "r11", "memory", "cc");
    *cf = carry != 0;
    return nr;
}

static struct result call(const char *phase, const char *op, long nr, long fd,
                          long a, long b, long c, long d, long e, long f, int *errp)
{
    struct result r;
    /* Raw syscalls return ABI errno in RAX with CF and leave the linked
     * libkernel errno slot untouched. Capture that slot before logging. */
    *errp = 0;
    r.raw = raw6(nr, a, b, c, d, e, f, &r.cf);
    int saved_errno = *errp;
    ps4abi_record(TAG, "call phase %s op %s nr %ld fd %ld raw %ld hex %016lx cf %d "
                  "return %ld errno %ld slot_errno %d", phase, op, nr, fd,
                  r.raw, (ps4abi_u64)r.raw, r.cf, r.cf ? -1L : r.raw,
                  r.cf ? r.raw : 0L, saved_errno);
    return r;
}

static int success(struct result r) { return !r.cf && r.raw == 0; }

static int remove_name(const char *phase, const char *name, int *errp)
{
    ps4abi_record(TAG, "unlink phase %s name %s", phase, name);
    struct result r = call(phase, "shm_unlink", 483, -1, (long)name, 0, 0, 0, 0, 0, errp);
    return success(r) || (r.cf && r.raw == ENOENT_VALUE);
}

/* A successful descriptor stays open until final cleanup, so the existing
 * tests do not assume that closing the last fd preserves a flagged object. */
static long open_name(const char *phase, const char *name, unsigned flags, int *errp)
{
    ps4abi_record(TAG, "open phase %s name %s flags %08x mode 0666", phase, name, flags);
    struct result r = call(phase, "shm_open", 482, -1, (long)name, flags, 0666, 0, 0, 0, errp);
    return r.cf ? -1 : r.raw;
}

/* Return 1 to continue, 0 on guard damage, -1 on failed unmap. Never
 * dereference the mapping, even if ftruncate fails or it has zero size. */
static int inspect(const char *phase, long fd, int *errp)
{
    if (fd < 0) return 1;
    struct result r = call(phase, "F_GETFL", 92, fd, fd, 3, 0, 0, 0, 0, errp);
    if (!r.cf) ps4abi_record(TAG, "value phase %s F_GETFL %08lx", phase, (ps4abi_u64)r.raw);
    r = call(phase, "F_GETFD", 92, fd, fd, 1, 0, 0, 0, 0, errp);
    if (!r.cf) ps4abi_record(TAG, "value phase %s F_GETFD %08lx", phase, (ps4abi_u64)r.raw);
    struct guarded_stat g;
    s04_zero(&g.value, sizeof g.value);
    g.before[0] = g.before[1] = g.after[0] = g.after[1] = CANARY;
    r = call(phase, "fstat", 189, fd, fd, (long)&g.value, 0, 0, 0, 0, errp);
    int intact = g.before[0] == CANARY && g.before[1] == CANARY &&
                 g.after[0] == CANARY && g.after[1] == CANARY;
    ps4abi_record(TAG, "stat phase %s guards %d valid %d layout freebsd9_11", phase, intact, success(r) && intact);
    if (!intact) return 0;
    if (success(r))
        ps4abi_record(TAG, "value phase %s st_mode %08x st_size %ld st_dev %08x st_dev_nonzero %d",
                      phase, (unsigned)g.value.mode, g.value.size, g.value.dev, g.value.dev != 0);
    ps4abi_record(TAG, "truncate phase %s length 00001000", phase);
    call(phase, "ftruncate", 480, fd, fd, LENGTH, 0, 0, 0, 0, errp);
    ps4abi_record(TAG, "map phase %s addr NULL length 00001000 prot 3 flags MAP_SHARED offset 0", phase);
    r = call(phase, "mmap", 477, fd, 0, LENGTH, 3, 1, fd, 0, errp);
    if (!r.cf) {
        ps4abi_record(TAG, "unmap phase %s addr %016lx length 00001000", phase, (ps4abi_u64)r.raw);
        r = call(phase, "munmap", 73, fd, r.raw, LENGTH, 0, 0, 0, 0, errp);
        if (!success(r)) return -1;
    }
    return 1;
}

void ps4abi_main(void)
{
    long fds[7] = {-1, -1, -1, -1, -1, -1, -1};
    int guard_error = 0, unmap_error = 0, cleanup_error = 0, matrix_complete = 0;
    int *errp = __error();
    ps4abi_record(TAG, "context title TMPS10054 commit %s package %s own-process auth unchanged ordinary-title",
                  PS4ABI_COMMIT, PS4ABI_PACKAGE);
    if (!errp) { ps4abi_record(TAG, "done setup_error errno_unavailable"); return; }
    call("stamp", "process-type", 610, -1, -1, 0, 0, 0, 0, 0, errp);
    ps4abi_record(TAG, "names source fixed_probe_prefix prefix 6f705436 app_id_lookup skipped_library_ipmi "
                  "A %s B %s", name_a, name_b);
    /* Remove stale objects from earlier runs of this probe only. Failure
     * prevents creation/sizing; both final unlinks are still attempted. */
    int absent_a = remove_name("setup_A", name_a, errp);
    int absent_b = remove_name("setup_B", name_b, errp);
    if (!absent_a || !absent_b) {
        ps4abi_record(TAG, "matrix skipped reason setup_unlink_failed");
        goto cleanup;
    }
    const char *phases[] = {"create_A_plain", "create_B_extra", "reopen_A_extra",
                            "reopen_B_plain", "missing_A_extra", "missing_A_extra_rdwr",
                            "existing_B_excl_extra"};
    const unsigned flags[] = {RDWR_CREATE, EXTRA | RDWR_CREATE, EXTRA | RDWR_CREATE,
                               RDWR_CREATE, EXTRA, EXTRA | 2, EXTRA | 0x200 | EXCL};
    for (unsigned i = 0; i < 7; ++i) {
        /* A becomes the missing-name scratch object after both reopens.
         * Re-unlink before the second missing trial in case the unknown bit
         * unexpectedly created an object in the first trial. */
        if ((i == 4 || i == 5) && !remove_name(i == 4 ? "missing_A_1" : "missing_A_2", name_a, errp)) {
            ps4abi_record(TAG, "matrix stopped reason missing_name_not_established");
            goto cleanup;
        }
        if (i == 2 || i == 3)
            ps4abi_record(TAG, "existing phase %s prior_open_success %d", phases[i], fds[i - 2] >= 0);
        /* B's plain reopen includes O_CREAT. If both B opens failed, there
         * is no established existing B and this case must not be mislabeled. */
        if (i == 6 && fds[1] < 0 && fds[3] < 0) {
            ps4abi_record(TAG, "open phase %s skipped reason existing_B_unavailable", phases[i]);
            goto cleanup;
        }
        const char *name = i == 1 || i == 3 || i == 6 ? name_b : name_a;
        fds[i] = open_name(phases[i], name, flags[i], errp);
        int ok = inspect(phases[i], fds[i], errp);
        if (ok != 1) {
            guard_error = ok == 0;
            unmap_error = ok == -1;
            goto cleanup;
        }
    }
    matrix_complete = 1;
cleanup:
    for (unsigned i = 0; i < 7; ++i) {
        if (fds[i] >= 0) {
            struct result r = call("cleanup", "close", 6, fds[i], fds[i], 0, 0, 0, 0, 0, errp);
            fds[i] = -1; /* Never retry close on a potentially reused fd. */
            if (!success(r)) cleanup_error = 1;
        }
    }
    if (!remove_name("final_A", name_a, errp)) cleanup_error = 1;
    if (!remove_name("final_B", name_b, errp)) cleanup_error = 1;
    ps4abi_record(TAG, "done matrix_complete %d guard_error %d unmap_error %d cleanup_error %d",
                  matrix_complete, guard_error, unmap_error, cleanup_error);
}
