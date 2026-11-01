/* Native root cannot open lvdctl, in prison0 or in the Sony jail. */
#include "sce_test.h"
int main(void)
{
    int f,ok=1;
    for(unsigned mode=0;mode<3;mode++) {
        i64 fd=sc6(5,(i64)"/dev/lvdctl",mode,0,0,0,0,&f);
        ok &= f && fd==1;
        if(!f)sc6(6,fd,0,0,0,0,0,&f);
    }
    out(ok?"ok   native LVD open EPERM\n":"FAIL native LVD isolation\n");
    return !ok;
}
