/* SPDX-License-Identifier: BSD-2-Clause
 * Our dynamic image: original libkernel initialization, then a unique marker.
 */
#ifdef XLATE_C1_TIMING
#include "xlate_c1_protocol.h"
#endif
int main(void)
{
#ifdef XLATE_C1_TIMING
    xlate_c1_marker(1, C1_INIT_EMPTY);
    xlate_c1_marker(2, C1_INIT_EMPTY);
    xlate_c1_marker(3, C1_INIT_EMPTY);
#else
    static const char marker;
    unsigned long result = 4;
    __asm__ volatile("syscall" : "+a"(result)
        : "D"(~0UL), "S"(&marker), "d"(0x4f50UL)
        : "rcx", "r11", "cc", "memory");
#endif
    return 7;
}
