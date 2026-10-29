/* Native FreeBSD personality must not acquire Orbis-only socket protocols. */
#include "freebsd_test.h"
int main(long *ap)
{
    (void)ap;
    (void)success;
    (void)same;
    check(error(S(97,2,12,241),43),
          "native socket rejects the Orbis event protocol inside sony");
    return failures;
}
