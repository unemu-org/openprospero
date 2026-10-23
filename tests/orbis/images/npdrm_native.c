/* Native root, both prison0 and Sony jail, cannot open the interface. */
#include "sce_test.h"
int main(void)
{
    int f, ok = 1;
    for (unsigned mode = 0; mode < 3; mode++) {
        i64 fd = sc6(5,(i64)"/dev/npdrm",mode,0,0,0,0,&f);
        ok &= f && fd == 1;
        if (!f) sc6(6,fd,0,0,0,0,0,&f);
    }
    out(ok ? "ok   native NPDRM open EPERM\n" : "FAIL native NPDRM isolation\n");
    return !ok;
}
