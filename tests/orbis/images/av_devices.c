/* Headless VM policy, not connected retail expected values. */
#include "freebsd_test.h"

struct kev { u64 ident; short filter; unsigned short flags; unsigned fflags; i64 data; u64 udata; };
struct action { void (*handler)(int, void *, void *); int flags; unsigned mask[4]; };
/* Native frame currently used by orbis_sendsig, as in metadbg.c. */
struct sony_context { unsigned mask[4]; unsigned char prefix[0x30]; u64 mc[26]; };
static unsigned char blocked[48], untouched[48];
#include "av_control_test.h"

static void interrupted(int sig, void *info, void *context)
{
    struct sony_context *uc = context;
    (void)info;
    check(sig == 30 && uc->mc[7] == 4 && (uc->mc[22] & 1) != 0 &&
          same(blocked, untouched, sizeof(blocked)),
          "AV blocked read interrupted with EINTR and unchanged buffer");
    sys_exit(failures);
}

int main(long *ap)
{
    if (ap[0]==4) {
        int fd=av_fd_number((const char *)ap[3]);
        check(fd>=0 && av_ready(fd,0),"AV inherited Sony exec keeps control state");
        close_fd(fd);
        return failures;
    }
    const char *paths[]={"/dev/hdmi","/dev/av_control","/dev/mbus_av"};
    for (unsigned node=0;node<3;node++) {
        for (unsigned mode=0;mode<3;mode++) {
            for (unsigned modifiers=0;modifiers<4;modifiers++) {
                unsigned flags=mode|(modifiers&1 ? 4 : 0)|(modifiers&2 ? 0x100000 : 0);
                i64 fd=S(5,paths[node],flags,0);
                check(success(fd),"AV accepts RDONLY WRONLY RDWR including NONBLOCK CLOEXEC");
                close_fd(fd);
            }
        }
        check(error(S(5,paths[node],3,0),22),"AV invalid access mode gives EINVAL");
        check(error(S(5,paths[node],0x20002,0),20),"AV O_DIRECTORY gives ENOTDIR");
    }
    i64 hdmi = S(5,"/dev/hdmi",0x100002,0);
    i64 control = S(5,"/dev/av_control",0x100002,0);
    i64 bus = S(5,"/dev/mbus_av",0x100000,0);
    i64 second = S(5,"/dev/mbus_av",0x100004,0);
    check(hdmi >= 0 && control >= 0 && bus >= 0 && success(second),
          "AV three devices open and independent mbus opener succeeds");
    if (failures) return 1;
    unsigned char a[3] = {0xa5,0xa5,0xa5}, b[3] = {0xa5,0xa5,0xa5};
    u64 pair[2] = {(u64)(a+1),(u64)(b+1)}, ptr = (u64)(a+1);
    int ok = success(S(54,hdmi,0xc0108d10,pair));
    ok &= a[1] == 1 && b[1] == 2 && a[0] == 0xa5 && a[2] == 0xa5 && b[0] == 0xa5 && b[2] == 0xa5;
    ok &= pair[0] == (u64)(a+1) && pair[1] == (u64)(b+1);
    check(ok, "AV topology is measured 1 2 with pointer values and guards preserved");
    check(success(S(54,hdmi,0xc0088d0c,&ptr)) && a[1] == 0 && a[0] == 0xa5 && a[2] == 0xa5,
          "AV headless state is zero and writes exactly one byte");
    pair[0] = ~0UL;
    unsigned char before=b[1];
    i64 edid=S(54,hdmi,0xc0108d1b,pair);
    check(failed && edid == (i64)(int)0x80370009U && b[1] == before &&
          b[0] == 0xa5 && b[2] == 0xa5 && pair[0] == ~0UL && pair[1] == (u64)(b+1),
          "AV unplugged EDID sets carry and sign extends Sony error without writes");
    pair[0]=(u64)(a+1);
    check(success(S(54,hdmi,0xc0108d1a,pair)) && a[1] == 0xff && b[1] == 0x1b,
          "AV DP state matches measured connected and unplugged bytes");
    ptr = 1;
    check(error(S(54,hdmi,0xc0088d0c,&ptr),14), "AV invalid output pointer gives EFAULT");
    unsigned arg = 0xa5a5a5a5;
    ok = error(S(54,hdmi,0x40088d0c,&arg),25) && arg == 0xa5a5a5a5;
    ok &= error(S(54,hdmi,0x40108d1a,pair),25);
    ok &= success(S(54,control,0x20009a12,0));
    ok &= error(S(54,bus,0x4004ff01,&arg),25);
    check(ok, "AV HDMI wrong direction unknown ioctls refused and MPCT succeeds");
    check(error(S(3,hdmi,a,1),19) && error(S(4,control,a,1),19),
          "AV control nodes have no data stream");
    check(error(C(477,0,0x4000,1,1,hdmi,0),22), "AV refuses device mappings");
    av_control_checks(control);
    i64 queue = S(362,0,0,0);
    struct kev change = {(u64)bus,-1,1,0,0,0}, event;
    struct fb_time zero = {0,0};
    check(success(queue) && success(C(363,queue,&change,1,0,0,0)),
          "AV mbus accepts EVFILT_READ registration");
    check(C(363,queue,0,0,&event,1,&zero) == 1 && !failed && event.ident == (u64)bus &&
          event.filter == -1 && event.data == 48 && !(event.flags & 0x4000),
          "AV mbus kqueue reports one complete disconnected snapshot");
    struct { int fd; short events, revents; } pollfd = {(int)bus,5,0};
    check(S(209,&pollfd,1,0) == 1 && !failed && pollfd.revents == 1,
          "AV mbus poll reports only readable before draining");
    unsigned char bytes[64];
    for (unsigned i = 0; i < sizeof(bytes); i++) bytes[i] = 0xa5;
    ok = S(3,bus,bytes,0) == 0 && !failed;
    ok &= error(S(3,bus,bytes,47),22);
    ok &= error(S(3,bus,1,48),14);
    check(ok, "AV zero short and faulting reads preserve the snapshot");
    ok = S(3,bus,bytes,64) == 48 && !failed;
    ok &= *(unsigned *)bytes == 9;
    for (unsigned i = 4; i < 48; i++) ok &= bytes[i] == 0;
    for (unsigned i = 48; i < 64; i++) ok &= bytes[i] == 0xa5;
    check(ok, "AV mbus returns system 9 disconnected with no trailing writes");
    check(C(363,queue,0,0,&event,1,&zero) == 0 && !failed,
          "AV mbus kqueue is no longer ready after draining");
    pollfd.revents = 0;
    check(S(209,&pollfd,1,0) == 0 && !failed && pollfd.revents == 0,
          "AV empty mbus poll reports no events");
    check(S(3,second,bytes,48) == 48 && !failed && error(S(3,second,bytes,48),35),
          "AV second opener owns one snapshot then gets EAGAIN");
    i64 flags = S(92,bus,3,0);
    check(success(flags) && success(S(92,bus,4,flags|4)) &&
          error(S(3,bus,bytes,48),35) && success(S(92,bus,4,flags)),
          "AV mbus F_SETFL toggles nonblocking without synthesizing data");
    av_event_checks(control,bus);
    av_lifetime_checks(control);
    close_fd(queue); close_fd(second); close_fd(control); close_fd(hdmi);
    for (unsigned i = 0; i < sizeof(blocked); i++) blocked[i] = untouched[i] = 0xa5;
    struct action sa = {interrupted,0x40,{0,0,0,0}};
    check(success(S(416,30,&sa,0)), "AV installs nonrestarting signal handler");
    if (failures) return 1;
    out("av_devices READY\n");
    S(3,bus,blocked,sizeof(blocked));
    out("FAIL AV empty blocking read returned early\n");
    close_fd(bus);
    return 1;
}
