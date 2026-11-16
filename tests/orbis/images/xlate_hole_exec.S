/* S32 M2t-1: authored fetch into XI's excluded translator-image hole.
 * Translated SIGSEGV assumes A's region split and K's PGFLT rule. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    mov $0x70000000, %eax
    jmp *%rax
    EXIT $97
.size _start,.-_start
