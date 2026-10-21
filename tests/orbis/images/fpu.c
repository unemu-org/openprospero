/* op-5ry.35: the FPU state of an Orbis process. Entry, handler and thread
 * values follow the PS4 11.00 title (tests/experiments/t1_mxcsr.app.expected:
 * 0x9fc0 at entry and in new threads); the handler value is ASSUMED
 * (docs/research/t1-mxcsr.md). */
#include "fpu_test.h"

int main(long *ap)
{
    unsigned m = get_mxcsr();
    (void)ap;
    check(m == 0x9fc0 && get_fcw() == 0x037f,
          "Orbis entry MXCSR 0x9fc0 (FTZ and DAZ) and x87 CW 0x037f");
    check(thread_value() == 0x9fc0, "Orbis thr_new thread starts with MXCSR 0x9fc0");
    check(exit_handler_value() == 0x9fc0,
          "Orbis signal handler of a 0x1f80 thread starts with MXCSR 0x9fc0 (ASSUMED)");
    return fails;
}
