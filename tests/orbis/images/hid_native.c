/* Native root, both prison0 and Sony jail, cannot open the interface. */
#include "sce_test.h"
int main(u64 *initial)
{
    int f, ok = 1;
    if (initial[0] > 1) {
        struct { u64 address; unsigned selector,padding; } request={0,3,0};
        i64 value=sc6(54,63,0x8010480f,(i64)&request,0,0,0,&f);
        ok &= f && value==1;
        out(ok ? "ok   native HID inherited fd EPERM\n" : "FAIL native HID inherited fd isolation\n");
    }
    for (unsigned mode = 0; mode < 3; mode++) {
        i64 fd = sc6(5,(i64)"/dev/hid",mode,0,0,0,0,&f);
        ok &= f && fd == 1;
        if (!f) sc6(6,fd,0,0,0,0,0,&f);
    }
    out(ok ? "ok   native HID open EPERM\n" : "FAIL native HID isolation\n");
    return !ok;
}
