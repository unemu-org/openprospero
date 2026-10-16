/* Dies on ud2, so that the kernel writes a core dump of a Sony process. */
#include "sce_test.h"

int main(void)
{
    out("crash: executing ud2\n");
    __asm__ volatile("ud2");
    return 0;
}
