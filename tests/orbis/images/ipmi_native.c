#include "sce_test.h"
struct sigact { u64 handler; int flags; unsigned mask[4]; };
int main(void)
{
    struct sigact sa={1,0,{0}}; int f,result=0x76543210;
    sc6(416,12,(i64)&sa,0,0,0,0,&f); if(f)return 1;
    i64 r=sc6(622,0,-1,(i64)&result,0,24,0,&f);
    int ok=f && r==ENOSYS && result==0x76543210;
    out(ok ? "ok   ipmi native process rejected\n" : "FAIL ipmi native process rejected\n");
    return !ok;
}
