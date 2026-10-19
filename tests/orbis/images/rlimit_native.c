/* op-s98.14: a FreeBSD helper that sets another process's RLIMIT_STACK through
 * kern.proc.rlimit ({CTL_KERN, KERN_PROC, KERN_PROC_RLIMIT, pid, RLIMIT_STACK}), the way a native
 * process can for a running Sony one, and reads it back.
 *   rlimit_native <pid> <KiB> [tag]     sets cur = max = KiB * 1024
 * Prints, each on a line of its own and prefixed with `<tag>-` when a tag is given:
 * `setrl-errno=<n>` (0 on success), `readback-errno=<n>`, `readback-cur=<bytes>`,
 * `readback-max=<bytes>`. The exit status is 1 when either the set or the readback failed. */
#include "sce_test.h"

#define NR_SYSCTL 202

struct rlim {
    i64 cur, max;
};

static u64 num(const char *d)
{
    u64 v = 0;
    while (*d >= '0' && *d <= '9')
        v = v * 10 + (u64)(*d++ - '0');
    return v;
}

static const char *tag;

static void dec(const char *what, u64 v)
{
    char d[24], t[25];
    int n = 0, i = 0;
    do
        d[n++] = (char)('0' + v % 10);
    while ((v /= 10) != 0 && n < 23);
    while (n > 0)
        t[i++] = d[--n];
    t[i] = 0;
    if (tag) {
        out(tag);
        out("-");
    }
    out(what);
    out(t);
    out("\n");
}

int main(long *ap)
{
    long argc = ap[0];
    int mib[5], fset, fget;
    struct rlim rl, back;
    u64 len = sizeof back;
    i64 rset, rget;

    if (argc < 3) {
        out("usage: rlimit_native <pid> <KiB> [tag]\n");
        return 2;
    }
    if (argc >= 4)
        tag = (const char *)ap[4];
    mib[0] = 1;                             /* CTL_KERN */
    mib[1] = 14;                            /* KERN_PROC */
    mib[2] = 37;                            /* KERN_PROC_RLIMIT */
    mib[3] = (int)num((const char *)ap[2]);
    mib[4] = 3;                             /* RLIMIT_STACK */
    rl.cur = rl.max = (i64)(num((const char *)ap[3]) * 1024);
    rset = sc6(NR_SYSCTL, (i64)mib, 5, 0, 0, (i64)&rl, sizeof rl, &fset);
    dec("setrl-errno=", fset ? (u64)rset : 0);
    back.cur = back.max = -1;
    rget = sc6(NR_SYSCTL, (i64)mib, 5, (i64)&back, (i64)&len, 0, 0, &fget);
    dec("readback-errno=", fget ? (u64)rget : 0);
    dec("readback-cur=", fget ? 0 : (u64)back.cur);
    dec("readback-max=", fget ? 0 : (u64)back.max);
    return fset || fget ? 1 : 0;
}
