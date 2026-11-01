/* Authored VM tests of the production device, not retail expected replies. */
#include "freebsd_test.h"
typedef __UINT8_TYPE__ uint8_t;
typedef __UINT16_TYPE__ uint16_t;
typedef __UINT32_TYPE__ uint32_t;
typedef __UINT64_TYPE__ uint64_t;
typedef __INT16_TYPE__ int16_t;
typedef __INT32_TYPE__ int32_t;
#include <compat/sce/sce_mbus.h>
#include <compat/sce/sce_hid.h>
struct kev { u64 ident; short filter; unsigned short flags; unsigned fflags; i64 data; u64 udata; };
struct action { void (*handler)(int, void *, void *); int flags; unsigned mask[4]; };
struct sony_context { unsigned mask[4]; unsigned char prefix[0x30]; u64 mc[26]; };
static struct sce_mbus_event blocked, untouched;
static int logical_record(int fd,unsigned status)
{
    struct sce_mbus_event event;
    return S(3,fd,&event,48)==48 && !failed && event.bus==0 &&
        event.status==status && event.device==SCE_HID_PAD_KEY &&
        event.selector==0 && event.usage==0;
}
static void interrupted(int sig, void *info, void *context)
{
    struct sony_context *uc=context;
    (void)info;
    check(sig==30 && uc->mc[7]==4 && (uc->mc[22]&1) && same(&blocked,&untouched,48),
          "Mbus empty blocking read EINTR preserves buffer");
    sys_exit(failures);
}
static int wait_record(int kq,int fd,unsigned status)
{
    struct kev event;
    struct fb_time deadline={5,0};
    struct { struct sce_mbus_event event; u64 guard; } buf;
    buf.guard=0xa5a5a5a5a5a5a5a5;
    int ok=C(363,kq,0,0,&event,1,&deadline)==1 && !failed;
    ok &= event.ident==(u64)fd && event.filter==-1 && event.data==48 && !(event.flags&0x4000);
    ok &= error(S(3,fd,1,48),14);
    ok &= S(3,fd,&buf,56)==48 && !failed && buf.guard==0xa5a5a5a5a5a5a5a5;
    ok &= buf.event.bus==1 && buf.event.status==status && buf.event.device==1 &&
          buf.event.selector==0 && buf.event.usage==1;
    for(unsigned i=0;i<24;i++) ok &= buf.event.reserved[i]==0;
    ok &= logical_record(fd,status);
    return ok;
}
int main(u64 *initial)
{
    i64 fd=S(5,"/dev/mbus",2,0);
    check(success(fd),"Mbus Sony O_RDWR open succeeds");
    if(failures) return 1;
    if(initial[0]>1) {
        struct action action={interrupted,0x40,{0,0,0,0}};
        check(success(S(416,30,&action,0)),"Mbus installs nonrestarting handler");
        out("mbus READ-WAIT\n");S(3,fd,&blocked,48);
        out("FAIL Mbus empty blocking read returned\n");return 1;
    }
    i64 second=S(5,"/dev/mbus",6,0),kq=S(362,0,0,0);
    check(success(second) && success(kq),"Mbus independent file and kqueue open");
    if(failures) return 1;
    struct kev change={(u64)fd,-1,1,0,0,0},event;
    check(success(C(363,kq,&change,1,0,0,0)),"Mbus EVFILT_READ registration succeeds");
    change.ident=1;change.filter=-19;change.data=16;
    check(success(C(363,kq,&change,1,0,0,0)),"Mbus separate registry filter registration succeeds");
    struct fb_time zero={0,0};
    check(C(363,kq,0,0,&event,1,&zero)==0 && !failed,"Mbus absent initial list is quiet");
    struct { int fd; short events,revents; } pollfd={(int)fd,5,0};
    check(S(209,&pollfd,1,0)==0 && !failed && !pollfd.revents,"Mbus empty poll has no read or write readiness");
    check(error(S(3,second,&blocked,48),35) && success(S(3,fd,&blocked,0)) &&
          error(S(3,fd,&blocked,47),22),"Mbus empty nonblocking zero and short reads");
    struct sce_mbus_info info={.device=1,.selector=0,.bus=1};
    check(error(S(54,fd,SCE_MBUS_INFO,&info),19),"Mbus absent device info ENODEV");
    out("mbus READY\n");
    check(wait_record(kq,fd,1),"Mbus attach wakes kqueue and copies one guarded record");
    check(S(3,second,&blocked,48)==48 && !failed && blocked.status==1 && logical_record(second,1),
          "Mbus another open retains its attach record");
    i64 late=S(5,"/dev/mbus",6,0);
    check(success(late) && S(3,late,&blocked,48)==48 && !failed && blocked.status==1 && logical_record(late,1),
          "Mbus late opener gets current attachment");
    close_fd(late);
    struct { u64 before; struct sce_mbus_info value; u64 after; } guarded;
    guarded.before=guarded.after=0xa5a5a5a5a5a5a5a5;guarded.value=info;
    check(success(S(54,fd,SCE_MBUS_INFO,&guarded.value)) && guarded.value.device==1 &&
          guarded.value.bus==1 && guarded.value.selector==0 && guarded.value.vendor==0x054c &&
          guarded.value.product==0x05c4 && guarded.before==guarded.after &&
          guarded.before==0xa5a5a5a5a5a5a5a5,"Mbus sourced info extent and virtual DS4 identity");
    i64 hid=S(5,"/dev/hid",0,0);
    struct sce_hid_pad_info hid_info;
    struct sce_hid_device_request query={SCE_HID_PAD_KEY,0xa5a5a5a5,(u64)&hid_info};
    check(success(hid) && success(S(54,hid,SCE_HID_DEVICE_INFO,&query)) &&
          hid_info.device_id==SCE_HID_PAD_KEY &&
          guarded.value.detail28==(unsigned)((hid_info.pair22<<8)|hid_info.pair23) &&
          guarded.value.detail28!=0,"Mbus parent and logical HID share the SysCore pairing bytes");
    check(error(S(54,fd,SCE_MBUS_INFO,1),14),"Mbus outer ioctl pointer fault");
    info.device=2;
    check(error(S(54,fd,SCE_MBUS_INFO,&info),19),"Mbus other device key refused");
    info.device=1;info.selector=1;
    check(error(S(54,fd,SCE_MBUS_INFO,&info),25),"Mbus unsourced info selector refused");
    info.selector=0;
    info.bus=0;info.device=SCE_HID_PAD_KEY;
    struct sce_mbus_info logical=info;
    check(error(S(54,fd,SCE_MBUS_INFO,&info),25) && same(&info,&logical,40),
          "Mbus logical info body remains unsourced with untouched input");
    info.bus=1;info.device=1;
    unsigned char property[272];
    for(unsigned i=0;i<sizeof(property);i++) property[i]=i;
    check(error(S(54,fd,SCE_MBUS_PROPERTY,property),25) &&
          error(S(54,fd,SCE_MBUS_SUSPEND,property),25) &&
          error(S(54,fd,SCE_MBUS_USB_POWER,property),25) &&
          error(S(54,fd,0x80288c01,&info),25),"Mbus property suspend power and command variant refused");
    check(error(S(4,fd,&blocked,48),25) && error(C(477,0,0x4000,1,1,fd,0),22),
          "Mbus unsupported write and mmap refused");
    check(C(363,kq,0,0,&event,1,&zero)==0 && !failed,"Mbus draining readiness does not spin");
    out("mbus ATTACHED\n");
    check(wait_record(kq,fd,0),"Mbus detach wakes original subscription");
    check(S(3,second,&blocked,48)==48 && !failed && blocked.status==0 && logical_record(second,0),
          "Mbus detach reaches independent reader");
    check(error(S(54,fd,SCE_MBUS_INFO,&info),19) &&
          error(S(3,second,&blocked,48),35),"Mbus detached query and drained queue stay absent");
    late=S(5,"/dev/mbus",6,0);
    check(success(late) && error(S(3,late,&blocked,48),35),"Mbus late absent opener has no fabricated record");
    close_fd(late);
    query.address=(u64)&hid_info;
    check(error(S(54,hid,SCE_HID_DEVICE_INFO,&query),19),"HID logical key is absent after detach");
    out("mbus DETACHED\n");
    check(wait_record(kq,fd,1),"Mbus reconnect publishes the complete parent and logical pair");
    struct sce_hid_pad_info reconnected;
    query.address=(u64)&reconnected;
    check(success(S(54,hid,SCE_HID_DEVICE_INFO,&query)) && same(&hid_info,&reconnected,64),
          "HID reconnect retains synthetic key identity and metadata");
    check(S(3,second,&blocked,48)==48 && !failed && blocked.status==1 && logical_record(second,1),
          "Mbus independent reader receives reconnect pair");
    out("mbus RECONNECTED\n");
    check(wait_record(kq,fd,0),"Mbus final detach drains both records");
    close_fd(hid);close_fd(second);close_fd(kq);
    check(success(S(90,fd,63,0)),"Mbus prepares surviving fd for native exec");
    close_fd(fd);
    if(failures) return 1;
    const char *argv[]={"mbus_native","inherited",0};
    S(59,"/root/orbis/mbus_native",argv,0);
    out("FAIL Mbus native exec returned\n");return 1;
}
