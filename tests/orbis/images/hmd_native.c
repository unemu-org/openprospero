#include "sce_test.h"
int main(void)
{
    const char names[4][16]={"/dev/hmd_cmd","/dev/hmd_snsr","/dev/hmd_3da","/dev/hmd_dist"};
    int ok=1;
    for(unsigned i=0;i<4;i++) {
        int failed;
        i64 rc=sc6(5,(i64)names[i],2,0,0,0,0,&failed);
        ok &= failed && rc==1;
    }
    out(ok ? "ok   hmd native opens are denied on all four nodes\n" : "FAIL hmd native admission\n");
    return !ok;
}
