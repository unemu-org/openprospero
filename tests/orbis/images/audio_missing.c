/* ASSUMED native devfs refusal policy; run without a sound device. */
#include "freebsd_test.h"
int main(void)
{
    (void)same;
    check(error(S(5,"/dev/aout0",1,0),2), "Audio missing sink open returns ENOENT");
    check(error(S(5,"/dev/aout0",1,0),2), "Audio missing sink retry returns ENOENT");
    i64 dev=S(5,"/dev",0,0);
    check(success(dev), "Audio dev directory open succeeds");
    if (dev >= 0) {
        check(error(C(499,dev,"aout0",1,0,0,0),2), "Audio relative openat missing sink returns ENOENT");
        close_fd(dev);
    }
    check(error(S(5,"/dev/aout1",5,0),2) && error(S(5,"/dev/aout2",5,0),2),
        "Audio unmapped analog and SPDIF return ENOENT");
    return failures;
}
