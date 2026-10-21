/* Native harness only: inject one signal after the blocked Orbis child
 * requests it. This does not expose a signal-producing Orbis syscall. */
#include "sce_test.h"
int main(long *ap)
{
    if (ap[0]!=2) return 1;
    const char *arg=(const char *)ap[2];
    i64 pid=0;
    for (; *arg>='0' && *arg<='9'; arg++) pid=pid*10+*arg-'0';
    if (*arg || pid<=0) return 1;
    int f;
    i64 sender=sc6(20,0,0,0,0,0,0,&f);
    if (f || sender<=0) return 1;
    i64 r=sc6(456,pid,30,0x12345678,0,0,0,&f);
    if (f || r!=0) return 1;
    r=sc6(4,1,(i64)&sender,sizeof(sender),0,0,0,&f);
    return f || r!=sizeof(sender);
}
