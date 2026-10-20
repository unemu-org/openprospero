/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-gf6.5 console experiment: the identity values the OpenProspero authinfo policy assumes
 * (docs/research/m3-authinfo.md, runtime/policies/authinfo.toml). Result on a PS4 11.00 title:
 * tests/experiments/m3_authinfo.app.expected.
 *   A1 587 get_authinfo for getpid(), 0 and -1: rc, carry, the nine words at +0..+0x47 and
 *      whether +0x48..+0x87 is all zero; a 0xa5 canary at +0x88 says how much was written
 *   A2 607 get_self_auth_info on files: the same words per path (SysCore, ShellCore, libkernel,
 *      Sysmodule, this title's eboot), and the error for a directory and a missing path
 *   A3 610 budget_get_ptype for getpid(), -1 and 0
 *   A4 sysctl machdep.idps: rc, length and only bytes 4..7 (product code and sub code). The
 *      other bytes identify the console and are never printed.
 * The result is the source for `store:`-free policy entries: the owner moves measured values
 * into runtime/policies/authinfo.toml with the record as the reason.
 */
#include "ps4abi.h"

static long m3a_sys6(long nr, long a, long b, long c, long d, long e, long f, int *failed)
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

static void m3a_print(const char *what, const char *arg, long rc, int f, unsigned char *buf)
{
    ps4abi_u64 *w = (ps4abi_u64 *)buf;
    int i, rest = 1;
    for (i = 0x48; i < 0x88; i++)
        rest &= buf[i] == 0;
    ps4abi_record("authinfo", "%s %s rc %ld failed %d authid %lx caps %lx %lx %lx %lx "
                  "attrs %lx %lx %lx %lx rest-zero %d canary %x", what, arg, rc, f, w[0], w[1],
                  w[2], w[3], w[4], w[5], w[6], w[7], w[8], rest, buf[0x88]);
}

static void m3a_fill(unsigned char *buf, int n)
{
    int i;
    for (i = 0; i < n; i++)
        buf[i] = 0xa5;
}

void ps4abi_main(void)
{
    static const char *const paths[] = {
        "/system/sys/SceSysCore.elf", "/system/vsh/SceShellCore.elf",
        "/system/common/lib/libkernel.sprx", "/system/common/lib/libSceSysmodule.sprx",
        "/app0/eboot.bin", "/system", "/nonexistent-op-gf6.5",
    };
    static const long pids[] = { 0, -1 };
    unsigned char buf[0x90], idps[16];
    int f, pid, i, n, meta[2] = { 0, 3 }, oid[8];
    ps4abi_size len;
    long rc;

    pid = (int)m3a_sys6(20, 0, 0, 0, 0, 0, 0, &f);
    m3a_fill(buf, sizeof(buf));
    rc = m3a_sys6(587, pid, (long)buf, 0, 0, 0, 0, &f);
    m3a_print("A1 587", "getpid", rc, f, buf);
    for (i = 0; i < 2; i++) {
        m3a_fill(buf, sizeof(buf));
        rc = m3a_sys6(587, pids[i], (long)buf, 0, 0, 0, 0, &f);
        m3a_print("A1 587", i == 0 ? "pid0" : "pid-1", rc, f, buf);
    }
    for (i = 0; i < (int)(sizeof(paths) / sizeof(paths[0])); i++) {
        m3a_fill(buf, sizeof(buf));
        rc = m3a_sys6(607, (long)paths[i], (long)buf, 0, 0, 0, 0, &f);
        m3a_print("A2 607", paths[i], rc, f, buf);
    }
    rc = m3a_sys6(610, pid, 0, 0, 0, 0, 0, &f);
    ps4abi_record("authinfo", "A3 610 getpid rc %ld failed %d", rc, f);
    for (i = 0; i < 2; i++) {
        rc = m3a_sys6(610, pids[i], 0, 0, 0, 0, 0, &f);
        ps4abi_record("authinfo", "A3 610 %s rc %ld failed %d", i == 0 ? "pid0" : "pid-1", rc, f);
    }
    len = sizeof(oid);
    rc = m3a_sys6(202, (long)meta, 2, (long)oid, (long)&len, (long)"machdep.idps", 12, &f);
    ps4abi_record("authinfo", "A4 idps name2oid rc %ld failed %d len %lu", rc, f, len);
    if (!f && len >= sizeof(int) && len <= sizeof(oid)) {
        n = (int)(len / sizeof(int));
        len = sizeof(idps);
        rc = m3a_sys6(202, (long)oid, n, (long)idps, (long)&len, 0, 0, &f);
        ps4abi_record("authinfo", "A4 idps rc %ld failed %d len %lu bytes4-7 %02x %02x %02x %02x",
                      rc, f, len, idps[4], idps[5], idps[6], idps[7]);
    }
}
