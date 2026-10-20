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
    return !found || !named;
}
