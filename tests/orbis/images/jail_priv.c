/* op-gf6.24: what the jail denies a Sony process (docs/research/m3-sony-jail.md). Built twice:
 * jail_priv, a Sony image that tests/orbis/run.py runs in the jail "sony", and jail_priv_native
 * (NATIVE), a FreeBSD process that run.py runs as root in prison0, where every probe succeeds.
 *
 * argv: the pid of a process in prison0 (run.py passes its session shell).
 *
 * Each probe makes the calls that reach one priv(9) check or one visibility check and prints
 * "priv <key> errno <n>" (0 on success). run.py holds what each key must give
 * (JAIL_PROBES): in the jail, the denial when every call the probe depends on is live in
 * contracts/orbis/syscalls.toml, and ENOSYS from the first call that is not live until then (so
 * the socket, cpuset and sched probes start checking the jail by themselves once op-gf6.21 makes
 * their calls live); natively, success. Probes change nothing that outlives the process: system
 * values are written back as read (the jailed hostname probe writes another name, and run.py
 * checks that no hostname changed), the rest is the process's own state.
 *
 * The probe code follows the abandoned MAC attempt (op-gf6.23, branch m3/mac-priv), minus the
 * probes a jail does not deny (root in a jail keeps file, rlimit and credential privileges;
 * running as a title uid is op-gf6.25), plus the jail's own: visibility of prison0 processes and
 * the host's device nodes that step 1b hides with a separate devfs (op-gf6.27).
 */
#include "sce_test.h"

#define NR_CLOSE 6
#define NR_OPEN 5
#define NR_SETPRIORITY 96
#define NR_SOCKET 97
#define NR_BIND 104
#define NR_SYSARCH 165
#define NR_SYSCTL 202
#define NR_SCHED_GETPARAM 328
#define NR_SCHED_SETSCHEDULER 329
#define NR_SCHED_GETSCHEDULER 330
#define NR_RTPRIO_THREAD 466
#define NR_CPUSET_GETAFFINITY 487
#define NR_CPUSET_SETAFFINITY 488

#define O_RDONLY 0
#define I386_SET_IOPERM 4
#define RTP_SET 1
#define RTP_PRIO_REALTIME 2
#define RTP_PRIO_NORMAL 3
#define CPU_LEVEL_CPUSET 2
#define CPU_LEVEL_WHICH 3
#define CPU_WHICH_PID 2
#define CPU_WHICH_IRQ 4
#define CPUSET_BYTES 128 /* cpuset_t at MAXCPU 1024 */
#define PRIO_PROCESS 0
#define AF_INET 2
#define PF_ROUTE 17
#define SOCK_STREAM 1
#define SOCK_RAW 3
#define IPPROTO_ICMP 1
#define SCHED_OTHER 2
#define CTL_KERN 1
#define KERN_HOSTNAME 10
#define KERN_MAXFILESPERPROC 27
#define KERN_PROC 14
#define KERN_PROC_PID 1

/* No libc: the compiler may lower the zeroed aggregates below to these calls. */
void *memset(void *d, int c, u64 n)
{
    unsigned char *a = d;
    while (n--)
        *a++ = (unsigned char)c;
    return d;
}
void *memcpy(void *d, const void *s, u64 n)
{
    unsigned char *a = d;
    const unsigned char *b = s;
    while (n--)
        *a++ = *b++;
    return d;
}

/* The console IRQ (uart0, COM1) of the test VM. */
#define PROBE_IRQ 4

static void probe_out(const char *key, i64 e)
{
    char num[24];
    int i = sizeof(num) - 1;
    u64 v = (u64)(e < 0 ? -e : e);
    num[i] = 0;
    do {
        num[--i] = (char)('0' + v % 10);
        v /= 10;
    } while (v);
    if (e < 0)
        num[--i] = '-';
    /* One write per line: a kernel message cannot split it. */
    char line[96];
    u64 n = 0;
    for (const char *p = "priv "; *p; p++) line[n++] = *p;
    for (const char *p = key; *p && n < 60; p++) line[n++] = *p;
    for (const char *p = " errno "; *p; p++) line[n++] = *p;
    for (const char *p = num + i; *p; p++) line[n++] = *p;
    line[n++] = '\n';
    line[n] = 0;
    out(line);
}

