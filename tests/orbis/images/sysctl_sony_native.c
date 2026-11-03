/* Native 1.14.35.pid must still read the real environment, not appinfo. */
#include "sce_test.h"
static unsigned char buf[65536];

int main(long *ap)
{
    const char marker[] = "SYSCTL_SONY_NATIVE=freebsd-env-proof";
    int f, found = 0, mib[4] = {1, 14, 35, 0};
    u64 len = sizeof(buf);
    i64 rc;
    (void)ap;
    mib[3] = sc6(20, 0, 0, 0, 0, 0, 0, &f);
    if (f) return 1;
    rc = sc6(202, (i64)mib, 4, (i64)buf, (i64)&len, 0, 0, &f);
    if (f || rc != 0 || len == 0 || len > sizeof(buf)) return 1;
    for (u64 i = 0; i + sizeof(marker) <= len; i++) {
        u64 j;
        if (i != 0 && buf[i - 1] != 0) continue;
        for (j = 0; j < sizeof(marker) && buf[i + j] == (unsigned char)marker[j]; j++) {}
        if (j == sizeof(marker)) found = 1;
    }
    out(found ? "ok   native 1.14.35.pid is KERN_PROC_ENV\n" : "FAIL native environment\n");
    /* The same metadata query must retain the native name and pid suffix. */
    const char prefix[] = "kern.proc.env.";
    int meta[6] = {0, 1, 1, 14, 35, mib[3]}, named = 1;
    unsigned int named_pid = 0;
    u64 i;
    len = sizeof(buf);
    rc = sc6(202, (i64)meta, 6, (i64)buf, (i64)&len, 0, 0, &f);
    if (f || rc != 0 || len <= sizeof(prefix) || len >= sizeof(buf)) named = 0;
    if (named) {
        for (i = 0; i < sizeof(prefix) - 1; i++) named &= buf[i] == prefix[i];
        for (; i < len && buf[i] >= '0' && buf[i] <= '9'; i++)
            named_pid = named_pid * 10 + buf[i] - '0';
        named &= i == len - 1 && buf[i] == 0 && named_pid == (unsigned int)mib[3];
    }
    out(named ? "ok   native sysctl name remains kern.proc.env.pid\n" : "FAIL native sysctl name\n");
    mib[2] = 36; len = sizeof(buf);
    rc = sc6(202, (i64)mib, 4, (i64)buf, (i64)&len, 0, 0, &f);
    int auxv = !f && rc == 0 && len > 4 && len % 16 == 0;
    out(auxv ? "ok   native 1.14.36.pid remains KERN_PROC_AUXV\n" : "FAIL native AUXV\n");
    /* No native nodes are registered by the Orbis boot-mode adapter. */
    const char *names[] = {"kern.backup_restore_mode", "kern.init_safe_mode", "machdep.curr_manumode"};
    int isolated = 1;
    for (int j = 0; j < 3; j++) {
        int lookup[2] = {0, 3}, oid[2] = {j == 2 ? 7 : 1, 0x53434504 + j};
        len = sizeof(buf);
        rc = sc6(202, (i64)lookup, 2, (i64)buf, (i64)&len,
                 (i64)names[j], slen(names[j]), &f);
        isolated &= f && rc == 2;
        rc = sc6(202, (i64)oid, 2, (i64)buf, (i64)&len, 0, 0, &f);
        isolated &= f && rc == 2;
    }
    out(isolated ? "ok   native boot-mode names and private OIDs remain absent\n" : "FAIL native boot-mode isolation\n");
    mib[2] = 17; len = sizeof(buf);
    rc = sc6(202, (i64)mib, 4, (i64)buf, (i64)&len, 0, 0, &f);
    int threads = !f && rc == 0 && len >= 1088 && len % 1088 == 0 && *(int *)buf == 1088;
    mib[2] = 24; len = 0;
    rc = sc6(202, (i64)mib, 3, 0, (i64)&len, 0, 0, &f);
    threads &= !f && rc == 0 && len > 0 && len % 1088 == 0;
    out(threads ? "ok   native thread nodes 17/24 retain 1088-byte records\n" : "FAIL native thread nodes\n");
    /* OPENPROSPERO MAXCPU=1024: native sizeof(cpuset_t) remains 128 bytes. */
    const char cpuset_name[] = "kern.sched.cpusetsize";
    int lookup[] = {0, 3}, oid[24], cpuset_size = -1;
    len = sizeof(oid);
    rc = sc6(202, (i64)lookup, 2, (i64)oid, (i64)&len,
             (i64)cpuset_name, sizeof(cpuset_name) - 1, &f);
    int native_cpuset = !f && rc == 0 && len >= 8 && len <= sizeof(oid) &&
                        len % 4 == 0 && !(len == 8 && oid[0] == 1 && oid[1] == 0x5343450b);
    if (native_cpuset) {
        int count = len / 4;
        len = sizeof(cpuset_size);
        rc = sc6(202, (i64)oid, count, (i64)&cpuset_size, (i64)&len, 0, 0, &f);
        native_cpuset = !f && rc == 0 && len == 4 && cpuset_size == 128;
    }
    out(native_cpuset ? "ok   native kern.sched.cpusetsize remains 128 bytes\n" :
                        "FAIL native cpusetsize\n");
    return !found || !named || !isolated || !auxv || !threads || !native_cpuset;
}
