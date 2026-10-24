/* READ 11.00 transport; development expiry only, no activation/license API. */
#include "freebsd_test.h"
#include <compat/sce/sce_devact.h>

/* Independent C rendering of ShellCore +0xb28870. This isn't a retail run. */
static int is_expired2(const char *path)
{
    unsigned reply[4]={0,0,0,0x800f0625};
    i64 fd=S(5,"/dev/devact",2,0);
    int queried=0;
    if (success(fd)) {
        i64 ret=S(54,fd,SCE_DEVACT_NOT_EXPIRED,reply);
        queried=!failed && ret==0 && reply[3]==0;
        close_fd(fd);
    }
    if (queried && (!path || reply[0])) return 0;
    if (!path) return 0;
    fd=S(5,path,0,0);
    if (!success(fd)) return 0;
    unsigned header[4];
    i64 len=S(3,fd,header,16);
    int full=!failed && len==16;
    close_fd(fd);
    if (!full) return 0;
    if (header[0]==0x464c457f) return 1;
    if (header[0]!=0x1d3d154f) return 0;
    unsigned type=(header[2]>>8)&15;
    return type==1 || type==4;
}
int main(void)
{
    i64 fd=S(5,"/dev/devact",2,0);
    check(success(fd), "DEVACT Sony RDWR open succeeds");
    if (failures) return 1;
    struct { unsigned before,words[4],after; } b={0x12345678,{~0U,~0U,~0U,~0U},0x87654321};
    i64 ret=S(54,fd,SCE_DEVACT_NOT_EXPIRED,b.words);
    const unsigned expected[4]={0x00000001U,0,0,0};
    check(!failed && ret==0 && same(b.words,expected,16) &&
        b.before==0x12345678 && b.after==0x87654321,
        "DEVACT measured predicate and status with zero unused words occupy exactly 16 bytes");
    check(is_expired2("/system_ex/app/NPXS20001/eboot.bin")==0 &&
        is_expired2("/system/app/NPXS20002/eboot.bin")==0 && is_expired2(0)==0,
        "DEVACT READ ShellCore predicate returns not expired for system paths");
    /* Path is not transmitted: the global predicate also short-circuits here. */
    check(is_expired2("/root/orbis/devact")==0,
        "DEVACT global expiry predicate does not mistake decrypted ELF for expired");
    check(error(S(54,fd,SCE_DEVACT_NOT_EXPIRED,1),14), "DEVACT bad output returns EFAULT");
    const u64 unsupported[]={0xc0105310,0xc00c530d,0xc00c530b,0xc00c530c,
        0xc0105303,0x80105303,0x400c5303,0x40105304,0x8004667e,0x8004667d};
    int ok=1;
    for (unsigned i=0;i<sizeof(unsupported)/sizeof(unsupported[0]);i++)
        ok &= error(S(54,fd,unsupported[i],b.words),25) && same(b.words,expected,16);
    check(ok, "DEVACT controls other getters and altered commands refuse without output");
    for (unsigned i=0;i<4096;i++) ok &= error(S(54,fd,0x20005000+i,0),25);
    ret=S(54,fd,SCE_DEVACT_NOT_EXPIRED,b.words);
    check(ok && !failed && ret==0 && same(b.words,expected,16),
        "DEVACT refusal storm leaves query stateless");
    check(error(S(3,fd,b.words,16),19) && error(S(4,fd,b.words,16),25) &&
        same(b.words,expected,16), "DEVACT stream read and write refuse");
    check(error(C(477,0,0x4000,1,1,fd,0),22), "DEVACT mmap refuses");
    close_fd(fd);
    return failures;
}
