/* SPDX-License-Identifier: BSD-2-Clause
 * Keep the kit/SDK crt1 process parameters and loader entry ABI, but replace
 * musl's start routine (which imports open/poll for standard-fd repair).
 * This title has no libc/TLS/stdio/heap/environment users or C++ constructors.
 * System PRXs are initialized by the loader, not by this libc entry point.
 * Do not reuse this adapter for a general application.
 */
#include "menu.h"
#include <orbis/libkernel.h>

extern int main(void);

void _init(void) {}
void _fini(void) {}

_Noreturn int __libc_start_main(int (*entry)(int, char **, char **), int argc,
    char **argv, void (*init)(void), void (*fini)(void), void (*cleanup)(void))
{
    (void)entry; (void)argc; (void)argv;
    (void)init; (void)fini; (void)cleanup;
    (void)main();
    menu_log("unexpected main return", 0);
    for (;;) sceKernelUsleep(100000);
}
