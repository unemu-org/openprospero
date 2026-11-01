/* op-gf6.5: 587/610/607, 612 (op-mol.8) and machdep.idps for an Orbis process, no Sony
 * runtime.
 * argv: <"title" or a listed policy path> <other Orbis pid or 0> <native pid or 0>
 *       launch <daemon path> <other Orbis pid or 0> <native pid or 0>
 * Title values are the console's (PS4 11.00 game process,
 * tests/experiments/m3_authinfo.app.expected), written here, not taken from the generated
 * table. S27 daemon expectations are independent console records below; other listed
 * paths use the policy table. A listed launcher seeds daemon appinfo before exec
 * (appinfo is launch state, not an exec-profile field).
 * docs/research/m3-authinfo.md and docs/research/t3-authinfo-audit.md.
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

/* MEASURED: s27_authinfo_daemons.expected, all 17 words of 587 (zero tail),
 * successful 610 and all nine appinfo words. Paths: s27-home.md's measured
 * first-boot daemon table. Kept independent of the generated exec policy. */
struct daemon_record {
    struct sce_authinfo_policy profile;
    u64 appinfo[9];
};
static const struct daemon_record console_daemons[] = {
    /* SceGameLiveStreamin pid 45 */
    { { "/system/vsh/app/NPXS21000/eboot.bin", 0x3800000000000012UL,
        { 0x40001c0000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000403UL, 0, 0x303031325358504eUL, 0xff0000020030UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
    /* ScePartyDaemon pid 46 */
    { { "/system/vsh/app/NPXS21002/eboot.bin", 0x3801000000000013UL,
        { 0xffffffffffffffffUL, 0xffffffffffffffffUL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000504UL, 0, 0x303031325358504eUL, 0xff0000020032UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x100000200000UL, 0 } },
    /* webrtc_daemon.self pid 51 */
    { { "/system/vsh/app/NPXS21002/webrtc_daemon.self", 0x3800000010000010UL,
        { 0x1000007000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0, 0x800000000000004UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x60000504UL, 0, 0x303031325358504eUL, 0xff0000020032UL, 0x800000000087004cUL, 0x100000000UL, 0x4aUL, 0x100000200000UL, 0 } },
    /* SceAvCapture pid 44 */
    { { "/system/vsh/app/NPXS21003/eboot.bin", 0x3800000000000015UL,
        { 0x40001c0000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000302UL, 0, 0x303031325358504eUL, 0xff0000020033UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
    /* SceVideoCoreServer pid 47 */
    { { "/system/vsh/app/NPXS21004/eboot.bin", 0x3800000000000016UL,
        { 0x40001c0000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000605UL, 0, 0x303031325358504eUL, 0xff0000020034UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
    /* SceRemotePlay pid 48 */
    { { "/system/vsh/app/NPXS21006/eboot.bin", 0x3800000000000019UL,
        { 0x40001c0000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000706UL, 0, 0x303031325358504eUL, 0xff0000020036UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
    /* SceMusicCoreServer pid 53 */
    { { "/system/vsh/app/NPXS21007/eboot.bin", 0x380000000000001aUL,
        { 0x40001c0000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000b0aUL, 0, 0x303031325358504eUL, 0xff0000020037UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
    /* SceCloudClientDaemo pid 49 */
    { { "/system/vsh/app/NPXS21010/eboot.bin", 0x3801000000000013UL,
        { 0xffffffffffffffffUL, 0xffffffffffffffffUL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000807UL, 0, 0x313031325358504eUL, 0xff0000020030UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
    /* SceSpZeroConf pid 50 */
    { { "/system/vsh/app/NPXS21016/eboot.bin", 0x380000001000000eUL,
        { 0x1000007000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000004UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000908UL, 0, 0x313031325358504eUL, 0xff0000020036UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
    /* SceSocialScreenMgr pid 52 */
    { { "/system/vsh/app/NPXS21019/eboot.bin", 0x3800000000000037UL,
        { 0x40001c0000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000a09UL, 0, 0x313031325358504eUL, 0xff0000020039UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
    /* SceVoiceAndAgent pid 54 */
    { { "/system/vsh/app/NPXS21020/eboot.bin", 0x380000000000003eUL,
        { 0x40001c0000000000UL, 0x800000000000ff00UL, 0, 0 },
        { 0x4000400080000000UL, 0x8000000000000000UL, 0x800000000000001UL, 0xf0000000ffff4000UL }, 2, 0 },
      { 0x160000c0bUL, 0, 0x323031325358504eUL, 0xff0000020030UL, 0x8000000000000000UL, 0x100000000UL, 0x4aUL, 0x200000UL, 0 } },
};
#define NDAEMONS (sizeof(console_daemons) / sizeof(console_daemons[0]))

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

static const struct daemon_record *daemon_record(const char *path)
{
    for (u64 i = 0; i < NDAEMONS; i++)
        if (same(path, console_daemons[i].profile.path))
            return &console_daemons[i];
    return NULL;
}

static const struct sce_authinfo_policy *expected(const char *path)
{
    const struct sce_authinfo_policy *table = sce_authinfo_policies;
    const struct daemon_record *daemon = daemon_record(path);
    if (daemon != NULL)
        return &daemon->profile;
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

/* Run from the listed SysCore vnode, install launch state, then exec the
 * staged daemon. The daemon only reads appinfo, so an exec that loses launch
 * bytes fails against the independent record. */
static int launch_daemon(const char **argv)
{
    const struct daemon_record *daemon = daemon_record(argv[2]);
    int f, mib[4] = {1, 14, 35, 0};
    if (daemon == NULL) return 1;
    mib[3] = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f || mib[3] <= 0) return 1;
    i64 r = sc6(202, (i64)mib, 4, 0, 0, (i64)daemon->appinfo, 72, &f);
    check(!f && r == 0, "daemon launcher seeds recorded appinfo before exec");
    if (fails) return 1;
    const char *args[] = {argv[2], argv[2], argv[3], argv[4], NULL};
    const char *env[] = {NULL};
    sc6(59, (i64)argv[2], (i64)args, (i64)env, 0, 0, 0, &f);
    out("FAIL daemon launcher exec returned\n");
    return 1;
}

static int appinfo_matches(int pid, const struct daemon_record *daemon)
{
    u64 app[11], len = sizeof(app);
    int f, mib[4] = {1, 14, 35, pid};
    poison((unsigned char *)app, sizeof(app));
    i64 r = sc6(202, (i64)mib, 4, (i64)app, (i64)&len, 0, 0, &f);
    int ok = !f && r == 0 && len == 72;
    for (int i = 0; i < 9; i++) ok &= app[i] == daemon->appinfo[i];
    for (int i = 9; i < 11; i++) ok &= app[i] == 0xa5a5a5a5a5a5a5a5UL;
    return ok;
}

int main(long *ap)
{
    const char **argv = (const char **)(ap + 1);
    const struct sce_authinfo_policy *pol, *title = &console_title;
    int f, pid, other, native, ok;
    i64 r, t;

    if (ap[0] == 5 && same(argv[1], "launch"))
        return launch_daemon(argv);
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

    const struct daemon_record *daemon = daemon_record(argv[1]);
    if (daemon != NULL) {
        check(appinfo_matches(pid, daemon),
              "daemon appinfo matches all recorded launch words, nothing past 0x48");
        out("authinfo daemon "); out(pol->path); out("\n");
    }

    if (pol == title) {
        /* MEASURED tests/experiments/t3_auth607_order.expected: the title's
         * namespace decides first (ENOENT), then the file type (EINVAL);
         * a visible regular file is refused (EPERM). Nothing is written. */
        check(refused(GET_SELF_AUTH_INFO, (i64)"/nonexistent-607", 2 /* ENOENT */),
              "607 title caller: missing path is ENOENT and writes nothing");
        check(refused(GET_SELF_AUTH_INFO, (i64)"/", EINVAL),
              "607 title caller: directory is EINVAL and writes nothing");
        check(refused(GET_SELF_AUTH_INFO, (i64)argv[0], 1 /* EPERM */),
              "607 title caller: visible regular file is EPERM and writes nothing");
    } else {
        poison(buf, sizeof(buf));
        r = sc6(GET_SELF_AUTH_INFO, (i64)"/system/sys/SceSysCore.elf", (i64)buf, 0, 0, 0, 0, &f);
        check(!f && r == 0 &&
              ((u64 *)buf)[0] == expected("/system/sys/SceSysCore.elf")->authid &&
              buf[0x38] == 0 && buf[0x88] == 0xa5,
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
