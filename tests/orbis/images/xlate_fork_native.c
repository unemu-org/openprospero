/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_fork_common.h"
int main(long *ap)
{
    ff_require(*ap==1); ff_event("exec-native","entry"); return 23;
}
