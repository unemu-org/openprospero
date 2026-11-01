/* op-mol.46: native devctl through the Sony jail. No retail kernel input.
 * Test actual flags-4 behavior separately from explicit native FIONBIO. */
#include "freebsd_test.h"

struct action { void (*handler)(int, void *, void *); int flags; unsigned mask[4]; };
/* The Orbis frame has its mcontext at +0x40 (op-gf6.22); devctl_native.c
 * builds this file as a FreeBSD process, which gets the native frame (+0x10). */
#ifdef DEVCTL_NATIVE_FRAME
struct signal_context { unsigned mask[4]; u64 mc[26]; };
#else
struct signal_context { unsigned mask[4]; unsigned char prefix[0x30]; u64 mc[26]; };
#endif
static char record[1024], untouched[1024];

static int contains(const char *s, const char *token)
{
    for (; *s; s++) {
        const char *p = s, *q = token;
        while (*q && *p == *q) { p++; q++; }
        if (!*q) return 1;
    }
    return 0;
}

static void interrupted(int sig, void *info, void *context)
{
    struct signal_context *uc = context;
    (void)info;
    check(sig == 30 && uc->mc[7] == 4 && (uc->mc[22] & 1) != 0 &&
          same(record,untouched,sizeof(record)),
          "devctl raw quiet read preserves native error and buffer");
    out("devctl RAW_BLOCKED\n");
    sys_exit(failures);
}

int main(long *ap)
{
    const char **args = (const char **)(ap + 1);
    char mode = ap[0] > 1 ? args[1][0] : 'd';
    i64 fd = S(5,"/dev/devctl",4,0);
    if (mode == 'b') {
        check(error(fd,16), "devctl second reader gets native EBUSY");
        if (success(fd)) close_fd(fd);
        return failures;
    }
    check(success(fd), "devctl opens O_RDONLY|O_NONBLOCK");
    if (failures) return 1;
    check(S(92,fd,3,0) == 4 && !failed, "devctl file retains O_NONBLOCK");
    if (mode == 'r') {
        /* No FIONBIO here. In pinned native devctl these flags alone do
         * not initialize its separate nonblock field. Observe, do not fix. */
        struct action sa = {interrupted,0x40,{0,0,0,0}};
        check(success(S(416,30,&sa,0)), "devctl installs nonrestarting signal handler");
        if (failures) return 1;
        out("devctl RAW_READY\n");
        /* Delayed GEOM detach notifications can arrive after a drain.
         * Consume any queued records before observing the quiet read. */
        for (unsigned attempt = 0; attempt < 4096; attempt++) {
            for (unsigned i = 0; i < sizeof(record); i++) record[i] = untouched[i] = 0x5a;
            i64 n = S(3,fd,record,1023);
            if (error(n,35)) {
                check(same(record,untouched,sizeof(record)),
                      "devctl raw quiet read preserves native error and buffer");
                out("devctl RAW_EAGAIN\n");
                close_fd(fd);
                return failures;
            }
            if (failed || n <= 0) break;
            out("devctl raw consumed a queued host record\n");
        }
        out("FAIL devctl raw quiet read was not observed\n");
        close_fd(fd);
        return 1;
    }
    /* kern_ioctl skips FIONBIO when the file bit already matches. Clear
     * then enable so the native driver's separate field is initialized. */
    int clear = 0, one = 1;
    check(success(S(54,fd,0x8004667e,&clear)) && success(S(54,fd,0x8004667e,&one)),
          "devctl explicit native FIONBIO toggle succeeds");
    if (failures) return 1;
    /* Boot creates queued events even with devd disabled. Drain with a
     * bound, then require EAGAIN and an unchanged read buffer. */
    int quiet = 0;
    for (unsigned i = 0; i < 4096; i++) {
        i64 n = S(3,fd,record,1023);
        if (error(n,35)) { quiet = 1; break; }
        if (failed || n <= 0) break;
    }
    check(quiet, "devctl drains existing native events to EAGAIN");
    for (unsigned i = 0; i < sizeof(record); i++) record[i] = untouched[i] = 0x5a;
    check(error(S(3,fd,record,1023),35) && same(record,untouched,sizeof(record)),
          "devctl quiet read after FIONBIO returns EAGAIN without data");
    struct { int fd; short events, revents; } pollfd = {(int)fd,1,0};
    check(S(209,&pollfd,1,0) == 0 && !failed && pollfd.revents == 0,
          "devctl quiet native poll has no readiness");
    if (failures || mode != 'e') { close_fd(fd); return failures; }
    out("devctl EVENT_READY\n");
    int found = 0;
    for (unsigned tries = 0; tries < 50 && !found; tries++) {
        i64 ready = S(209,&pollfd,1,200);
        if (failed || ready < 0) break;
        if (ready == 0) continue;
        i64 n = S(3,fd,record,1023);
        if (error(n,35)) continue;
        if (failed || n <= 0 || n > 1023) break;
        record[n] = 0;
        int text = record[n-1] == '\n';
        for (i64 i = 0; i < n; i++)
            text &= record[i] == '\n' || record[i] == '\t' ||
                    (record[i] >= 32 && record[i] < 127);
        if (contains(record,"!system=DEVFS subsystem=CDEV type=CREATE cdev=md")) {
            check(text, "devctl host md event is a newline terminated text record");
            out("devctl RECORD "); out(record);
            found = 1;
        }
    }
    check(found, "devctl reads host md CREATE notification");
    close_fd(fd);
    return failures;
}
