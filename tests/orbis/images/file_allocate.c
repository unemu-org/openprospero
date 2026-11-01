/* S29.2: writable UFS tree in the Sony jail; raw Orbis syscalls. */
#include "freebsd_test.h"
#include <stdint.h>
#include <compat/sce/sce_file.h>
struct oldstat {
    unsigned char prefix[72];
    i64 size, blocks;
    unsigned char suffix[32];
};
_Static_assert(sizeof(struct oldstat) == 120, "Orbis stat ABI");
static struct { struct oldstat st; u64 guard; } statbuf;
static int length_is(i64 fd, i64 length)
{
    statbuf.guard = 0x123456789abcdef0UL;
    return success(S(189,fd,&statbuf.st,0)) && statbuf.st.size == length &&
        statbuf.guard == 0x123456789abcdef0UL;
}
int main(void)
{
    const char *path = "/user/.s29-allocate-test";
    i64 fd = S(5,path,0xa02,0600); /* O_CREAT|O_EXCL|O_RDWR */
    check(success(fd), "image allocation opens a new file in writable Sony user tree");
    if (failures) return 1;
    struct sce_file_allocate_args arg = {32768,0,0x80,-2}, saved = arg;
    check(S(54,fd,SCE_FILE_ALLOCATE,&arg) == 0 && !failed &&
        same(&arg,&saved,32) && length_is(fd,32768),
        "image allocation grows file and copies back unchanged 32 bytes");
    arg.length = 65536; saved = arg;
    check(S(54,fd,SCE_FILE_ALLOCATE,&arg) == 0 && !failed &&
        same(&arg,&saved,32) && length_is(fd,65536),
        "image allocation grows an existing image");
    arg.length = 4096;
    check(S(54,fd,SCE_FILE_ALLOCATE,&arg) == 0 && !failed && length_is(fd,65536),
        "image allocation smaller range does not truncate existing data");
    int ok = 1;
    for (unsigned i = 0; i < 6; i++) {
        arg = (struct sce_file_allocate_args){32768,0,0x80,-2};
        if (i == 0) arg.reserved = 1;
        if (i == 1) arg.flags = -1;
        if (i == 2) arg.sentinel2 = 0;
        if (i == 3) arg.length = 0;
        if (i == 4) arg.length = (u64)1 << 63;
        if (i == 5) arg.length = ~(u64)0;
        saved = arg;
        ok &= error(S(54,fd,SCE_FILE_ALLOCATE,&arg),22) &&
            same(&arg,&saved,32) && length_is(fd,65536);
    }
    check(ok, "image allocation EINVAL for unsupported fields and invalid lengths");
    arg = (struct sce_file_allocate_args){32768,0,0x80,-2};
    check(error(S(54,fd,SCE_FILE_ALLOCATE,1),14) &&
        error(S(54,-1,SCE_FILE_ALLOCATE,&arg),9),
        "image allocation rejects bad user pointer and descriptor");
    i64 ro = S(5,path,0,0);
    check(success(ro) && error(S(54,ro,SCE_FILE_ALLOCATE,&arg),9) && length_is(fd,65536),
        "image allocation requires writable file descriptor");
    close_fd(ro);
    i64 dev = S(5,"/dev/null",2,0);
    check(success(dev) && error(S(54,dev,SCE_FILE_ALLOCATE,&arg),19),
        "image allocation refuses a nonregular vnode with ENODEV");
    close_fd(dev);
    close_fd(fd);
    check(success(S(10,path,0,0)), "image allocation removes its fixture");
    return failures;
}
