/* Native root, including a Sony exec's inherited fd, cannot use Mbus. */
#include "sce_test.h"
int main(u64 *initial)
{
    int ok=1,failed;
    if(initial[0]>1) {
        unsigned char arg[40];
        i64 result=sc6(54,63,0xc0288c01,(i64)arg,0,0,0,&failed);
        ok &= failed && result==1;
        result=sc6(3,63,(i64)arg,40,0,0,0,&failed);
        ok &= failed && result==1;
        out(ok ? "ok   Mbus native exec inherited descriptor EPERM\n" : "FAIL Mbus native inherited fd\n");
        sc6(6,63,0,0,0,0,0,&failed);
    }
    for(unsigned mode=0;mode<3;mode++) {
        i64 fd=sc6(5,(i64)"/dev/mbus",mode,0,0,0,0,&failed);
        ok &= failed && fd==1;
        if(!failed) sc6(6,fd,0,0,0,0,0,&failed);
    }
    out(ok ? "ok   Mbus native open EPERM\n" : "FAIL Mbus native open\n");
    return !ok;
}
