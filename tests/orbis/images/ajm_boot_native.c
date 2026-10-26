#include "freebsd_test.h"
int main(long *ap) {
    (void)same;(void)success;
    if(ap[0]>1) {
        unsigned data[10]={0};
        return !error(S(54,3,0xc0288903,data),1);
    }
    check(error(S(5,"/dev/ajm",0,0),1) && error(S(5,"/dev/ajm",2,0),1),"ajm_boot native opens refused");
    i64 fd=S(482,1,2,0600);unsigned char statbuf[120]={0};
    check(success(fd) && success(S(480,fd,0xf28,0)) && success(S(189,fd,statbuf,0)) &&
          *(i64 *)(statbuf+72)==0xf28,"ajm_boot native shm keeps byte extent");close_fd(fd);
    return failures;
}
