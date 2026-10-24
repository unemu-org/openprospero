/* op-gf6.5: 587/610/607, 612 (op-mol.8) and machdep.idps for an Orbis process, no Sony
 * runtime.
 * argv: <"title" or a listed policy path> <other Orbis pid or 0> <native pid or 0>
 * Title values are the console's (PS4 11.00 game process,
 * tests/experiments/m3_authinfo.app.expected), written here, not taken from the generated
 * table; a listed path is checked against the table (its values are ASSUMED).
 * docs/research/m3-authinfo.md.
 */
#include "sce_test.h"

#define NULL ((void *)0)
struct sce_authinfo_policy {
    const char *path;
    u64 authid, caps[4], attrs[4];
    int ptype;
    unsigned int proc_type_flags;
};
#include "../../../kernel/sys/compat/sce/sce_authinfo_policy.h"

/* READ file ABI; ASSUMED caller/file profile policy, t2-fs-sandbox-type.md. */
#define GET_SELF_AUTH_INFO 607
#define ESRCH 3
#define EFAULT 14
#define AUTHINFO 0x88
#define GUARD 16
static int fails;

/* MEASURED: A1 587 getpid/pid0 and A3 610 getpid/pid-1 of m3_authinfo.app.expected.
 * The 612 flag word 0 of a title is ASSUMED (sce_start.c). */
static const struct sce_authinfo_policy console_title = {
    NULL, 0, { 0x2000000000000000UL, 0, 0, 0 }, { 0, 0, 0, 0 }, 0, 0
};

static void check(int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL "); out(what); out("\n");
    if (!ok) fails++;
}

