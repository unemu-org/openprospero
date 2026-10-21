/* op-gf6.9 / appinfo READ of op-gf6.5. No Sony runtime required.
 * argv: other Orbis pid, native pid, expected native TSC frequency.
 * Unknown ptc/trcmem values must fail visibly, never read a fabricated zero. */
#include "sce_test.h"

#define ESRCH 3
#define ENOENT 2
#define EFAULT 14
static int fails;

static void check(int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL "); out(what); out("\n");
    if (!ok) fails++;
}

static u64 number(const char *p)
{
    u64 n = 0;
    while (*p >= '0' && *p <= '9') n = n * 10 + *p++ - '0';
    return n;
}

static i64 read_mib(const int *mib, int count, void *buf, u64 *len, int *f)
{
    return sc6(202, (i64)mib, count, (i64)buf, (i64)len, 0, 0, f);
}

static i64 byname(const char *name, int *mib, u64 *len, int nul, int *f)
{
    int meta[2] = {0, 3};
    return sc6(202, (i64)meta, 2, (i64)mib, (i64)len,
               (i64)name, slen(name) + nul, f);
}

/* Same short-buffer rules as sysctl_old_user, with a canary past the copy. */
static int value(const int *mib, int count, const unsigned char *want, u64 size)
{
    unsigned char buf[80];
    u64 len;
    i64 rc;
    int f, ok = 1;
    for (u64 i = 0; i < sizeof(buf); i++) buf[i] = 0xa5;
    len = 999;
    rc = read_mib(mib, count, 0, &len, &f);
    ok &= !f && rc == 0 && len == size;
    len = sizeof(buf);
    rc = read_mib(mib, count, buf, &len, &f);
    ok &= !f && rc == 0 && len == size && buf[size] == 0xa5;
    for (u64 i = 0; i < size; i++) ok &= buf[i] == want[i];
    for (u64 i = 0; i < sizeof(buf); i++) buf[i] = 0xa5;
    len = size - 1;
    rc = read_mib(mib, count, buf, &len, &f);
    ok &= f && rc == ENOMEM && len == size - 1 && buf[size - 1] == 0xa5;
    for (u64 i = 0; i < size - 1; i++) ok &= buf[i] == want[i];
    len = 0;
    rc = read_mib(mib, count, buf, &len, &f);
    ok &= f && rc == ENOMEM && len == 0;
    rc = read_mib(mib, count, buf, 0, &f);
    ok &= f && rc == ENOMEM;
    rc = read_mib(mib, count, 0, 0, &f);
    ok &= !f && rc == 0;
    len = size;
    rc = read_mib(mib, count, (void *)1, &len, &f);
    ok &= f && rc == EFAULT;
    return ok;
}

/* name2oid -> value -> name/oidfmt. Metadata describes the handler prefix;
 * appinfo also names the pid instance without consulting the target process. */
static int round_trip(const char *name, const int *want_mib, int count,
                     const unsigned char *want, u64 size, unsigned int kind,
                     char fmt, int pid)
{
    int oid[24] = {0}, meta[6] = {0, 1}, f, ok = 1;
    unsigned char wire_fmt[6], instance[64], digits[16];
    u64 len = sizeof(oid), n, ndigits = 0;
    i64 rc = byname(name, oid, &len, 0, &f);
    if (f || rc != 0 || len != (u64)count * 4) return 0;
    for (int i = 0; i < count; i++) {
        ok &= oid[i] == want_mib[i];
        meta[i + 2] = oid[i];
    }
    ok &= value(meta, count + 2, (const unsigned char *)name, slen(name) + 1);
    meta[1] = 4;
    for (int i = 0; i < 4; i++) wire_fmt[i] = kind >> (8 * i);
    wire_fmt[4] = fmt; wire_fmt[5] = 0;
    ok &= value(meta, count + 2, wire_fmt, sizeof(wire_fmt));
    meta[1] = 5;
    len = sizeof(instance);
    rc = read_mib(meta, count + 2, instance, &len, &f);
    ok &= !f && rc == 0 && len > 1 && len <= sizeof(instance);
    if (!f && len > 0 && len <= sizeof(instance)) ok &= instance[len - 1] == 0;
    meta[1] = 6;
    rc = read_mib(meta, count + 2, instance, &len, &f);
    ok &= f && rc == ENOENT; /* no aggregation label, never native labels */
    if (pid > 0) {
        oid[count] = pid;
        meta[count + 2] = pid;
        n = slen(name);
        for (u64 i = 0; i < n; i++) instance[i] = name[i];
        instance[n++] = '.';
        for (unsigned int p = pid; p; p /= 10) digits[ndigits++] = '0' + p % 10;
        while (ndigits) instance[n++] = digits[--ndigits];
        instance[n++] = 0;
        meta[1] = 1;
        ok &= value(meta, count + 3, instance, n);
        meta[1] = 4;
        ok &= value(meta, count + 3, wire_fmt, sizeof(wire_fmt));
        count++;
    }
    ok &= value(oid, count, want, size);
    return ok;
}

