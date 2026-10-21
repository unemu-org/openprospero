/* Native jail-local harness. A SIGSTOPped child is the scheduler target:
 * wait4(WUNTRACED) confirms suspension before the Sony observer starts.
 * Never resume it: ULE clock/add/wakeup cannot recompute its user priority.
 * Only native code forks, signals and reaps; Sony fork remains unavailable.
 * argv: <Sony image> <uid> <gid>.
 */
#include "sce_test.h"
/* Kill children even if the driver's timeout fires. Check ppid after
 * registration to cover parent death before PROC_PDEATHSIG_CTL took effect. */
static int parent_death(i64 parent)
{
    int f, sig=9;
    sc6(544,0,0,11,(i64)&sig,0,0,&f); /* P_PID, self, PROC_PDEATHSIG_CTL */
    if (f) return 0;
    i64 ppid=sc6(39,0,0,0,0,0,0,&f);
    return !f && ppid==parent;
}
int main(long *ap)
{
    char **argv=(char **)&ap[1], **envp=argv+ap[0]+1;
    int f, status;
    if (ap[0]!=4) return 2;
    i64 parent=sc6(20,0,0,0,0,0,0,&f);
    if (f) return 1;
    i64 target=sc6(2,0,0,0,0,0,0,&f);
    if (f) return 1;
    if (target==0) {
        if (!parent_death(parent)) return 1;
        i64 self=sc6(20,0,0,0,0,0,0,&f);
        if (f) return 1;
        sc6(37,self,17,0,0,0,0,&f); /* SIGSTOP, then exit only on unexpected resume */
        return 1;
    }
    i64 waited=sc6(7,target,(i64)&status,2,0,0,0,&f); /* WUNTRACED */
    int ok=!f && waited==target && (status&0xff)==0x7f && (status>>8)==17;
    if (ok) {
        i64 worker=sc6(2,0,0,0,0,0,0,&f);
        ok=!f;
        if (ok && worker==0) {
            if (!parent_death(parent)) return 1;
            char num[24]; int i=sizeof(num)-1;
            num[i]=0;
            do { num[--i]='0'+target%10; target/=10; } while (target);
            char *args[]={argv[1],argv[2],argv[3],num+i,0};
            sc6(59,(i64)args[0],(i64)args,(i64)envp,0,0,0,&f);
            return 1;
        }
        if (ok) {
            waited=sc6(7,worker,(i64)&status,0,0,0,0,&f);
            ok=!f && waited==worker && status==0;
        }
    }
    sc6(37,target,9,0,0,0,0,&f); /* SIGKILL also kills a stopped child */
    ok &= !f;
    waited=sc6(7,target,(i64)&status,0,0,0,0,&f);
    ok &= !f && waited==target && (status&0x7f)==9;
    out(ok ? "state-driver: reaped stopped target and observer\n" : "FAIL state-driver\n");
    return !ok;
}
