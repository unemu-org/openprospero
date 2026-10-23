/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.26: enumerate RegMgr filenames (532 ops 0xe/0xf) and /system_data/settings.
 * Never call CntlStart, stop, reset, sync, recover, backup, or a setter.
 * Read at most 64 bytes of regular files with O_RDONLY|O_NOFOLLOW; never devices.
 * Captured file headers stay in private console artifacts, outside the repository.
 * FreeBSD 9 dirent/stat layout assumption matches t2_dev_list.c; report raw errors.
 * ps4-abi table
 */
#include "ps4abi.h"

typedef unsigned short u16;

static long raw5(long nr, long a, long b, long c, long d, long e, int *failed)
{
    register long fourth __asm__("r10") = d;
    register long fifth __asm__("r8") = e;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=qm"(carry), "+r"(fourth), "+r"(fifth)
                     : "D"(a), "S"(b), "d"(c)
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

static void filenames(void)
{
    unsigned status = 0x5a5aa55a, i, count;
    char path[256];
    long rc;
    int f;

    rc = raw5(532, 0xe, 0, (long)&status, 0, 0, &f);
    ps4abi_record("regfiles", "count cf %d rax %ld status %x", f, rc, status);
    if (f || rc != 0 || status == 0x5a5aa55a || (status & 0x80000000u))
        return;
    count = status > 32 ? 32 : status;
    for (i = 0; i < count; i++) {
        fill(path, 0xa5, sizeof path);
        status = 0x5a5aa55a;
        rc = raw5(532, 0xf, i, (long)&status, (long)path, sizeof path - 1, &f);
        path[sizeof path - 1] = 0;
        if (f || status)
            ps4abi_record("regfiles", "index %u cf %d rax %ld status %x", i, f, rc, status);
        else
            ps4abi_record("regfiles", "index %u path %s", i, path);
    }
}

static void header(const char *path)
{
    unsigned char st[256], bytes[64];
    long fd, n, rc;
    unsigned i;
    int f;

    fill(st, 0, sizeof st);
    rc = raw5(190, (long)path, (long)st, 0, 0, 0, &f);
    if (f) {
        ps4abi_record("regfiles", "%s lstat errno %ld", path, rc);
        return;
    }
    ps4abi_record("regfiles", "%s mode %x uid %u gid %u", path,
                  (unsigned)*(u16 *)(st + 8), *(ps4abi_u32 *)(st + 12),
                  *(ps4abi_u32 *)(st + 16));
    if ((*(u16 *)(st + 8) & 0170000) != 0100000)
        return;
    fd = raw5(5, (long)path, 0x100, 0, 0, 0, &f); /* O_RDONLY | O_NOFOLLOW */
    if (f) {
        ps4abi_record("regfiles", "%s open errno %ld", path, fd);
        return;
    }
    /* Check the opened object as well as the directory entry. */
    rc = raw5(189, fd, (long)st, 0, 0, 0, &f); /* fstat */
    if (f || (*(u16 *)(st + 8) & 0170000) != 0100000) {
        ps4abi_record("regfiles", "%s fstat cf %d rax %ld", path, f, rc);
        raw5(6, fd, 0, 0, 0, 0, &f);
        return;
    }
    n = raw5(3, fd, (long)bytes, sizeof bytes, 0, 0, &f);
    ps4abi_record("regfiles", "%s read cf %d rax %ld", path, f, n);
    if (!f && n >= 0 && n <= (long)sizeof bytes) {
        for (i = 0; i < (unsigned)n; i += 8) {
            unsigned j;
            ps4abi_u64 v = 0;
            for (j = 0; j < 8 && i + j < (unsigned)n; j++)
                v |= (ps4abi_u64)bytes[i + j] << (8 * j);
            ps4abi_record("regfiles", "offset %u le %lx", i, v);
        }
    }
    raw5(6, fd, 0, 0, 0, 0, &f);
}

void ps4abi_main(void)
{
    unsigned char buf[4096];
    char path[300];
    const char *prefix = "/system_data/settings/";
    long fd, n, base = 0, off;
    unsigned entries = 0;
    int f, i, j;

    filenames();
    fd = raw5(5, (long)"/system_data/settings", 0x20100, 0, 0, 0, &f);
    if (f) {
        ps4abi_record("regfiles", "open settings errno %ld", fd);
        return;
    }
    while (entries < 64) {
        n = raw5(196, fd, (long)buf, sizeof buf, (long)&base, 0, &f);
        if (f || n <= 0 || n > (long)sizeof buf) {
            ps4abi_record("regfiles", "getdirentries cf %d rax %ld", f, n);
            break;
        }
        for (off = 0; off + 8 <= n && entries < 64;) {
            u16 size = *(u16 *)(buf + off + 4);
            unsigned len = buf[off + 7];
            const char *name = (const char *)buf + off + 8;
            if (size < 9 || off + size > n || len >= size - 8 || name[len] != 0) {
                ps4abi_record("regfiles", "invalid dirent offset %ld size %u len %u",
                              off, (unsigned)size, len);
                goto done;
            }
            off += size;
            if (name[0] == '.')
                continue;
            for (j = 0; j < (int)len && name[j] != '/'; j++)
                ;
            if (j != (int)len)
                continue;
            for (i = 0; prefix[i]; i++)
                path[i] = prefix[i];
            if ((unsigned)i + len >= sizeof path)
                continue;
            for (j = 0; j < (int)len; j++)
                path[i++] = name[j];
            path[i] = 0;
            entries++;
            header(path);
        }
    }
done:
    ps4abi_record("regfiles", "entries %u (limit 64)", entries);
    raw5(6, fd, 0, 0, 0, 0, &f);
}
