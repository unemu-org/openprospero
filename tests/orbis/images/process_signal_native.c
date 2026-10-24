/* Native jail-local signal producer for the suspend fixture. The Orbis
 * parent forks/execs us and waits before reaping its owned target child.
 * Orbis kill/thr_kill stay unavailable until signal frames and sigreturn.
 */
#include "sce_test.h"

static i64 positive(const char *s)
{
    i64 n=0;
    if (!*s) return -1;
    for (; *s; s++) {
        if (*s<'0' || *s>'9' || n>214748364 ||
            (n==214748364 && *s>'7')) return -1;
        n=n*10+*s-'0';
    }
    return n>0 ? n : -1;
}

int main(long *ap)
{
    char **argv=(char **)(ap+1);
    int f;
    if (*ap!=3) return 2;
    i64 pid=positive(argv[1]), sig=positive(argv[2]);
    if (pid<=0 || (sig!=9 && sig!=17 && sig!=19)) return 2;
    i64 r=sc6(37,pid,sig,0,0,0,0,&f);
    return f || r!=0;
}
