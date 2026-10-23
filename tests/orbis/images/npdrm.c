/* Empty interface policy; no license/activation/crypto operations. */
#include "freebsd_test.h"

int main(void)
{
    i64 fd = S(5,"/dev/npdrm",2,0);
    check(success(fd), "NPDRM Sony RDWR open succeeds");
    if (failures) return 1;
    struct { unsigned before, result, after; } arg = {0x12345678,~0U,0x87654321};
    i64 ret = S(54,fd,0xc0044e05,&arg.result);
    check(!failed && ret == 0 && arg.result == 0 &&
          arg.before == 0x12345678 && arg.after == 0x87654321,
          "NPDRM query returns zero transport and four zero bytes only");
    arg.result = 0x800f0a13;
    ret = S(54,fd,0xc0044e05,&arg.result);
    check(!failed && ret == 0 && arg.result == 0,
          "NPDRM query ignores input status and remains empty");
    check(error(S(54,fd,0xc0044e05,1),14),
          "NPDRM query bad user pointer gives EFAULT");
    const u64 unknown[] = {0xc0044e06,0xc00c4e0f,0xc0144e10,
                           0x40044e05,0x80044e05,0xc0084e05,
                           0x8004667e,0x8004667d,0x20004e7f};
    unsigned words[5] = {1,2,3,4,5}, saved[5] = {1,2,3,4,5};
    int ok = 1;
    for (unsigned i = 0; i < sizeof(unknown)/sizeof(unknown[0]); i++) {
        for (unsigned repeat = 0; repeat < 2; repeat++)
            ok &= error(S(54,fd,unknown[i],words),25) && same(words,saved,sizeof(words));
    }
    check(ok, "NPDRM unsupported driver commands and flag enables return ENOTTY without output");
    /* kern_ioctl skips the driver when the requested flag is already clear. */
    int clear = 0;
    i64 flags = S(92,fd,3,0); /* F_GETFL */
    ret = S(54,fd,0x8004667e,&clear); /* FIONBIO */
    ok = !failed && ret == 0;
    ret = S(54,fd,0x8004667d,&clear); /* FIOASYNC */
    ok &= !failed && ret == 0;
    ret = S(92,fd,3,0);
    check(ok && !failed && ret == flags,
          "NPDRM generic zero FIONBIO and FIOASYNC succeed with flags unchanged");
    ret = S(54,fd,0x20006601,0); /* FIOCLEX */
    ok = !failed && ret == 0;
    ret = S(92,fd,1,0); /* F_GETFD */
    ok &= !failed && ret == 1;
    ret = S(54,fd,0x20006602,0); /* FIONCLEX */
    ok &= !failed && ret == 0;
    ret = S(92,fd,1,0);
    check(ok && !failed && ret == 0,
          "NPDRM generic FIOCLEX and FIONCLEX set and clear close-on-exec");
    int dtype = -1;
    ret = S(54,fd,0x4004667a,&dtype); /* FIODTYPE: D_OTHER */
    check(!failed && ret == 0 && dtype == 0,
          "NPDRM devfs FIODTYPE returns D_OTHER");
    char name[8] = {0};
    struct { int len; char *buf; } dgname = {sizeof(name),name};
    ret = S(54,fd,0x80106678,&dgname); /* FIODGNAME */
    check(!failed && ret == 0 && same(name,"npdrm",6),
          "NPDRM devfs FIODGNAME returns device name");
    dgname.len = 5;
    ok = error(S(54,fd,0x80106678,&dgname),22);
    dgname.len = sizeof(name); dgname.buf = (char *)1;
    check(ok && error(S(54,fd,0x80106678,&dgname),14),
          "NPDRM devfs FIODGNAME validates length and destination");
    ok = 1;
    for (unsigned i = 0; i < 4096; i++)
        ok &= error(S(54,fd,0x20005000+i,0),25);
    arg.result = ~0U;
    ret = S(54,fd,0xc0044e05,&arg.result);
    check(ok && !failed && ret == 0 && arg.result == 0,
          "NPDRM many distinct unsupported commands preserve the empty query");
    check(error(S(3,fd,words,4),19) && same(words,saved,sizeof(words)) &&
          error(S(4,fd,words,4),19), "NPDRM refuses read and write");
    check(error(C(477,0,0x4000,1,1,fd,0),22), "NPDRM refuses mmap");
    close_fd(fd);
    return failures;
}
