/* Freestanding FreeBSD ELF, no Sony dependencies. */
#include "sce_test.h"
int main(long *ap)
{
    int f;
    i64 r = sc6(591, 0, 0, 0, 0, 0, 0, &f);
    if (!f || r != EINVAL) return 91; /* native setcred, not Sony dlsym */
    char **argv = (char **)(ap + 1);
    if (*ap > 1 && argv[1][0] == 's') {
        /* Native kill (37): SIGUSR1 to the Orbis parent, then SIGTERM to itself. */
        i64 parent = sc6(39, 0, 0, 0, 0, 0, 0, &f);
        if (f) return 92;
        sc6(37, parent, 30, 0, 0, 0, 0, &f);
        if (f) return 93;
        sc6(37, sc6(20, 0, 0, 0, 0, 0, 0, &f), 15, 0, 0, 0, 0, &f);
        const i64 ts[2] = {0, 10000000};
        for (;;) sc6(240, (i64)ts, 0, 0, 0, 0, 0, &f);
    }
    return 23;
}