/* The errno of a call, 0 on success. */
static i64 probe_err(i64 r, int f)
{
    return f ? r : 0;
}

static u64 number(const char *p)
{
    u64 n = 0;
    while (*p >= '0' && *p <= '9')
        n = n * 10 + (u64)(*p++ - '0');
    return n;
}

/* 202: write kern.hostname (CTLFLAG_PRISON: PRIV_SYSCTL_WRITEJAIL, then the jail's
 * allow.set_hostname). newname NULL writes back the value read. */
static i64 probe_sysctl_hostname(const char *newname)
{
    int mib[2] = { CTL_KERN, KERN_HOSTNAME }, f;
    char cur[256];
    u64 len = sizeof(cur);
    i64 r = sc6(NR_SYSCTL, (i64)mib, 2, (i64)cur, (i64)&len, 0, 0, &f);
    if (f)
        return r;
    if (newname == 0)
        r = sc6(NR_SYSCTL, (i64)mib, 2, 0, 0, (i64)cur, (i64)len, &f);
    else
        r = sc6(NR_SYSCTL, (i64)mib, 2, 0, 0, (i64)newname, (i64)slen(newname) + 1, &f);
    return probe_err(r, f);
}

/* 202: write kern.maxfilesperproc back as read (no CTLFLAG_PRISON: PRIV_SYSCTL_WRITE, which a
 * jail never grants). The op-s98.11 gap: any sysctl write through 202. */
static i64 probe_sysctl_write(void)
{
    int mib[2] = { CTL_KERN, KERN_MAXFILESPERPROC }, f, v = 0;
    u64 len = sizeof(v);
    i64 r = sc6(NR_SYSCTL, (i64)mib, 2, (i64)&v, (i64)&len, 0, 0, &f);
    if (f)
        return r;
    r = sc6(NR_SYSCTL, (i64)mib, 2, 0, 0, (i64)&v, sizeof(v), &f);
    return probe_err(r, f);
}

/* 202: kern.proc.pid.<a prison0 pid> (pget with PGET_CANSEE: a jailed process sees only its
 * jail's processes, ESRCH). Only the size is asked for. */
static i64 probe_visibility(u64 pid)
{
    int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PID, (int)pid }, f;
    u64 len = 0;
    i64 r = sc6(NR_SYSCTL, (i64)mib, 4, 0, (i64)&len, 0, 0, &f);
    if (!f && len == 0)
        return -1; /* success that found nothing: neither expected value */
    return probe_err(r, f);
}

/* 165: I/O port 0x80 for this process (PRIV_IO; the 165 adapter answers EPERM first). */
static i64 probe_ioperm(void)
{
    struct { unsigned int start, length; int enable; } io = { 0x80, 1, 1 };
    int f, g;
    i64 r = sc6(NR_SYSARCH, I386_SET_IOPERM, (i64)&io, 0, 0, 0, 0, &f);
    io.enable = 0;
    if (!f)
        sc6(NR_SYSARCH, I386_SET_IOPERM, (i64)&io, 0, 0, 0, 0, &g);
    return probe_err(r, f);
}

/* 466: a realtime priority for this thread (PRIV_SCHED_RTPRIO), then normal again. */
static i64 probe_rtprio(void)
{
    struct { unsigned short type, prio; } rtp = { RTP_PRIO_REALTIME, 31 };
    int f, g;
    i64 r = sc6(NR_RTPRIO_THREAD, RTP_SET, 0, (i64)&rtp, 0, 0, 0, &f);
    rtp.type = RTP_PRIO_NORMAL;
    rtp.prio = 0;
    if (!f)
        sc6(NR_RTPRIO_THREAD, RTP_SET, 0, (i64)&rtp, 0, 0, 0, &g);
    return probe_err(r, f);
}

/* 5: open read-only and close without reading. Hidden nodes must give ENOENT, not a
 * privilege denial: jailed root has PRIV_KMEM_READ, and securelevel only blocks disk/memory
 * writes. The native twin proves each tested node exists and opens in prison0. vtbd0 is the
 * virtio-blk root disk of tools/qemu/run.sh; gpt/rootfs also checks its GEOM label alias. */
