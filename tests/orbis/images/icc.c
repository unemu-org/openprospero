/* READ layouts; MEASURED replies; ASSUMED: fresh console history. t2-icc.md. */
#include "freebsd_test.h"
#include <compat/sce/sce_icc.h>

static const char *const paths[] = {"/dev/icc_power", "/dev/icc_configuration",
    "/dev/icc_device_power", "/dev/icc_indicator"};
static void query(i64 fd, u64 cmd, unsigned size, unsigned selector,
    const unsigned char *expected)
{
    unsigned char b[258];
    for (unsigned i=0; i<sizeof(b); i++) b[i]=0xa5;
    b[1]=selector;
    i64 ret=S(54,fd,cmd,b+1);
    int ok=!failed && ret==0 && b[0]==0xa5 && b[size+1]==0xa5;
    for (unsigned i=0; i<size; i++) ok &= b[i+1] == expected[i];
    if (cmd==SCE_ICC_POWER_BOOT_COUNTS || cmd==SCE_ICC_POWER_OPERATING_TIME)
        check(ok, "ICC counts and time echo selector with zero history (ASSUMED: fresh console)");
    else
        check(ok, "ICC query returns exact retail bytes with guards intact (MEASURED)");
    check(error(S(54,fd,cmd,1),14), "ICC query bad pointer returns EFAULT");
}
static void sysctls(void)
{
    const int lookup[2]={0,3};
    const char *names[]={"machdep.aeolia.alert.thermal0", "machdep.aeolia.alert.thermal1",
        "machdep.aeolia.alert.thermal2", "machdep.icc.err_log"};
    for (unsigned i=0;i<4;i++) {
        struct { unsigned before; int mib[24]; unsigned after; } oid={0};
        oid.before=0x12345678;oid.after=0x87654321;
        u64 len=sizeof(oid.mib), n=0;
        while (names[i][n]) n++;
        i64 ret=C(202,lookup,2,oid.mib,&len,names[i],n);
        check(!failed && ret==0 && len==(i==3 ? 8U : 16U) &&
            oid.before==0x12345678 && oid.after==0x87654321,
            "ICC sysctl name resolves to expected wrapper MIB width");
        if (failed || len>sizeof(oid.mib) || len==0) continue;
        unsigned count=len/4, width=i==3 ? 0x404 : 4;
        struct { unsigned before; unsigned char data[0x404]; unsigned after; } b;
        b.before=0x12345678;b.after=0x87654321;
        for (unsigned j=0;j<sizeof(b.data);j++) b.data[j]=0xa5;
        len=width;
        ret=C(202,oid.mib,count,b.data,&len,0,0);
        int ok=!failed && ret==0 && len==width && b.before==0x12345678 && b.after==0x87654321;
        for (unsigned j=0;j<width;j++) ok &= b.data[j]==(i<3 && j==0 ? 1 : 0);
        if (width<sizeof(b.data)) ok &= b.data[width]==0xa5;
        if (i<3) check(ok, "ICC sysctl returns no thermal alert (MEASURED)");
        else check(ok, "ICC sysctl returns empty error log (ASSUMED: fresh console)");
        len=0;ret=C(202,oid.mib,count,0,&len,0,0);
        check(!failed && ret==0 && len==width, "ICC sysctl size query reports full width");
        len=1;b.data[0]=b.data[1]=0xa5;
        check(error(C(202,oid.mib,count,b.data,&len,0,0),12) &&
            len==1 && b.data[0]==(i<3 ? 1 : 0) && b.data[1]==0xa5,
            "ICC short sysctl copies one byte and returns ENOMEM");
        len=width;
        check(error(C(202,oid.mib,count,1,&len,0,0),14), "ICC sysctl bad output returns EFAULT");
        unsigned value=1;len=width;
        check(error(C(202,oid.mib,count,0,&len,&value,4),1), "ICC sysctl write returns EPERM");
        if (i<3) {
            ok=1;
            for (unsigned repeat=0;repeat<3000;repeat++) {
                unsigned value=~0U;len=4;
                ret=C(202,oid.mib,4,&value,&len,0,0);
                ok &= !failed && ret==0 && len==4 && value==1;
            }
            check(ok, "ICC thermal repeated polling stays cool and successful");
        }
    }
}
int main(void)
{
    const unsigned char cause[9]={0,0,2,0,0,0,1,0,0};
    const unsigned char boot[256]={[1]=1}, zero=0, usb=1;
    unsigned char history[16]={0};
    for (unsigned kind=0;kind<4;kind++) {
        i64 fd=S(5,paths[kind],0x10002,0);
        check(success(fd), "ICC Sony RDWR CLOEXEC open succeeds");
        if (failed) continue;
        if (kind==0) {
            query(fd,SCE_ICC_POWER_CAUSE,9,0,cause);
            query(fd,SCE_ICC_POWER_SHUTDOWN_CAUSE,1,0,&zero);
            query(fd,SCE_ICC_POWER_BOOT_MESSAGE,256,0,boot);
            for (unsigned selector=0;selector<3;selector++) {
                history[0]=selector;
                query(fd,SCE_ICC_POWER_BOOT_COUNTS,12,selector,history);
                query(fd,SCE_ICC_POWER_OPERATING_TIME,16,selector,history);
            }
        } else if (kind==1) {
            struct { unsigned char before, value, selector, after; } b={0x12,0xff,1,0x34};
            i64 ret=S(54,fd,SCE_ICC_CONFIGURATION_CPU_INFO,&b.value);
            check(!failed && ret==0 && b.value==0 && b.selector==1 && b.before==0x12 && b.after==0x34,
                "ICC configuration selector one returns retail bytes (MEASURED)");
            b.selector=0;b.value=0xff;ret=S(54,fd,SCE_ICC_CONFIGURATION_CPU_INFO,&b.value);
            check(!failed && ret==0 && b.value==1 && !b.selector && b.before==0x12 && b.after==0x34,
                "ICC configuration selector zero returns retail bytes (MEASURED)");
            b.selector=2;b.value=0xa5;
            check(error(S(54,fd,SCE_ICC_CONFIGURATION_CPU_INFO,&b.value),25) &&
                b.value==0xa5 && b.selector==2 && b.before==0x12 && b.after==0x34,
                "ICC unmeasured configuration selector refused without changes");
            check(error(S(54,fd,SCE_ICC_CONFIGURATION_CPU_INFO,1),14),
                "ICC configuration bad pointer returns EFAULT");
        } else if (kind==2) query(fd,SCE_ICC_DEVICE_USB_STATE,1,0,&usb);
        /* Setters include INOUT and VOID commands: no direction-based success. */
        const u64 controls[]={0xc0019901,0x80029204,0x80019206,0x80019208,
            0x80019c03,0x80019c07,0x80019501,0x20009506,0x20009507,
            0x20009508,0x20009509,0x2000950a,0x20009908,0x80019909,0x2000990a};
        unsigned char b[256],saved[256];
        for (unsigned i=0;i<sizeof(b);i++) b[i]=saved[i]=0xa5;
        int ok=1;
        for (unsigned i=0;i<sizeof(controls)/sizeof(controls[0]);i++)
            ok &= error(S(54,fd,controls[i],b),25) && same(b,saved,sizeof(b));
        check(ok,"ICC all hardware controls return ENOTTY without changing output");
        const u64 unsupported[]={0xc0089902,0x40099902,0x80099902,0xc0029204,
            0x40019c08,0x40019207,0x8004667e,0x8004667d,0x200099ff};
        ok=1;
        for (unsigned i=0;i<sizeof(unsupported)/sizeof(unsupported[0]);i++)
            ok &= error(S(54,fd,unsupported[i],b),25) && same(b,saved,sizeof(b));
        check(ok,"ICC unsupported width direction and flag commands return ENOTTY");
        if (kind!=0) check(error(S(54,fd,SCE_ICC_POWER_CAUSE,b),25),
            "ICC query on wrong device returns ENOTTY");
        check(error(S(3,fd,b,4),19) && error(S(4,fd,b,4),25) && same(b,saved,sizeof(b)),
            "ICC read and write refused without data changes");
        check(error(C(477,0,0x4000,1,1,fd,0),22), "ICC mmap refused");
        if (kind==0) {
            ok=1;
            for (unsigned i=0;i<4096;i++) ok &= error(S(54,fd,0x20005000+i,0),25);
            check(ok,"ICC many unknown commands remain refused");
            query(fd,SCE_ICC_POWER_CAUSE,9,0,cause);
        }
        close_fd(fd);
    }
    sysctls();
    return failures;
}
