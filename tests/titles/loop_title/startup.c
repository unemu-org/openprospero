/* SPDX-License-Identifier: BSD-2-Clause
 * Retain the kit crt1 parameters and loader ABI. No musl startup, stdio, TLS
 * or constructors. malloc/free come from the loader-initialized LibcInternal
 * PRX, not musl's heap. Exit as lnc_kick does, through libkernel's _exit. */
extern int main(void);
extern _Noreturn void _exit(int);
void _init(void) {}
void _fini(void) {}
_Noreturn int __libc_start_main(int (*entry)(int, char **, char **), int argc,
    char **argv, void (*init)(void), void (*fini)(void), void (*cleanup)(void))
{
    (void)entry; (void)argc; (void)argv;
    (void)init; (void)fini; (void)cleanup;
    _exit(main());
}
