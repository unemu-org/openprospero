/* Authored fixture: no Sony runtime. Run at SysCore's policy path or as title. */
#include "freebsd_test.h"
#include "memory_expect.h"
#define EPERM 1
#define EOPNOTSUPP 45
static unsigned char child_stack[65536] __attribute__((aligned(16)));
extern i64 fork_child(i64, i64, void *, int (*)(void *), void *);
struct child_arg { i64 id; int type; };
static int child(void *arg) {
    struct child_arg *a=arg;
    int f;
    if(sc6(571,a->id,0,0,0,0,0,&f)!=0 || f) return 10;
    if(sc6(610,sc6(20,0,0,0,0,0,0,&f),0,0,0,0,0,&f)!=a->type || f) return 11;
    i64 r=sc6(675,0,0,0,0,0,0,&f);
    if(a->type==0 ? (!f || r!=EPERM) : (f || r)) return 12;
    r=sc6(648,7,0,0,0,0,0,&f);
    if(a->type==0 ? (!f || r!=EPERM) : (f || r)) return 13;
    return 0;
}
static int member(i64 id,int type) {
    struct child_arg a={id,type};
    i64 pid=fork_child(251,0x1030,child_stack+sizeof(child_stack),child,&a);
    int status=-1;
    return pid>0 && S(7,pid,&status,0)==pid && !failed && status==0;
}
int main(long *ap) {
    (void)success; (void)same;
    int system=ap[0]>1 && ((char *)ap[2])[0]=='s';
    check(memory_profile_matches(system), "launch memory profile matches invocation mode");
    if(!system) {
        check(error(S(675,0,0,0),EPERM), "launch title zero reservation denied");
        check(error(S(648,1,0,0),EPERM), "launch title notification denied");
        check(error(S(648,9,0,0),EINVAL), "launch title unknown state rejected");
        return failures;
    }
    int good=1;
    for(int mode=0;mode<4;mode++)
        if(S(675,0,mode,0)!=0 || failed) good=0;
    check(good, "launch system zero succeeds for all four modes");
    good=1;
    const u64 amounts[]={1,0x200000,0x1be00000,0x1be00001,~0UL};
    for(u64 i=0;i<sizeof(amounts)/sizeof(amounts[0]);i++)
        if(!error(S(675,amounts[i],2,0),EOPNOTSUPP)) good=0;
    check(good, "launch nonzero reservations explicitly unsupported");
    check(error(S(675,0,-1,0),EINVAL) && error(S(675,0,4,0),EINVAL),
          "launch unknown reservation modes rejected");
    good=1;
    for(int state=1;state<=8;state++) for(int i=0;i<2;i++)
        if(S(648,state,0,0)!=0 || failed) good=0;
    check(good, "launch eight states and repeated notifications succeed");
    check(error(S(648,0,0,0),EINVAL) && error(S(648,9,0,0),EINVAL) &&
          error(S(648,-1,0,0),EINVAL), "launch unknown states rejected");
    check(S(675,0,0,0)==0 && !failed && S(648,1,0,0)==0 && !failed &&
          S(648,7,0,0)==0 && !failed && S(648,2,0,0)==0 && !failed &&
          S(648,8,0,0)==0 && !failed, "launch create Neo failure and teardown sequence");
    u64 entry[3]={1,0x148000000,0};
    i64 game=C(568,"launch-game",0,entry,1,0,0);
    int game_ok=!failed && game>=4;
    check(game_ok && S(650,game,0,0)==0 && !failed && member(game,0),
          "launch created game member cannot notify");
    check(game_ok && S(569,game,0,0)==0 && !failed && S(675,0,3,0)==0 && !failed &&
          S(648,2,0,0)==0 && !failed, "launch manager survives game budget deletion");
    i64 sys=C(568,"launch-system",2,entry,1,0,0);
    int sys_ok=!failed && sys>=4;
    check(sys_ok && member(sys,2) && S(569,sys,0,0)==0 && !failed,
          "launch created system member may notify");
    return failures;
}
