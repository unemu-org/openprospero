/* S29.4: raw Orbis create/preallocate/format; no original image bytes. */
#include "freebsd_test.h"
#include <stdint.h>
#include <compat/sce/sce_file.h>
#include <compat/sce/sce_pfsctl.h>

static unsigned char header[0x5a0];
int main(void)
{
    const char *path="/user/.s29-mkfs-image";
    const u64 length=96*32768+32*1024*1024; /* 36,700,160 bytes */
    i64 file=S(5,path,0xa02,0600); /* O_CREAT|O_EXCL|O_RDWR */
    check(success(file), "mkfs creates image in Sony jail");
    if(failures)return 1;
    struct sce_file_allocate_args alloc={length,0,0x80,-2};
    check(success(S(54,file,SCE_FILE_ALLOCATE,&alloc)), "mkfs preallocates through 0xc02066a1");
    close_fd(file);
    if(failures)return 1;
    i64 ctl=S(5,"/dev/pfsctldev",0,0);
    check(success(ctl), "mkfs Orbis opens control O_RDONLY");
    if(failures)return 1;
    check(error(S(54,ctl,0x80789110,header),25), "mkfs unknown ioctl ENOTTY");
    struct sce_pfs_format a={.length=length,.field400=0x400,.blocksize=0x8000,
        .one3c=1,.three40=3,.one44=1,.options={1,0,1,1,1,0,0,0},.path=(u64)path};
    a.rounded=1;
    check(error(S(54,ctl,SCE_PFS_FORMAT,&a),22), "mkfs rejects non-ShellCore rounded argument");
    a.rounded=0;a.length-=32768;
    check(error(S(54,ctl,SCE_PFS_FORMAT,&a),22), "mkfs rejects image length mismatch");
    a.length=length;
    check(success(S(54,ctl,SCE_PFS_FORMAT,&a)), "mkfs formats full UFS2 image");
    close_fd(ctl);
    file=S(5,path,0,0);
    int ok=success(file) && S(3,file,header,sizeof(header))==sizeof(header) && !failed;
    close_fd(file);
    check(ok && same(header+0x20,&a.blocksize,4) && *(u64 *)(header+0x38)==length/32768,
        "mkfs header fields give full image length");
    for(unsigned i=0;i<sizeof(header);i++)
        if(!(i>=0x20&&i<0x24)&&!(i>=0x38&&i<0x40))ok&=header[i]==0;
    check(ok, "mkfs other header bytes zero");
    return failures;
}