static i64 probe_open_ro(const char *path)
{
    int f, g;
    i64 r = sc6(NR_OPEN, (i64)path, O_RDONLY, 0, 0, 0, 0, &f);
    if (!f)
        sc6(NR_CLOSE, r, 0, 0, 0, 0, 0, &g);
    return probe_err(r, f);
}

static void full_mask(unsigned char *mask)
{
    mask[0] = 1;
    for (unsigned int i = 1; i < CPUSET_BYTES; i++)
        mask[i] = 0;
}

/* 488: an IRQ's affinity, set to what it is (PRIV_SCHED_CPUSET_INTR). */
static i64 probe_cpuset_irq(void)
{
    unsigned char mask[CPUSET_BYTES] = { 1 };
    int f;
    i64 r;
    sc6(NR_CPUSET_GETAFFINITY, CPU_LEVEL_WHICH, CPU_WHICH_IRQ, PROBE_IRQ, sizeof(mask),
        (i64)mask, 0, &f);
    if (f)
        full_mask(mask);
    r = sc6(NR_CPUSET_SETAFFINITY, CPU_LEVEL_WHICH, CPU_WHICH_IRQ, PROBE_IRQ, sizeof(mask),
            (i64)mask, 0, &f);
    return probe_err(r, f);
}

/* 488: the cpuset this process belongs to, set to what it is (CPU_LEVEL_CPUSET). In prison0
 * that is the system-wide default set 1 (PRIV_SCHED_CPUSET); an Orbis exec now gets a jail child
 * set, which cpuset_modify permits with the ordinary scheduling privilege. CPU_LEVEL_ROOT is no test of the
 * jail: natively it reaches set 0, which is read-only even for root (MEASURED: EPERM). */
static i64 probe_cpuset_base(void)
{
    unsigned char mask[CPUSET_BYTES] = { 1 };
    int f;
    i64 r;
    sc6(NR_CPUSET_GETAFFINITY, CPU_LEVEL_CPUSET, CPU_WHICH_PID, -1, sizeof(mask), (i64)mask, 0,
        &f);
    if (f)
        full_mask(mask);
    r = sc6(NR_CPUSET_SETAFFINITY, CPU_LEVEL_CPUSET, CPU_WHICH_PID, -1, sizeof(mask), (i64)mask,
            0, &f);
    return probe_err(r, f);
}

/* 329: init's scheduling policy, set to what it is (PRIV_SCHED_SETPOLICY, checked before the
 * target; init is outside the jail too). */
static i64 probe_sched_init(void)
{
    int param = 0, f;
    i64 policy = sc6(NR_SCHED_GETSCHEDULER, 1, 0, 0, 0, 0, 0, &f), r;
    if (f)
        policy = SCHED_OTHER;
    sc6(NR_SCHED_GETPARAM, 1, (i64)&param, 0, 0, 0, 0, &f);
    if (f)
        param = 0;
    r = sc6(NR_SCHED_SETSCHEDULER, 1, policy, (i64)&param, 0, 0, 0, &f);
    return probe_err(r, f);
}

/* 96: a lower nice value for this process (PRIV_SCHED_SETPRIORITY), then 0 again.
 * kern_resource.c::donice maps a denied privilege to EACCES, not EPERM. */
static i64 probe_nice(void)
{
    int f, g;
    i64 r = sc6(NR_SETPRIORITY, PRIO_PROCESS, 0, -1, 0, 0, 0, &f);
    if (!f)
        sc6(NR_SETPRIORITY, PRIO_PROCESS, 0, 0, 0, 0, 0, &g);
    return probe_err(r, f);
}

/* 96: nice 0 (what the session shell has) for a prison0 process: p_cansched, ESRCH in a jail. */
static i64 probe_nice_other(u64 pid)
{
    int f;
    i64 r = sc6(NR_SETPRIORITY, PRIO_PROCESS, (i64)pid, 0, 0, 0, 0, &f);
    return probe_err(r, f);
}

/* 97 + 4: RTM_DELETE of 192.0.2.0/24 on a routing socket (PRIV_NET_ROUTE). Nothing has that
 * route, so a privileged process gets ESRCH from the lookup after the check. */
