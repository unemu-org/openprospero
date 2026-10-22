/* op-mol.20: native access fails even for root; hidden devfs gives ENOENT. */
#include "sce_test.h"
int main(long *ap)
{
    int f;
    i64 fd = sc6(5,(i64)"/dev/metadbg",2,0,0,0,0,&f);
    int expected = ap[0] == 2 ? 2 : 1;
    int ok = f && fd == expected;
    if (!f) sc6(6,fd,0,0,0,0,0,&f);
    out(ok ? "ok   native metadbg access refused\n" : "FAIL native metadbg access\n");
    return !ok;
}
