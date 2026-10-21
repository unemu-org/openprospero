/* op-5ry.35: a FreeBSD process keeps FreeBSD's FPU state next to the Orbis
 * personality: MXCSR 0x1f80 at entry, in a signal handler and in a thr_new
 * thread. */
#include "fpu_test.h"

int main(long *ap)
{
    (void)ap;
    check(get_mxcsr() == 0x1f80 && get_fcw() == 0x037f,
          "native entry MXCSR 0x1f80 and x87 CW 0x037f");
    check(thread_value() == 0x1f80, "native thr_new thread starts with MXCSR 0x1f80");
    set_mxcsr(0x1f80 | FTZ_DAZ);
    check(handler_value() == 0x1f80 && get_mxcsr() == (0x1f80 | FTZ_DAZ),
          "native signal handler starts with MXCSR 0x1f80 and sigreturn restores the caller's");
    check(exit_handler_value() == 0x1f80,
          "native signal handler of a 0x1f80 thread starts with MXCSR 0x1f80");
    return fails;
}
