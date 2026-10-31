/* SPDX-License-Identifier: BSD-2-Clause
 * Narrow C-only entry, like menu_title: no libc/TLS/stdio/heap constructors.
 * Original PRXs retain their loader initialization. Exit through libkernel.
 */
#include "launch.h"
extern int main(void);
extern _Noreturn void _exit(int);
void _init(void) {}
void _fini(void) {}
_Noreturn int __libc_start_main(int (*entry)(int, char **, char **), int argc,
    char **argv, void (*init)(void), void (*fini)(void), void (*cleanup)(void))
{
    (void)entry; (void)argc; (void)argv;
    (void)init; (void)fini; (void)cleanup;
    int status = main();
    kick_log("exit status", (unsigned)status);
    _exit(status);
}
