/* Native root in prison0 and the Sony jail must be refused. */
#include "sce_test.h"
int main(void)
{
    const char *paths[]={"/dev/icc_power","/dev/icc_configuration",
        "/dev/icc_device_power","/dev/icc_indicator"};
    int f,ok=1;
    for (unsigned i=0;i<4;i++) for (unsigned mode=0;mode<3;mode++) {
        i64 fd=sc6(5,(i64)paths[i],mode,0,0,0,0,&f);
        ok &= f && fd==1;
        if (!f) sc6(6,fd,0,0,0,0,0,&f);
    }
    out(ok ? "ok   native ICC open EPERM\n" : "FAIL native ICC isolation\n");
    return !ok;
}
