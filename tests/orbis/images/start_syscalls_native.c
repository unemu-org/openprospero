/* The same raw calls through native sysent: in particular, Sony's measured
 * exceptions for 433/464 must never change FreeBSD processes' ESRCH results. */
#define NATIVE 1
#include "start_syscalls.c"