static int next_oid(int op, const int *cursor, int count, const int *want, int want_count)
{
    int meta[6] = {0, op};
    for (int i = 0; i < count; i++) meta[i + 2] = cursor[i];
    return value(meta, count + 2, (const unsigned char *)want, want_count * 4);
}

/* kern.rng_pseudo (op-mol.4): READ 11.00 callers read 64 bytes by name.
 * Fresh bytes per read; short buffers get that many bytes without ENOMEM. */
static int rng_pseudo(void)
{
    static const unsigned char fmt[6] = {0x05, 0x00, 0x04, 0x80, 'S', 0};
    unsigned char a[80], b[80];
    int oid[24], meta[4] = {0, 1, 0, 0}, f, ok = 1, differ = 0;
    u64 len = sizeof(oid);
    i64 rc = byname("kern.rng_pseudo", oid, &len, 0, &f);
    ok &= !f && rc == 0 && len == 8 && oid[0] == 1 && oid[1] == 0x53434503;
    if (!ok) return 0;
    meta[2] = oid[0]; meta[3] = oid[1];
    ok &= value(meta, 4, (const unsigned char *)"kern.rng_pseudo", 16);
    meta[1] = 4;
    ok &= value(meta, 4, fmt, sizeof(fmt));
    meta[2] = 1; meta[3] = 0x53434502;
    ok &= next_oid(2, meta + 2, 2, oid, 2) && next_oid(7, meta + 2, 2, oid, 2);
    len = 0;
    rc = read_mib(oid, 2, 0, &len, &f);
    ok &= !f && rc == 0 && len == 64;
    for (u64 i = 0; i < sizeof(a); i++) a[i] = b[i] = 0xa5;
    len = 64;
    rc = read_mib(oid, 2, a, &len, &f);
    ok &= !f && rc == 0 && len == 64 && a[64] == 0xa5;
    len = 80;
    rc = read_mib(oid, 2, b, &len, &f);
    ok &= !f && rc == 0 && len == 64 && b[64] == 0xa5;
    for (int i = 0; i < 64; i++) differ |= a[i] != b[i];
    ok &= differ;
    for (u64 size = 1; size < 64; size += 39) {
        for (u64 i = 0; i < sizeof(a); i++) a[i] = 0xa5;
        len = size;
        rc = read_mib(oid, 2, a, &len, &f);
        ok &= !f && rc == 0 && len == size && a[size] == 0xa5;
    }
    len = 64;
    rc = read_mib(oid, 2, (void *)1, &len, &f);
    ok &= f && rc == EFAULT;
    return ok;
}

