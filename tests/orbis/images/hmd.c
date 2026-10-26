/* Owned HMD descriptors/maps only; no runtime or real headset needed. */
#include "freebsd_test.h"
static int status(const unsigned char *p)
{
    const unsigned int *words=(const unsigned int *)p;
    for(unsigned i=0;i<0x4000/4;i++)
        if(words[i] != (i==0x17c/4 ? 1u : i==0x19c/4 ? 0xffffu : 0u)) return 0;
    return 1;
}
int main(void)
{
    const char names[4][16]={"/dev/hmd_cmd","/dev/hmd_snsr","/dev/hmd_3da","/dev/hmd_dist"};
    i64 fds[4],second;
    int ok=1;
    for(unsigned i=0;i<4;i++) {fds[i]=S(5,names[i],2,0);ok &= success(fds[i]);}
    second=S(5,names[0],2,0);ok &= success(second);close_fd(second);
    check(ok,"hmd all RDWR nodes and non-exclusive cmd open succeed");
    if(failures) return 1;
    unsigned char buf[16],before[16];for(unsigned i=0;i<16;i++)buf[i]=before[i]=0xa5;
    for(unsigned i=0;i<4;i++) {
        ok &= error(S(54,fds[i],0xc010a0ff,buf),25) && same(buf,before,16);
        ok &= error(S(3,fds[i],buf,1),19) && error(S(4,fds[i],buf,1),19);
    }
    check(ok,"hmd refuses unknown ioctl and streams without changing bytes");
    for(unsigned i=0;i<3;i++) ok &= error(C(477,0,0x4000,1,1,fds[i],0),22);
    ok &= error(C(477,0,0x4000,1,2,fds[3],0),22);
    ok &= error(C(477,0,0x4000,1,1,fds[3],0x4000),22);
    ok &= error(C(477,0,0x8000,1,1,fds[3],0),22);
    ok &= error(C(477,0,1,1,1,fds[3],0),22);
    check(ok,"hmd only dist exact shared status page is admitted");
    ok=error(C(477,0,0x4000,3,1,fds[3],0),13) && error(C(477,0,0x4000,5,1,fds[3],0),13);
    i64 a=C(477,0,0x4000,1,1,fds[3],0);
    ok &= success(a);
    second=S(5,names[3],2,0);
    i64 b=C(477,0,0x4000,1,1,second,0);
    ok &= success(b);close_fd(second);
    check(ok,"hmd read-only status maps from independent opens succeed");
    if(!ok) return 1;
    check(status((void *)a) && status((void *)b),"hmd measured disconnected status and assumed redacted zero words");
    check(error(S(74,a,0x4000,3),13) && error(S(74,b,0x4000,5),13),
          "hmd mprotect cannot add write or execute");
    for(unsigned i=4;i>0;i--)close_fd(fds[i-1]);
    check(status((void *)a) && status((void *)b),"hmd status mappings survive all descriptor closes");
    S(73,a,0x4000,0);S(73,b,0x4000,0);
    return failures;
}
