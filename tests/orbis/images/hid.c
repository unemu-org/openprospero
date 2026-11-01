/* Headless policy tests, not retail measurements. READ SysCore focus call. */
#include "freebsd_test.h"
typedef __UINT8_TYPE__ uint8_t;
typedef __UINT16_TYPE__ uint16_t;
typedef __INT16_TYPE__ int16_t;
typedef __UINT32_TYPE__ uint32_t;
typedef __UINT64_TYPE__ uint64_t;
typedef __INT32_TYPE__ int32_t;
#include <compat/sce/sce_hid.h>
struct action { void (*handler)(int, void *, void *); int flags; unsigned mask[4]; };
/* READ Sony mcontext prefix; this read-interruption fixture exits in its
 * handler. signal_frame.c separately covers returning handlers. */
struct sony_context { unsigned mask[4]; unsigned char prefix[0x30]; u64 mc[26]; };
static unsigned char blocked[32], unchanged[32];
static void interrupted(int sig, void *info, void *context)
{
    struct sony_context *uc=context;
    (void)info;
    check(sig==30 && uc->mc[7]==4 && (uc->mc[22]&1) &&
        same(blocked,unchanged,sizeof(blocked)), "HID blocked read EINTR without input");
    sys_exit(failures);
}
int main(void)
{
    i64 fd=S(5,"/dev/hid",0,0);
    check(success(fd), "HID Sony O_RDONLY initialization succeeds");
    if(failures) return 1;
    struct sce_hid_focus f={1,{1079,0,0,0}};
    struct sce_hid_focus_request r={3,0xa5a5a5a5,(u64)&f,1,{0xa5}};
    struct sce_hid_focus_request original=r;
    check(error(S(54,fd,SCE_HID_FOCUS,&r),1) && same(&r,&original,sizeof(r)), "HID title cannot replace system application focus");
    int ok=1;
    for(unsigned app=0;app<2;app++) for(unsigned sel=0;sel<4;sel++) {
        if(sel==2) continue;
        r.selector=sel;r.application=app;
        f.count=4;for(unsigned i=0;i<4;i++) f.pids[i]=100+i;
        ok &= error(S(54,fd,SCE_HID_FOCUS,&r),1);
        f.count=0;ok &= error(S(54,fd,SCE_HID_FOCUS,&r),1);
    }
    check(ok,"HID title cannot set or clear process and application ownership");
    struct sce_hid_privilege_request privilege={3,1};
    check(error(S(54,fd,SCE_HID_PRIVILEGE,&privilege),1),"HID title cannot grant process privilege");
    privilege.level=256;
    check(error(S(54,fd,SCE_HID_PRIVILEGE,&privilege),22),"HID unknown privilege level refused");
    u64 elapsed=0xa5a5a5a5a5a5a5a5;
    struct sce_hid_idle_request idle={(u64)&elapsed,3,0xa5a5a5a5};
    check(error(S(54,fd,SCE_HID_IDLE,&idle),19) && elapsed==0xa5a5a5a5a5a5a5a5,
        "HID idle no-pad ENODEV leaves output untouched");
    idle.selector=2;
    check(error(S(54,fd,SCE_HID_IDLE,&idle),22),"HID unsupported idle selector refused");
    r.selector=3;r.application=1;f.count=5;
    check(error(S(54,fd,SCE_HID_FOCUS,&r),22),"HID oversized count refused");
    f.count=1;f.pids[0]=-1;
    check(error(S(54,fd,SCE_HID_FOCUS,&r),22),"HID invalid owner refused");
    r.address=1;
    check(error(S(54,fd,SCE_HID_FOCUS,&r),14) && error(S(54,fd,SCE_HID_FOCUS,1),14),
        "HID nested and outer bad pointers return EFAULT");
    r.address=(u64)&f;r.selector=2;
    check(error(S(54,fd,SCE_HID_FOCUS,&r),22),"HID unknown selector refused");
    unsigned char output[64];for(unsigned i=0;i<64;i++) output[i]=0xa5;
    struct { unsigned id,pad; u64 address; } q={0,0,(u64)output};
    const u64 queries[]={SCE_HID_DEVICE_INFO,SCE_HID_BATTERY,SCE_HID_SPARK,SCE_HID_NAME};
    ok=1;
    for(unsigned i=0;i<4;i++) ok &= error(S(54,fd,queries[i],&q),19);
    for(unsigned i=0;i<64;i++) ok &= output[i]==0xa5;
    check(ok,"HID no physical devices and no invented query output");
    q.pad=1;
    check(error(S(54,fd,SCE_HID_BATTERY,&q),1),"HID measured title battery key zero refusal");
    ok=1;
    const u64 refused[]={0xc0184808,0x80104808,0x80184809,0x80044805,0x8008480a};
    for(unsigned i=0;i<5;i++) ok &= error(S(54,fd,refused[i],&r),25);
    for(unsigned i=0;i<4096;i++) ok &= error(S(54,fd,0x20004000+i,0),25);
    check(ok,"HID unknown hardware controls and command variants refuse");
    int nb=1;check(success(S(54,fd,0x8004667e,&nb)),"HID nonblocking flag accepted");
    check(error(S(3,fd,output,64),35),"HID empty nonblocking read EAGAIN");
    check(success(S(3,fd,output,0)),"HID zero byte read succeeds");
    struct { int fd; short events,revents; } p={(int)fd,5,0};
    check(S(209,&p,1,10)==0 && !failed && !p.revents,"HID poll has no readiness");
    check(error(C(477,0,0x4000,1,1,fd,0),22),"HID mmap refuses");
    i64 fd2=S(5,"/dev/hid",0,0);close_fd(fd);
    r.selector=3;r.application=1;f.count=1;f.pids[0]=1079;
    check(success(fd2) && error(S(54,fd2,SCE_HID_FOCUS,&r),1),"HID reopen retains focus authorization");
    close_fd(fd2);
    fd=S(5,"/dev/hid",0,0);
    check(success(fd),"HID blocking reader opens");
    for(unsigned i=0;i<sizeof(blocked);i++) blocked[i]=unchanged[i]=0xa5;
    struct action sa={interrupted,0x40,{0,0,0,0}};
    check(success(S(416,30,&sa,0)),"HID installs nonrestarting signal handler");
    if(failures) return 1;
    out("hid READY\n");S(3,fd,blocked,sizeof(blocked));
    out("FAIL HID blocking read returned before signal\n");return 1;
}
