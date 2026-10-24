/* Native FreeBSD retains chflagsat/accept4/pipe2 at Sony's EVF numbers. */
#include "sce_test.h"
static int fails;
static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL ");out(name);out("\n");
    if(!ok)fails++;
}
int main(u64 *stack)
{
    int f, fd[2]={-1,-1};i64 r;
    (void)stack;
    r=sc6(540,-1,(i64)"SceBootStatusFlags",0,0,0,0,&f);
    check(f && r==9,"evf native 540 remains chflagsat with EBADF");
    r=sc6(541,-1,0,0,0,0,0,&f);
    check(f && r==9,"evf native 541 remains accept4 with EBADF");
    r=sc6(542,(i64)fd,0,0,0,0,0,&f);
    check(!f && !r && fd[0]>=0 && fd[1]>=0 && fd[0]!=fd[1],
          "evf native 542 remains pipe2");
    if(fd[0]>=0)sc6(6,fd[0],0,0,0,0,0,&f);
    if(fd[1]>=0)sc6(6,fd[1],0,0,0,0,0,&f);
    return fails;
}
