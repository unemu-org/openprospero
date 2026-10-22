/* Native 603 remains pdopenpid, both standalone and after an Orbis exec. */
#include "freebsd_test.h"

int main(long *ap)
{
    if (ap[0] > 1) {
        char byte = 0;
        check(S(92, 3, 1, 0) == 0 && !failed && S(92, 4, 1, 0) == 0 && !failed &&
              S(3, 3, &byte, 1) == 1 && !failed && same(&byte, "E", 1) &&
              S(4, 4, "E", 1) == 1 && !failed,
              "603 pipe and socket duplicates survive native exec without CLOEXEC");
    }
    int self = S(20, 0, 0, 0), target = -1;
    /* PD_DAEMON prevents close from killing the referenced process (self). */
    i64 pd = S(603, self, 1, 0);
    int ok = success(pd) && S(520, pd, &target, 0) == 0 && !failed && target == self;
    check(ok, "native 603 remains pdopenpid and returns a process descriptor");
    check(error(S(603, self, 0x40000000, 0), 22), "native 603 rejects invalid pdopenpid flags with EINVAL");
    close_fd(pd);
    return failures;
}
