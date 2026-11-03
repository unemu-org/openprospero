#include "freebsd_test.h"
int main(long *ap) {
    (void)same;(void)success;(void)close_fd;
    const char *nodes[]={"/dev/gc","/dev/gbase","/dev/dce"};
    for(unsigned i=0;i<3;i++) check(error(S(5,nodes[i],2,0),1),"gc_boot native open refused");
    if(ap[0]>1) {
        unsigned char data[64]={0};
        check(error(S(54,3,0xc0048116,data),1),"gc_boot native inherited SubmitDone refused");
        u64 cmds[]={0xc0048113,0xc0304510,0xc0308203};
        for(unsigned i=0;i<3;i++) check(error(S(54,3+i,cmds[i],data),1),"gc_boot native inherited ioctl refused");
        for(unsigned i=0;i<3;i++) check(error(C(477,0,0x4000,1,1,3+i,0),1),"gc_boot native inherited mmap refused");
    }
    return failures;
}
