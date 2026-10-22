/* Same syscall numbers retain stable/15 behavior, in prison0 and the Sony jail. */
#include "freebsd_test.h"
struct sigact { u64 handler; int flags; unsigned int mask[4]; };
int main(long *ap) {
    (void)ap;
    struct sigact sa={1,0,{0,0,0,0}};
    check(success(S(416,12,&sa,0)), "native budget probes ignore SIGSYS");
    for(int nr=609;nr<=610;nr++)
        if(!error(S(nr,0,0,0),ENOSYS)) failures=1;
    check(error(S(650,0,0,0),ENOSYS) && !failures,
          "native 609 610 650 remain absent");
    check(error(C(568,-1,"absent",-1,-1,0,0),EINVAL),
          "native 568 remains funlinkat");
    check(error(C(569,-1,0,-1,0,1,0),9), "native 569 remains copy_file_range");
    char buf[64]; u64 n=sizeof(buf);
    check(success(C(570,"kern.ostype",11,buf,&n,0,0)) && n==8 &&
          same(buf,"FreeBSD",8), "native 570 remains sysctlbyname");
    check(error(C(571,2,0,0,0,0,0),14), "native 571 remains shm_open2");
    return failures;
}
