/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.18/op-mol.11 console question: do the modules ShellCore lists as needed but our 11.00
 * dump lacks exist on a retail PS4 11.00? Read-only: lstat (190) of fixed paths, then a
 * getdirentries (196) listing of the library directories filtered to names containing "PlayGo",
 * "Perf", "AppChecker" or "Twitch". Opens directories only; never opens or reads a module.
 * Layouts as tests/experiments/t2_dev_list.c (FreeBSD 9 dirent and stat).
 *
 * ps4-abi table
 */
#include "ps4abi.h"

typedef unsigned short u16;

static long sys4(long nr, long a, long b, long c, long d, int *failed)
{
    register long r10 __asm__("r10") = d;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=r"(carry), "+r"(r10)
                     : "D"(a), "S"(b), "d"(c)
                     : "rcx", "r8", "r9", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static int len(const char *s)
{
    int n = 0;
    while (s[n])
        n++;
    return n;
}

static int has(const char *s, const char *w)
{
    int i, j;
    for (i = 0; s[i]; i++) {
        for (j = 0; w[j] && s[i + j] == w[j]; j++)
            ;
        if (!w[j])
            return 1;
    }
    return 0;
}

static void probe(const char *path)
{
    unsigned char st[256];
    long rc;
    int f;
    rc = sys4(190, (long)path, (long)st, 0, 0, &f);
    if (f)
        ps4abi_record("libs", "%s errno %ld", path, rc);
    else
        ps4abi_record("libs", "%s exists mode 0x%x size %ld", path, (unsigned)*(u16 *)(st + 8),
                      *(long *)(st + 0x48));
}

static void scan(const char *dir)
{
    unsigned char buf[4096];
    long fd, n, base = 0, off;
    int f, total = 0;
    fd = sys4(5, (long)dir, 0x20000, 0, 0, &f);
    if (f) {
        ps4abi_record("libs", "open %s errno %ld", dir, fd);
        return;
    }
    for (;;) {
        n = sys4(196, fd, (long)buf, sizeof buf, (long)&base, &f);
        if (f || n <= 0)
            break;
        for (off = 0; off < n;) {
            u16 reclen = *(u16 *)(buf + off + 4);
            const char *name = (const char *)(buf + off + 8);
            if (reclen == 0)
                break;
            total++;
            if (has(name, "PlayGo") || has(name, "Perf") || has(name, "AppChecker") || has(name, "Twitch"))
                ps4abi_record("libs", "%s/%s", dir, name);
            off += reclen;
        }
    }
    ps4abi_record("libs", "%s entries %d", dir, total);
    sys4(6, fd, 0, 0, 0, &f);
}

void ps4abi_main(void)
{
    const char *paths = "/system/priv/lib/libScePlayGoDev.sprx\0/system/common/lib/libScePlayGoDev.sprx\0"
                        "/system/common/lib/libScePerf.sprx\0/system/common/lib/libSceAppChecker.sprx\0"
                        "/system/common/lib/libSceAbstractTwitch.sprx\0/system/vsh/sce_module/libScePlayGoDev.prx\0";
    const char *dirs = "/system/priv/lib\0/system/common/lib\0/system/vsh/sce_module\0";
    for (; *paths; paths += len(paths) + 1)
        probe(paths);
    for (; *dirs; dirs += len(dirs) + 1)
        scan(dirs);
}
