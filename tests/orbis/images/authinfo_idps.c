/* op-gf6.5: a title reading machdep.idps is killed with SIGSYS, as on the PS4 11.00
 * (tests/experiments/m3_authinfo.app.expected, A4). Run alone: the parent checks the signal. */
#include "sce_test.h"

int main(long *ap)
{
    int f, meta[2] = {0, 3}, oid[24];
    unsigned char idps[16];
    u64 len = sizeof(oid);
    i64 r;
    (void)ap;
    r = sc6(202, (i64)meta, 2, (i64)oid, (i64)&len, (i64)"machdep.idps", 12, &f);
    out(!f && r == 0 && len == 8 ? "ok   idps name2oid\n" : "FAIL idps name2oid\n");
    len = sizeof(idps);
    r = sc6(202, (i64)oid, 2, (i64)idps, (i64)&len, 0, 0, &f);
    (void)r;
    out("FAIL idps read returned instead of SIGSYS\n");
    return 1;
}
