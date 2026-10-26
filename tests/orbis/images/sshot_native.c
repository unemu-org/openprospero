/* Native processes in prison0 and the Sony jail cannot open this node. */
#include "sce_test.h"
int main(void)
{
    int f,ok=1;
    for(unsigned mode=0;mode<3;mode++) {
        i64 fd=sc6(5,(i64)"/dev/sshot",mode,0,0,0,0,&f);
        ok &= f && fd==1;
        if(!f) sc6(6,fd,0,0,0,0,0,&f);
    }
    out(ok ? "ok   native sshot open EPERM\n" : "FAIL native sshot isolation\n");
    return !ok;
}