int main(long *ap)
{
    const char **argv = (const char **)(ap + 1);
    unsigned char zero[72] = {0};
    int f, pid, oid[24], mib[5] = {1, 14, 35, 0, 0}, sdk = 0x11008001;
    u64 len, freq;
    i64 rc;
    if (ap[0] != 4) return 1;
    pid = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    check(!f && pid > 0, "sysctl fixture getpid");
    mib[3] = pid;
    check(value(mib, 4, zero, 72), "appinfo self is exactly 72 zero bytes; sizes and faults");
    mib[3] = number(argv[1]);
    check(value(mib, 4, zero, 72), "appinfo other visible Orbis process");
    mib[3] = number(argv[2]); len = 72;
    rc = read_mib(mib, 4, zero, &len, &f);
    check(f && rc == ESRCH, "appinfo native target is ESRCH");
    mib[3] = 0x7fffffff;
    rc = read_mib(mib, 4, zero, &len, &f);
    check(f && rc == ESRCH, "appinfo missing target is ESRCH");
    rc = read_mib(mib, 3, zero, &len, &f);
    check(f && rc == EINVAL, "appinfo requires pid");
    rc = read_mib(mib, 5, zero, &len, &f);
    check(f && rc == EINVAL, "appinfo rejects extra component");
    mib[2] = 41;
    check(value(mib, 3, zero, 4), "MIB 41 is exactly four zero bytes; sizes and faults");
    rc = read_mib(mib, 4, zero, &len, &f);
    check(f && rc == EINVAL, "MIB 41 rejects pid");

    len = sizeof(oid);
    rc = byname("kern.proc.appinfo", oid, &len, 0, &f);
    check(!f && rc == 0 && len == 12 && oid[0] == 1 && oid[1] == 14 && oid[2] == 35,
          "appinfo name2oid returns Sony prefix");
    oid[3] = pid;
    check(value(oid, 4, zero, 72), "appinfo read after name2oid");
    len = sizeof(oid);
    rc = byname("kern.sdk_version", oid, &len, 1, &f);
    check(!f && rc == 0 && len == 8 && oid[0] == 1 && oid[1] == 0x53434501,
          "sdk name2oid returns adapter private MIB");
    check(value(oid, 2, (unsigned char *)&sdk, 4), "sdk is exactly 0x11008001; sizes and faults");
    const int appinfo_oid[] = {1, 14, 35}, value41_oid[] = {1, 14, 41};
    const int sdk_oid[] = {1, 0x53434501};
    check(round_trip("kern.proc.appinfo", appinfo_oid, 3, zero, 72, 0x80040005, 'S', pid),
          "Orbis appinfo name2oid/value/name/oidfmt round trip, including pid");
    check(round_trip("kern.proc.41", value41_oid, 3, zero, 4, 0x80040002, 'I', 0),
          "Orbis MIB 41 name2oid/value/name/oidfmt round trip");
    check(round_trip("kern.sdk_version", sdk_oid, 2, (unsigned char *)&sdk, 4, 0x80040002, 'I', 0),
          "Orbis SDK name2oid/value/name/oidfmt round trip");
    const int before_appinfo[] = {1, 14, 34}, before41[] = {1, 14, 40};
    const int before_sdk[] = {1, 0x53434500};
    for (int op = 2; op <= 7; op += 5) {
        check(next_oid(op, before_appinfo, 3, appinfo_oid, 3), "next/nextnoskip appinfo");
        check(next_oid(op, before41, 3, value41_oid, 3), "next/nextnoskip MIB 41");
        check(next_oid(op, before_sdk, 2, sdk_oid, 2), "next/nextnoskip private SDK");
    }
    len = 7; oid[1] = 0x7f7f7f7f;
    rc = byname("kern.sdk_version", oid, &len, 0, &f);
    check(f && rc == ENOMEM && len == 7 && ((unsigned char *)oid)[7] == 0x7f,
          "name2oid short buffer copies prefix and returns ENOMEM");
    len = 0;
    rc = byname("kern.sdk_version", 0, &len, 0, &f);
    check(!f && rc == 0 && len == 8, "name2oid size query");
    check(rng_pseudo(), "kern.rng_pseudo name2oid, name/oidfmt/next, 64-byte reads differ");
    const char *unknown[] = {"kern.proc.ptc", "vm.ps4dev.trcmem_total", "vm.ps4dev.trcmem_avail"};
    for (int i = 0; i < 3; i++) {
        len = sizeof(oid);
        rc = byname(unknown[i], oid, &len, 0, &f);
        check(f && rc == ENOENT, unknown[i]);
    }
    len = sizeof(oid);
    rc = byname("machdep.tsc_freq", oid, &len, 0, &f);
    check(!f && rc == 0 && len >= 8 && len <= sizeof(oid), "native tsc name2oid");
    freq = number(argv[3]);
    check(freq > 0 && value(oid, len / 4, (unsigned char *)&freq, 8),
          "tsc is native uint64 frequency; sizes and faults");
    check(fails == 0, "Sony sysctl read contract");
    return fails != 0;
}
