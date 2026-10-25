#include "freebsd_test.h"
int main(long *ap) {
    (void)same;(void)success;(void)close_fd;
    check(error(S(5,"/dev/uvd",2,0),1) && error(S(5,"/dev/vce",2,0),1),"codec_boot native opens refused");
    int pair[2];unsigned peer=0xa5;
    check(success(C(135,1,1,0,pair,0,0)) &&
          error(S(54,pair[0],0x40049303,&peer),45) && peer==0xa5,
          "codec_boot native socket ioctl dispatch unchanged");
    close_fd(pair[0]);close_fd(pair[1]);
    if(ap[0]>1) {
        unsigned value;
        check(error(S(54,3,0x4004830b,&value),1) && error(S(54,4,0xc0048406,&value),1),"codec_boot native inherited ioctl refused");
        check(error(C(477,0,0x4000,1,1,3,0),1) && error(C(477,0,0x4000,1,1,4,0),1),"codec_boot native inherited mmap refused");
    }
    return failures;
}
