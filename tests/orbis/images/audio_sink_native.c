/* Native exec must retain its OSS fd and lose the Sony path alias. */
#include "freebsd_test.h"
int main(void)
{
    (void)same;
    int block=0;
    check(success(S(54,30,0x40045004,&block)) && block>0,"Audio native exec retains OSS descriptor");
    check(error(S(5,"/dev/aout0",1,0),2),"Audio native exec cannot resolve prior Sony alias");
    check(success(S(6,30,0,0)),"Audio native exec final close succeeds");
    return failures;
}
