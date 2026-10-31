/* Native syscall table stays unchanged inside and outside the Sony jail. */
#include "freebsd_test.h"
struct sigact { u64 handler; int flags; unsigned int mask[4]; };
int main(long *ap) {
    (void)ap;
    (void)same;
    struct sigact sa={1,0,{0,0,0,0}};
    check(success(S(416,12,&sa,0)), "native launch probes ignore SIGSYS");
    check(error(S(648,1,0,0),ENOSYS), "native 648 remains absent");
    check(error(S(675,0,0,0),ENOSYS), "native 675 remains absent");
    return failures;
}
