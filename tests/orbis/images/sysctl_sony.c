/* op-gf6.9 / appinfo READ of op-gf6.5. No Sony runtime required.
 * argv: other Orbis pid, native pid, expected native TSC frequency,
 * optional system marker when executed at the listed SysCore path.
 * PTC is the process-start TSC; unknown trcmem values must fail visibly. */
#include "sce_test.h"
#include "memory_expect.h"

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

static u64 read_tsc(void)
{
    unsigned int lo, hi;
    __asm__ volatile("lfence; rdtsc; lfence" : "=a"(lo), "=d"(hi) :: "memory");
    return ((u64)hi << 32) | lo;
}

/* Resolve by name: the adapter MIB is routing, not a measured Sony number. */
static int process_ptc(void)
{
    int mib[24], f;
    u64 bytes = sizeof(mib), len, ptc[2] = {0, 0};
    i64 rc = byname("kern.proc.ptc", mib, &bytes, 0, &f);
    if (f || rc != 0 || bytes < 8 || bytes > sizeof(mib) || bytes % 4) return 0;
    int count = bytes / 4;
    len = 0;
    rc = read_mib(mib, count, 0, &len, &f);
    if (f || rc != 0 || len != 8) return 0;
    for (int i = 0; i < 2; i++) {
        len = sizeof(ptc[i]);
        rc = read_mib(mib, count, &ptc[i], &len, &f);
        if (f || rc != 0 || len != 8) return 0;
    }
    u64 later = read_tsc();
    return ptc[0] != 0 && ptc[0] == ptc[1] && ptc[0] <= later;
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

static void cpusetsize(void)
{
    const int mib[] = {1, 0x5343450b}, before[] = {1, 0x5343450a};
    const int want = 8;
    int f, ok = 1, malformed[] = {1, 0x5343450b, 0};
    u64 len;
    i64 rc;
    check(round_trip("kern.sched.cpusetsize", mib, 2,
                     (const unsigned char *)&want, 4, 0x80040002, 'I', 0),
          "cpusetsize name2oid/value/size/short-buffer/metadata round trip is int 8");
    check(value(mib, 2, (const unsigned char *)&want, 4),
          "cpusetsize private MIB reads int 8");
    for (int op = 2; op <= 7; op += 5)
        ok &= next_oid(op, before, 2, mib, 2);
    check(ok, "cpusetsize next/nextnoskip includes private leaf");
    ok = 1;
    for (int mode = 0; mode < 3; mode++) {
        int old = -1;
        len = sizeof(old);
        rc = sc6(202, (i64)mib, 2, (i64)&old, (i64)&len,
                 mode == 2 ? 0 : (i64)&want, mode == 1 ? 0 : 4, &f);
        ok &= f && rc == 1 && len == 4 && old == -1;
    }
    check(ok, "cpusetsize writes reject EPERM without changing output");
    len = 4;
    rc = read_mib(malformed, 3, 0, &len, &f);
    check(f && rc == EINVAL, "cpusetsize malformed descendant rejects EINVAL");
}

/* kern.rng_pseudo (op-mol.4): READ 11.00 callers read 64 bytes by name.
 * Fresh bytes per read; short buffers get that many bytes without ENOMEM. */
/* MEASURED s02_budget B1; READ libkernel 0x1915c requests eight bytes. */
static int configured_flexible(int system)
{
    int oid[24], f;
    u64 len = sizeof(oid), total = 0;
    i64 rc = byname("vm.budgets.mlock_total", oid, &len, 0, &f);
    if (f || rc != 0 || len != 8) return 0;
    len = sizeof(total);
    rc = read_mib(oid, 2, &total, &len, &f);
    return !f && rc == 0 && len == 8 && total == memory_expected[system].flexible_total;
}

/* MEASURED t4_flex_charge/refund: raw byte deltas, before any touch.
 * READ: libkernel alone subtracts 1 MiB and floors the public value. */
static int available_raw(const int *oid, u64 *available)
{
    int f;
    u64 len = sizeof(*available);
    i64 rc = read_mib(oid, 2, available, &len, &f);
    return !f && rc == 0 && len == 8;
}

static void available_flexible(int system)
{
    const u64 step = 16UL << 20;
    int oid[24], f, ok;
    u64 len = sizeof(oid), before = 0, after = 0;
    i64 rc = byname("vm.budgets.mlock_avail", oid, &len, 0, &f);
    check(!f && rc == 0 && len == 8, "mlock_avail name2oid uses the mlock_total mechanism");
    if (f || rc != 0 || len != 8) return;
    if (system) {
        len = 8;
        rc = read_mib(oid, 2, &before, &len, &f);
        check(f && rc == ENOENT, "SERVICE mlock_avail stays ENOENT until S7 (ASSUMED)");
        return;
    }
    ok = available_raw(oid, &before) && before <= memory_expected[0].flexible_total && before >= step;
    check(ok, "TITLE AvailableFlexibleMemorySize raw value is eight bytes within Configured 448 MiB");
    if (!ok) return;
    check(value(oid, 2, (unsigned char *)&before, 8), "mlock_avail eight-byte size/short-buffer/fault rules");
    i64 addr = sc6(477, 0, step, 3, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    check(!f, "untouched 16 MiB flexible map admitted");
    if (f) return;
    check(available_raw(oid, &after) && after == before-step, "MEASURED map charges full untouched length");
    volatile unsigned char *p = (volatile unsigned char *)addr;
    unsigned char observed = 0;
    for (u64 i = 0; i < step; i += 0x4000) observed |= p[i];
    check(observed == 0 && available_raw(oid, &after) && after == before-step,
          "MEASURED read faults add no flexible charge");
    for (u64 i = 0; i < step; i += 0x4000) p[i] = 0x5a;
    check(available_raw(oid, &after) && after == before-step, "MEASURED writes add no flexible charge");
    /* Use the gate's 32 KiB wiring range, within native RLIMIT_MEMLOCK. */
    rc = sc6(203, addr, 0x8000, 0, 0, 0, 0, &f);
    check(!f && rc == 0 && available_raw(oid, &after) && after == before-step,
          "MEASURED mlock adds no flexible charge");
    sc6(204, addr, 0x8000, 0, 0, 0, 0, &f);
    rc = sc6(75, addr, step, 5, 0, 0, 0, &f); /* MADV_FREE */
    check(!f && rc == 0 && available_raw(oid, &after) && after == before-step,
          "MEASURED MADV_FREE refunds nothing");
    rc = sc6(477, addr, step, 3, MAP_ANON | MAP_PRIVATE | 0x10, -1, 0, &f);
    check(!f && rc == addr && available_raw(oid, &after) && after == before-step,
          "MEASURED FIXED replacement is net zero");
    if (f || rc != addr) {
        sc6(73, addr, step, 0, 0, 0, 0, &f);
        return;
    }
    check(*(volatile unsigned char *)addr == 0, "MEASURED FIXED replacement has fresh zero pages");
    rc = sc6(73, addr, step, 0, 0, 0, 0, &f);
    check(!f && rc == 0 && available_raw(oid, &after) && after == before,
          "MEASURED munmap refunds the full length");
    addr = sc6(477, 0, step, 3, MAP_ANON | MAP_PRIVATE | 0x2000, -1, 0, &f);
    check(!f && available_raw(oid, &after) && after == before, "MEASURED MAP_SYSTEM has no charge");
    if (!f) sc6(73, addr, step, 0, 0, 0, 0, &f);
    /* Retail-shaped exhaustion: leave 8 MiB, refuse 16 MiB, then fit exactly.
     * EINVAL is MEASURED; exact-fit admission is ASSUMED. Untouched maps. */
    const u64 spare = 8UL << 20;
    addr = sc6(477, 0, before-spare, 3, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    check(!f && available_raw(oid, &after) && after == spare, "admission fixture leaves 8 MiB raw");
    if (f) return;
    rc = sc6(477, 0, step, 3, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    check(f && rc == EINVAL && available_raw(oid, &after) && after == spare,
          "MEASURED over-budget map is EINVAL with unchanged Available and live process");
    if (!f) sc6(73, rc, step, 0, 0, 0, 0, &f);
    rc = sc6(477, 0, spare, 3, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    check(!f && available_raw(oid, &after) && after == 0, "ASSUMED exact-fit map is admitted");
    if (!f) sc6(73, rc, spare, 0, 0, 0, 0, &f);
    sc6(73, addr, before-spare, 0, 0, 0, 0, &f);
    check(!f && available_raw(oid, &after) && after == before, "admission cleanup restores Available");
}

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

/* op-mol.45: these are OpenProspero normal-boot assumptions, not retail
 * measurements. Guest writes exercise rejection only; this is not the
 * console experiment t2_bootmode_sysctl.c, which never attempts a write. */
static void bootmode(void)
{
    const int backup[] = {1, 0x53434504}, safe[] = {1, 0x53434505};
    const int manu[] = {7, 0x53434506}, idps[] = {7, 0x53434502};
    const unsigned char zero[4] = {0};
    int f, ok = 1, malformed[3], one = 1;
    u64 len;
    i64 rc;
    check(round_trip("kern.backup_restore_mode", backup, 2, zero, 4, 0x80040002, 'I', 0),
          "backup_restore_mode normal boot zero (ASSUMED), size/fault/metadata round trip");
    check(round_trip("kern.init_safe_mode", safe, 2, zero, 4, 0x80040002, 'I', 0),
          "init_safe_mode normal boot zero (ASSUMED), size/fault/metadata round trip");
    check(round_trip("machdep.curr_manumode", manu, 2, zero, 4, 0x80040002, 'I', 0),
          "curr_manumode retail boot zero (ASSUMED), size/fault/metadata round trip");
    for (int op = 2; op <= 7; op += 5) {
        int before[] = {1, 0x53434503};
        ok &= next_oid(op, before, 2, backup, 2) && next_oid(op, backup, 2, safe, 2);
        ok &= next_oid(op, idps, 2, manu, 2);
    }
    check(ok, "boot-mode next/nextnoskip includes all three private leaves");
    ok = 1;
    for (int i = 0; i < 3; i++) {
        const int *mib = i == 0 ? backup : i == 1 ? safe : manu;
        unsigned char old[4] = {0xa5, 0xa5, 0xa5, 0xa5};
        len = 4;
        rc = sc6(202, (i64)mib, 2, (i64)old, (i64)&len, (i64)&one, 4, &f);
        ok &= f && rc == 45 && len == 4 && old[0] == 0xa5;
        rc = sc6(202, (i64)mib, 2, 0, 0, 1, 4, &f);
        ok &= f && rc == 45; /* reject before touching invalid new memory */
        rc = sc6(202, (i64)mib, 2, 0, 0, (i64)&one, 0, &f);
        ok &= f && rc == 45;
        rc = sc6(202, (i64)mib, 2, 0, 0, 0, 4, &f);
        ok &= f && rc == 45;
        malformed[0] = mib[0]; malformed[1] = mib[1]; malformed[2] = 0;
        rc = read_mib(malformed, 3, 0, &len, &f);
        ok &= f && rc == EINVAL;
        rc = sc6(202, (i64)malformed, 3, 0, 0, (i64)&one, 4, &f);
        ok &= f && rc == 45;
        ok &= value(mib, 2, zero, 4);
    }
    check(ok, "boot-mode writes reject EOPNOTSUPP and preserve normal reads; malformed reads reject EINVAL");
}

/* Retail record: process bytes/offsets are ABI facts; the process names,
 * PIDs and fd table of the payload host are not fixtures for this jail. */
static void process_records(int pid, int other, const char *comm)
{
    static union { u64 align; unsigned char b[1096 * 256]; } records;
    int mib[] = {1, 14, 1, pid}, f, ok;
    u64 len = sizeof(records.b);
    i64 rc = read_mib(mib, 4, records.b, &len, &f);
    int named = 1;
    for (u64 i = 0; i <= slen(comm); i++) named &= records.b[0x1bf + i] == comm[i];
    check(!f && rc == 0 && len == 1096 && *(int *)records.b == 1096 &&
          *(int *)(records.b + 0x48) == pid && named,
          "retail kern.proc.pid: 1096 bytes, pid at 0x48, comm at 0x1bf");
    mib[2] = 8; mib[3] = 0; len = sizeof(records.b);
    rc = read_mib(mib, 4, records.b, &len, &f);
    ok = !f && rc == 0 && len > 0 && len <= sizeof(records.b) && len % 1096 == 0;
    int found_self = 0, found_other = 0;
    if (ok) for (u64 off = 0; off < len; off += 1096) {
        unsigned char *p = records.b + off;
        ok &= *(int *)p == 1096 && p[0x1bf] != 0;
        found_self |= *(int *)(p + 0x48) == pid;
        found_other |= *(int *)(p + 0x48) == other;
    }
    check(ok && found_self && found_other,
          "retail kern.proc.proc: 1096-byte strides include visible Sony processes");
    const int nodes[] = {17, 24, 16};
    for (int i = 0; i < 3; i++) {
        mib[2] = nodes[i]; mib[3] = i == 0 ? pid : 0; len = sizeof(records.b);
        rc = read_mib(mib, 4, records.b, &len, &f);
        check(f && rc == ENOENT, i == 0 ? "retail kern.proc node 17 is ENOENT" :
              i == 1 ? "retail kern.proc node 24 is ENOENT" : "retail kern.proc node 16 is ENOENT");
    }
}

int main(long *ap)
{
    const char **argv = (const char **)(ap + 1);
    unsigned char zero[72] = {0};
    int f, pid, oid[24], mib[5] = {1, 14, 35, 0, 0}, sdk = 0x11008001;
    u64 len, freq;
    i64 rc;
    if (ap[0] != 5 && ap[0] != 6) return 1;
    check(memory_profile_matches(ap[0] == 6), "sysctl memory profile matches invocation mode");
    pid = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    check(!f && pid > 0, "sysctl fixture getpid");
    rc = sc6(610, pid, 0, 0, 0, 0, 0, &f);
    check(!f && rc == (ap[0] == 6 ? 2 : 0), "sysctl fixture expected title/system identity");
    process_records(pid, number(argv[1]), ap[0] == 6 ? "SceSysCore.elf" : "sysctl_sony");
    int compiled = 0x01000051;
    mib[2] = 36; mib[3] = pid;
    check(value(mib, 4, (unsigned char *)&compiled, 4),
          "compiled SDK self is four ProcParam bytes with guarded short buffers");
    compiled = 0x07508001; mib[3] = number(argv[1]);
    check(value(mib, 4, (unsigned char *)&compiled, 4),
          "compiled SDK other Sony image differs from self and firmware");
    mib[3] = number(argv[4]); len = 4;
    rc = read_mib(mib, 4, zero, &len, &f);
    check(f && rc == ESRCH, "compiled SDK invisible host process is ESRCH");
    mib[3] = number(argv[2]);
    rc = read_mib(mib, 4, zero, &len, &f);
    check(f && rc == ESRCH, "compiled SDK visible native process is ESRCH");
    mib[3] = 0x7fffffff;
    rc = read_mib(mib, 4, zero, &len, &f);
    check(f && rc == ESRCH, "compiled SDK missing process is ESRCH");
    mib[3] = pid;
    rc = sc6(202, (i64)mib, 4, 0, 0, (i64)&compiled, 4, &f);
    check(f && rc == 1, "compiled SDK writes reject EPERM before native AUXV dispatch");
    mib[2] = 35;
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
    check(configured_flexible(ap[0] == 6), "ConfiguredFlexibleMemorySize name2oid then uint64 read matches profile");
    available_flexible(ap[0] == 6);
    check(rng_pseudo(), "kern.rng_pseudo name2oid, name/oidfmt/next, 64-byte reads differ");
    cpusetsize();
    bootmode();
    check(process_ptc(), "kern.proc.ptc is uint64 process-start TSC, constant, nonzero and not after RDTSC");
    const char *unknown[] = {"vm.ps4dev.trcmem_total", "vm.ps4dev.trcmem_avail"};
    for (int i = 0; i < 2; i++) {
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