static int same(const char *a, const char *b)
{
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

static u64 number(const char *p)
{
    u64 n = 0;
    while (*p >= '0' && *p <= '9') n = n * 10 + *p++ - '0';
    return n;
}

static const struct sce_authinfo_policy *expected(const char *path)
{
    const struct sce_authinfo_policy *table = sce_authinfo_policies;
    if (same(path, "title"))
        return &console_title;
    for (int i = 0; i < SCE_AUTHINFO_NPOLICIES; i++)
        if (same(path, table[i].path))
            return &table[i];
    return NULL;
}

static unsigned char buf[AUTHINFO + GUARD];

static void poison(unsigned char *b, u64 n)
{
    for (u64 i = 0; i < n; i++) b[i] = 0xa5;
}

static int untouched(void)
{
    for (u64 i = 0; i < sizeof(buf); i++)
        if (buf[i] != 0xa5) return 0;
    return 1;
}

/* The 0x88 bytes are the profile's words, then zero; the guard bytes after are untouched. */
static int read_as(i64 pid, const struct sce_authinfo_policy *pol)
{
    const u64 *w = (const u64 *)buf;
    int f, ok;
    i64 r;
    poison(buf, sizeof(buf));
    r = sc6(587, pid, (i64)buf, 0, 0, 0, 0, &f);
    ok = !f && r == 0 && w[0] == pol->authid;
    for (int i = 0; i < 4; i++) ok &= w[1 + i] == pol->caps[i] && w[5 + i] == pol->attrs[i];
    for (int i = 0x48; i < AUTHINFO; i++) ok &= buf[i] == 0;
    for (int i = AUTHINFO; i < AUTHINFO + GUARD; i++) ok &= buf[i] == 0xa5;
    return ok;
}

/* nr(a, buffer) fails with err and leaves every byte of the buffer as it was. */
static int refused(int nr, i64 a, i64 err)
{
    int f;
    i64 r;
    poison(buf, sizeof(buf));
    r = sc6(nr, a, (i64)buf, 0, 0, 0, 0, &f);
    return f && r == err && untouched();
}

static int ptype(i64 pid, i64 *out_type)
{
    int f;
    *out_type = sc6(610, pid, 0x5a5a, 0x5a5a, 0, 0, 0, &f);
    return f;
}

int main(long *ap)
{
    const char **argv = (const char **)(ap + 1);
    const struct sce_authinfo_policy *pol, *title = &console_title;
    int f, pid, other, native, ok;
    i64 r, t;

    if (ap[0] != 4 || (pol = expected(argv[1])) == NULL) {
        out("FAIL usage: authinfo <title|policy path> <orbis pid> <native pid>\n");
        return 1;
    }
    other = number(argv[2]);
    native = number(argv[3]);
    pid = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    check(!f && pid > 0, "authinfo fixture getpid");

    check(read_as(pid, pol) && read_as(0, pol),
          "587 getpid and 0 return this profile, nothing past 0x88");
    check(refused(587, -1, ESRCH), "587 -1 is ESRCH and writes nothing (MEASURED)");
    check(refused(587, 0x7fffffff, ESRCH) && refused(587, -2, ESRCH),
          "587 missing or other negative pid is ESRCH and writes nothing");
    poison(buf, sizeof(buf));
    r = sc6(587, pid, 1, 0, 0, 0, 0, &f);
    check(f && r == EFAULT && untouched(), "587 unwritable buffer is EFAULT");
    if (other) {
        check(read_as(other, title), "587 other visible Orbis process gets its own profile");
        check(!ptype(other, &t) && t == title->ptype, "610 other visible Orbis process");
    }
    if (native) {
        check(refused(587, native, ESRCH), "587 native target is ESRCH and writes nothing");
        check(ptype(native, &t) && t == ESRCH, "610 native target is ESRCH");
    }

    ok = !ptype(pid, &t) && t == pol->ptype;
    ok &= !ptype(-1, &t) && t == pol->ptype;
    ok &= ptype(0, &t) && t == ENOSYS;
    check(ok, "610 returns the process type for getpid and -1, ENOSYS for 0");
    check(ptype(0x7fffffff, &t) && t == ESRCH && ptype(-2, &t) && t == ESRCH,
          "610 missing or other negative pid is ESRCH");

    /* 612: size 0x10 in, the profile's flag word at +0xc, type 0 at +8. */
    u64 info[3] = {0x10, 0xa5a5a5a5a5a5a5a5UL, 0xa5a5a5a5a5a5a5a5UL};
    r = sc6(612, (i64)info, 0, 0, 0, 0, 0, &f);
    check(!f && r == 0 && info[0] == 0x10 &&
          info[1] == (u64)pol->proc_type_flags << 32 && info[2] == 0xa5a5a5a5a5a5a5a5UL,
          "612 answers this profile's flag word, nothing past 0x10");

    if (pol == title) {
        check(refused(GET_SELF_AUTH_INFO, (i64)"/system/sys/SceSysCore.elf", 1),
              "607 title caller is refused and writes nothing");
    } else {
        poison(buf, sizeof(buf));
        r = sc6(GET_SELF_AUTH_INFO, (i64)"/system/sys/SceSysCore.elf", (i64)buf, 0, 0, 0, 0, &f);
        check(!f && r == 0 && ((u64 *)buf)[0] == pol->authid && buf[0x38] == 0 && buf[0x88] == 0xa5,
              "607 system caller reads target file policy");
    }

    /* machdep.idps: name2oid for everyone; the value only for a listed (non-title) profile,
     * a title's read is the separate authinfo_idps image (SIGSYS). */
    int meta[2] = {0, 3}, oid[24];
    unsigned char idps[24];
    u64 len = sizeof(oid);
    r = sc6(202, (i64)meta, 2, (i64)oid, (i64)&len, (i64)"machdep.idps", 12, &f);
    check(!f && r == 0 && len == 8 && oid[0] == 7, "machdep.idps name2oid is 8 bytes (MEASURED)");
    if (pol != title) {
        poison(idps, sizeof(idps));
        len = sizeof(idps);
        r = sc6(202, (i64)oid, 2, (i64)idps, (i64)&len, 0, 0, &f);
        ok = !f && r == 0 && len == 16 && idps[4] == 0x01 && idps[5] == 0x83 && idps[16] == 0xa5;
        for (int i = 0; i < 16; i++) ok &= i == 4 || i == 5 || idps[i] == 0;
        check(ok, "machdep.idps value for a listed profile is the retail CEX code (ASSUMED)");
    }

    check(fails == 0, "Orbis authinfo contract");
    return fails != 0;
}
