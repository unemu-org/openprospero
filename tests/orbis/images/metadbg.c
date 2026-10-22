/* op-mol.20: the empty metadbg stream; VM policy, not a Sony event ABI.
 * The native parent observes our read wait before sending SIGUSR1.
 */
#include "freebsd_test.h"

struct action { void (*handler)(int, void *, void *); int flags; unsigned mask[4]; };
/* orbis_sendsig currently delegates to native sendsig. This prefix is from
 * pinned FreeBSD x86/ucontext.h + sys/_ucontext.h, NOT a Sony layout.
 * Inspect the interrupted syscall result, then exit: Orbis sigreturn is
 * unavailable. Do not return through the native trampoline's syscall 417. */
struct native_context { unsigned mask[4]; u64 mc[26]; };
static unsigned char header[32];
static unsigned char expected[32];

static void interrupted(int sig, void *info, void *context)
{
    struct native_context *uc = context;
    (void)info;
    int ok = sig == 30 && uc->mc[7] == 4 && (uc->mc[22] & 1) != 0;
    ok &= same(header, expected, sizeof(header));
    check(ok, "metadbg blocked read interrupted with EINTR and unchanged buffer");
    sys_exit(failures);
}

int main(void)
{
    i64 fd = S(5,"/dev/metadbg",0x100002,0);
    check(success(fd), "metadbg opens O_RDWR and O_CLOEXEC");
    if (failures) return 1;
    check(S(92,fd,1,0) == 1 && !failed, "metadbg descriptor has FD_CLOEXEC");
    i64 nonblock = S(5,"/dev/metadbg",0x100006,0);
    check(success(nonblock), "metadbg permits a second opener without invented exclusivity");
    if (failures) return 1;
    for (unsigned i = 0; i < sizeof(header); i++) header[i] = expected[i] = 0xa5;
    int ok = error(S(3,nonblock,header,sizeof(header)),35);
    ok &= same(header, expected, sizeof(header));
    check(ok, "metadbg empty nonblocking read gives EAGAIN without data");
    i64 flags = S(92,fd,3,0); /* F_GETFL */
    ok = success(flags) && success(S(92,fd,4,flags | 4)); /* F_SETFL, O_NONBLOCK */
    ok = ok && error(S(3,fd,header,sizeof(header)),35)
        && same(header, expected, sizeof(header));
    check(ok, "metadbg fcntl F_SETFL O_NONBLOCK enables EAGAIN without data");
    check(success(S(92,fd,4,flags)), "metadbg fcntl F_SETFL restores blocking mode");
    check(S(3,fd,header,0) == 0 && !failed, "metadbg zero length read transfers nothing");
    unsigned arg = 0xa5a5a5a5;
    check(error(S(54,fd,0x4004ff01,&arg),25) && arg == 0xa5a5a5a5,
          "metadbg unknown ioctl gives ENOTTY without output");
    check(error(S(4,fd,header,sizeof(header)),19), "metadbg unsupported write gives ENODEV");
    struct { int fd; short events, revents; } pollfd = { (int)fd, 5, 0 };
    check(S(209,&pollfd,1,0) == 0 && !failed && pollfd.revents == 0,
          "metadbg empty queue poll reports no events");
    close_fd(nonblock);
    struct action sa = { interrupted, 0x40, {0,0,0,0} }; /* SA_SIGINFO, no SA_RESTART */
    check(success(S(416,30,&sa,0)), "metadbg installs nonrestarting SIGUSR1 handler");
    if (failures) return 1;
    out("metadbg READY\n");
    S(3,fd,header,sizeof(header));
    out("FAIL metadbg blocking read returned before signal or teardown\n");
    close_fd(fd);
    return 1;
}
