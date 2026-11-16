/* SPDX-License-Identifier: BSD-2-Clause */
#include <pthread.h>
#include <stddef.h>

extern int orbis_xlate_main(int, char **, char **);

int
main(int argc, char **argv, char **envp)
{
    int result = orbis_xlate_main(argc, argv, envp);

    /* FreeBSD stable/15 lib/libthr/thread/thr_exit.c:238-254 selects
     * thread_unwind when _Unwind_ForcedUnwind is linked; :165-173 invokes it.
     * Return out of every Rust frame before calling pthread_exit, even with
     * panic=abort. -1 is our private entry result for a non-last guest exit;
     * other translated outcomes already use native_exit in Rust. */
    if (result == -1)
        pthread_exit(NULL);
    return (result);
}