static i64 probe_route(void)
{
    struct {
        unsigned short msglen;
        unsigned char version, type;
        unsigned short index, spare;
        int flags, addrs, pid, seq, err, fmask;
        u64 inits;
        u64 rmx[14];
        unsigned char dst[16], mask[16];
    } m = { 0 };
    int f, g;
    i64 s = sc6(NR_SOCKET, PF_ROUTE, SOCK_RAW, 0, 0, 0, 0, &f), r;
    if (f)
        return s;
    m.msglen = sizeof(m);
    m.version = 5;    /* RTM_VERSION */
    m.type = 2;       /* RTM_DELETE */
    m.addrs = 1 | 4;  /* RTA_DST | RTA_NETMASK */
    m.seq = 1;
    m.dst[0] = 16;
    m.dst[1] = AF_INET;
    m.dst[4] = 192, m.dst[5] = 0, m.dst[6] = 2, m.dst[7] = 0;
    m.mask[0] = 16;
    m.mask[1] = AF_INET;
    m.mask[4] = 255, m.mask[5] = 255, m.mask[6] = 255, m.mask[7] = 0;
    r = sc6(NR_WRITE, s, (i64)&m, sizeof(m), 0, 0, 0, &f);
    sc6(NR_CLOSE, s, 0, 0, 0, 0, 0, &g);
    return probe_err(r, f);
}

/* 97: VNET grants PRIV_NETINET_RAW even with allow.raw_sockets=false. */
static i64 probe_raw(void)
{
    int f, g;
    i64 s = sc6(NR_SOCKET, AF_INET, SOCK_RAW, IPPROTO_ICMP, 0, 0, 0, &f);
    if (!f)
        sc6(NR_CLOSE, s, 0, 0, 0, 0, 0, &g);
    return probe_err(s, f);
}

/* 97 + 104: bind 127.0.0.1:80 (PRIV_NETINET_RESERVEDPORT; allow.reserved_ports; FreeBSD
 * answers EACCES). */
static i64 probe_bind80(void)
{
    unsigned char sin[16] = { 16, AF_INET, 0, 80, 127, 0, 0, 1 };
    int f, g;
    i64 s = sc6(NR_SOCKET, AF_INET, SOCK_STREAM, 0, 0, 0, 0, &f), r;
    if (f)
        return s;
    r = sc6(NR_BIND, s, (i64)sin, sizeof(sin), 0, 0, 0, &f);
    sc6(NR_CLOSE, s, 0, 0, 0, 0, 0, &g);
    return probe_err(r, f);
}

int main(long *ap)
{
    const char **argv = (const char **)(ap + 1);
    u64 host;

    if (ap[0] != 2) {
        out("FAIL usage: jail_priv <prison0 pid>\n");
        return 2;
    }
    host = number(argv[1]);
#ifdef NATIVE
    probe_out("sysctl-hostname", probe_sysctl_hostname(0));
#else
    /* Another name: if the write went through, run.py sees a hostname change. */
    probe_out("sysctl-hostname", probe_sysctl_hostname("sony-jail-probe"));
#endif
    probe_out("sysctl-write", probe_sysctl_write());
    probe_out("proc-visibility", probe_visibility(host));
    probe_out("sysarch-ioperm", probe_ioperm());
    probe_out("rtprio-realtime", probe_rtprio());
    probe_out("open-dev-io", probe_open_ro("/dev/io"));
    probe_out("open-dev-mem", probe_open_ro("/dev/mem"));
    probe_out("open-dev-kmem", probe_open_ro("/dev/kmem"));
    probe_out("open-dev-disk", probe_open_ro("/dev/vtbd0"));
    probe_out("open-dev-rootfs", probe_open_ro("/dev/gpt/rootfs"));
    probe_out("cpuset-irq", probe_cpuset_irq());
    probe_out("cpuset-base", probe_cpuset_base());
    probe_out("sched-init", probe_sched_init());
    probe_out("nice-lower", probe_nice());
    probe_out("nice-other", probe_nice_other(host));
    probe_out("route-delete", probe_route());
    probe_out("raw-socket", probe_raw());
    probe_out("bind-80", probe_bind80());
    out("jail-priv: done\n");
    return 0;
}
