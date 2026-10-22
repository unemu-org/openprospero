/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-mol.17 console question: what /dev holds on a PS4 11.00 for the names SysCore's spawn path
 * opens (console, deci_stdin, deci_stdout, deci_stderr, deci_tty*), and of what type.
 * Read-only: it lists /dev with getdirentries (196), lstat (190)s every entry and readlink (58)s
 * symlinks. It never opens a device node. The layouts are FreeBSD 9's (struct dirent with a 32-bit
 * d_fileno, struct stat with 32-bit dev/ino and 16-bit mode at offset 8), which is this
 * repository's assumption; the printed raw values let a wrong layout show.
 * The host process is GoldHEN's (docs/research/console-2026-10-19.md), so the /dev seen is that
 * process's view.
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

#define SYS_OPEN 5
#define SYS_CLOSE 6
#define SYS_READLINK 58
#define SYS_LSTAT 190
#define SYS_GETDIRENTRIES 196
#define O_RDONLY 0
#define O_DIRECTORY 0x20000

static void fill(void *p, unsigned char v, ps4abi_size n)
{
    volatile unsigned char *b = p;
    while (n--)
        *b++ = v;
}

static int len(const char *s)
{
    int n = 0;
    while (s[n])
        n++;
    return n;
}

static void describe(const char *name)
{
    char path[300];
    unsigned char st[256];
    char link[256];
    const char *pre = "/dev/";
    long rc;
    int f, i = 0, j = 0;

    while (pre[j])
        path[i++] = pre[j++];
    for (j = 0; name[j] && i < (int)sizeof path - 1; j++)
        path[i++] = name[j];
    path[i] = 0;

    fill(st, 0, sizeof st);
    rc = sys4(SYS_LSTAT, (long)path, (long)st, 0, 0, &f);
    if (f) {
        ps4abi_record("devlist", "%s lstat errno %ld", path, rc);
        return;
    }
    ps4abi_record("devlist", "%s mode 0x%x uid %u gid %u rdev 0x%x ino %u",
                  path, (unsigned)*(u16 *)(st + 8), *(ps4abi_u32 *)(st + 12),
                  *(ps4abi_u32 *)(st + 16), *(ps4abi_u32 *)(st + 20), *(ps4abi_u32 *)(st + 4));
    if ((*(u16 *)(st + 8) & 0170000) == 0120000) {
        fill(link, 0, sizeof link);
        rc = sys4(SYS_READLINK, (long)path, (long)link, sizeof link - 1, 0, &f);
        if (f)
            ps4abi_record("devlist", "%s readlink errno %ld", path, rc);
        else
            ps4abi_record("devlist", "%s -> %s", path, link);
    }
}

void ps4abi_main(void)
{
    /* One string, not an array of pointers: the payload must carry no relocation. */
    const char *asked = "console\0deci_stdin\0deci_stdout\0deci_stderr\0deci_tty2\0deci_tty3\0ttyv0\0";
    unsigned char buf[4096];
    long fd, n, base = 0;
    int f, entries = 0;

    for (; *asked; asked += len(asked) + 1)
        describe(asked);

    fd = sys4(SYS_OPEN, (long)"/dev", O_RDONLY | O_DIRECTORY, 0, 0, &f);
    if (f) {
        ps4abi_record("devlist", "open /dev errno %ld", fd);
        return;
    }
    for (;;) {
        long off = 0;
        n = sys4(SYS_GETDIRENTRIES, fd, (long)buf, sizeof buf, (long)&base, &f);
        if (f) {
            ps4abi_record("devlist", "getdirentries errno %ld", n);
            break;
        }
        if (n == 0)
            break;
        while (off < n) {
            u16 reclen = *(u16 *)(buf + off + 4);
            unsigned type = buf[off + 6];
            const char *name = (const char *)(buf + off + 8);
            if (reclen == 0)
                break;
            if (!(name[0] == '.' && (name[1] == 0 || (name[1] == '.' && name[2] == 0)))) {
                ps4abi_record("devlist", "entry %s type %u", name, type);
                describe(name);
                entries++;
            }
            off += reclen;
        }
    }
    ps4abi_record("devlist", "entries %d", entries);
    sys4(SYS_CLOSE, fd, 0, 0, 0, &f);
}
