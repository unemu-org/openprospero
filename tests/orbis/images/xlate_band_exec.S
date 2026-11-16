/* S32 M2t-1: authored fetch into XI's excluded host-allocation band.
 * Translated SIGSEGV assumes A's region split and K's PGFLT rule. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    movabs $0x7e0000000000, %rax
    jmp *%rax
    EXIT $97
.size _start,.-_start
