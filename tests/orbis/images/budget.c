/* Reporting-only budgets; independent retail oracles from t2_budget.expected
 * and t4_dmem_ctx.expected / t4_flex_charge.expected.
 * Run at the listed SysCore path with "system", and unlisted with "title".
 * No Sony runtime, only our own Orbis image inside the jail.
 */
#include "sce_test.h"
#include "memory_expect.h"
#define ESRCH 3
#define EPERM 1
#define EFAULT 14
#define EACCES 13
#define ENOMEM 12
#define ENAMETOOLONG 63
static int fails;
static unsigned char child_stack[65536] __attribute__((aligned(16)));
extern i64 fork_child(i64, i64, void *, int (*)(void *), void *);
static void check(int ok, const char *name) {
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}
static int same(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}
static i64 call(i64 nr, i64 arg) {
    int f; i64 r=sc6(nr,arg,0,0,0,0,0,&f); return f?-r:r;
}
/* kind | flag<<32, limit, used: all five measured tables, every word. */
static const u64 retail[5][11][3] = {
    { /* id 0 */
        {0x100000001UL, 0x1a800000UL, 0x11424000UL},
        {0x100000002UL, 0xee800000UL, 0xbc0b8000UL},
        {0x100000003UL, 0x30000000UL, 0xccc000UL},
        {0x600000004UL, 0xc0UL, 0x0UL},
        {0x100000005UL, 0x400UL, 0xfaUL},
        {0x100000006UL, 0x400UL, 0x37UL},
        {0x100000007UL, 0x200UL, 0x4dUL},
        {0x100000008UL, 0x100UL, 0x0UL},
        {0x100000009UL, 0x100UL, 0x0UL},
        {0x10000000aUL, 0x400UL, 0x25dUL},
        {0x10000000bUL, 0x1c00UL, 0x1dUL},
    },
    { /* id -2 */
        {0x100000001UL, 0x148000000UL, 0x0UL},
        {0x100000002UL, 0x0UL, 0x0UL},
        {0x100000003UL, 0x0UL, 0x0UL},
        {0x600000004UL, 0x3fUL, 0x0UL},
        {0x100000005UL, 0x101UL, 0x0UL},
        {0x100000006UL, 0x80UL, 0x0UL},
        {0x100000007UL, 0x100UL, 0x0UL},
        {0x100000008UL, 0x100UL, 0x0UL},
        {0x100000009UL, 0x100UL, 0x0UL},
        {0x10000000aUL, 0x200UL, 0x0UL},
        {0x10000000bUL, 0x100UL, 0x0UL},
    },
    { /* id -3 */
        {0x100000001UL, 0x30000000UL, 0x0UL},
        {0x100000002UL, 0x70000000UL, 0x0UL},
        {0x100000003UL, 0x10000000UL, 0x0UL},
        {0x600000004UL, 0x3fUL, 0x0UL},
        {0x100000005UL, 0x104UL, 0x0UL},
        {0x100000006UL, 0x100UL, 0x0UL},
        {0x100000007UL, 0x100UL, 0x0UL},
        {0x100000008UL, 0x100UL, 0x0UL},
        {0x100000009UL, 0x100UL, 0x0UL},
        {0x10000000aUL, 0x400UL, 0x0UL},
        {0x10000000bUL, 0x300UL, 0x0UL},
    },
    { /* id -4 */
        {0x100000001UL, 0x1a800000UL, 0x0UL},
        {0x100000002UL, 0xee800000UL, 0x0UL},
        {0x100000003UL, 0x30000000UL, 0x0UL},
        {0x600000004UL, 0xc0UL, 0x0UL},
        {0x100000005UL, 0x400UL, 0x0UL},
        {0x100000006UL, 0x400UL, 0x0UL},
        {0x100000007UL, 0x200UL, 0x0UL},
        {0x100000008UL, 0x100UL, 0x0UL},
        {0x100000009UL, 0x100UL, 0x0UL},
        {0x10000000aUL, 0x400UL, 0x0UL},
        {0x10000000bUL, 0x1c00UL, 0x0UL},
    },
    { /* id -5 */
        {0x100000001UL, 0x0UL, 0x0UL},
        {0x100000002UL, 0x0UL, 0x0UL},
        {0x100000003UL, 0x0UL, 0x0UL},
        {0x600000004UL, 0x0UL, 0x0UL},
        {0x100000005UL, 0x0UL, 0x0UL},
        {0x100000006UL, 0x0UL, 0x0UL},
        {0x100000007UL, 0x0UL, 0x0UL},
        {0x100000008UL, 0x0UL, 0x0UL},
        {0x100000009UL, 0x0UL, 0x0UL},
        {0x10000000aUL, 0x0UL, 0x0UL},
        {0x10000000bUL, 0x0UL, 0x0UL},
    },
};
static int tables(void) {
    int f, good=1;
    u64 buf[12][3];
    for (int table=0; table<5; table++) {
        int id=table==0?0:-1-table;
        for (int want=0; want<=12; want++) {
            int n=want, got=want<11?want:11;
            for (int i=0;i<12;i++) for (int j=0;j<3;j++) buf[i][j]=0xa5a5a5a5a5a5a5a5UL;
            i64 r=sc6(570,id,(i64)buf,(i64)&n,0,0,0,&f);
            if (f || r || n!=got) good=0;
            for (int i=0;i<12;i++) for (int j=0;j<3;j++)
                if (buf[i][j]!=(i<got?retail[table][i][j]:0xa5a5a5a5a5a5a5a5UL)) good=0;
        }
    }
    return good;
}
static int pipe_pair(int fds[2]) {
    /* 542 is Orbis evf_wait. COMPAT10 pipe is 42, rax/rdx results. */
    i64 nr=42, second=0; unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1" : "+a"(nr), "=qm"(carry), "+d"(second)
                     : : "rcx","r11","r8","r9","r10","memory","cc");
    if(carry) return 0;
    fds[0]=(int)nr; fds[1]=(int)second; return 1;
}
struct child_args { int assign, fd, writefd; i64 id; int created, type; };
static int child(void *arg) {
    struct child_args *a=arg;
    int f; char go;
    if(a->fd>=0) {
        sc6(6,a->writefd,0,0,0,0,0,&f);
        if(sc6(3,a->fd,(i64)&go,1,0,0,0,&f)!=1 || f) return 80;
        sc6(6,a->fd,0,0,0,0,0,&f);
    }
    if(!a->created && call(609,0)!=a->id) return 81; /* fork copied membership */
    if(a->assign && call(571,a->id)!=0) return 82;
    char idtext[12], typetext[2]={(char)('0'+a->type),0};
    int len=0; i64 v=a->id;
    do { idtext[len++]=(char)('0'+v%10); v/=10; } while(v);
    idtext[len]=0;
    for(int i=0;i<len/2;i++) { char c=idtext[i]; idtext[i]=idtext[len-1-i]; idtext[len-1-i]=c; }
    if(a->created) {
        int n=11; u64 buf[11][3];
        if(call(609,0)!=a->id || call(610,-1)!=a->type) return 84;
        if(sc6(570,a->id,(i64)buf,(i64)&n,0,0,0,&f) || f) return 85;
        int mask=0;
        for(int i=0;i<n;i++) if((unsigned)buf[i][0]==4 && buf[i][1]==(a->type==2?0xc0:0x3f)) mask=1;
        if(!mask) return 86;
    }
    char *args[]={"budget",a->created?"after-created":a->assign?"after-set":"after-default",idtext,typetext,0};
    char *env[]={0};
    sc6(59,(i64)"/root/orbis/budget",(i64)args,(i64)env,0,0,0,&f);
    return 83;
}
static int spawn_type(int assign, i64 nr, int flags, i64 id, int created, int type) {
    int f, status=-1, fd[2]={-1,-1}; char go='x';
    /* RFCFDG deliberately starts with no descriptors; its shared-VM child
     * can proceed immediately using this stack-resident argument block. */
    if(!(flags&0x1000) && !pipe_pair(fd)) return 0;
    struct child_args a={assign,fd[0],fd[1],id,created,type};
    i64 pid=fork_child(nr,flags,child_stack+sizeof(child_stack),child,&a);
    if(pid<0) {
        if(fd[0]>=0) { sc6(6,fd[0],0,0,0,0,0,&f); sc6(6,fd[1],0,0,0,0,0,&f); }
        return 0;
    }
    if(fd[0]>=0) {
        sc6(6,fd[0],0,0,0,0,0,&f);
        sc6(4,fd[1],(i64)&go,1,0,0,0,&f);
        sc6(6,fd[1],0,0,0,0,0,&f);
    }
    i64 r=sc6(7,pid,(i64)&status,0,0,0,0,&f);
    return !f && r==pid && status==0;
}
static int spawn(int assign, i64 nr, int flags, i64 id) {
    return spawn_type(assign,nr,flags,id,0,2);
}
static i64 create(const char *name,int type,u64 req[][3],int n,void *granted) {
    int f; i64 r=sc6(568,(i64)name,type,(i64)req,n,(i64)granted,0,&f);
    return f?-r:r;
}
static void created_budgets(void) {
    const int kinds[]={1,2,3,4,10,5,6,11,7};
    u64 req[10][3],buf[11][3]; int f,n;
    for(int i=0;i<9;i++) { req[i][0]=kinds[i]; req[i][1]=retail[1][kinds[i]-1][1]; req[i][2]=0; }
    for(int j=0;j<3;j++) req[9][j]=0xa5a5a5a5a5a5a5a5UL;
    i64 id=create("authored-gd",0,req,9,req);
    int valid=id>=4;
    for(int i=0;i<9;i++) if(req[i][0]!=retail[1][kinds[i]-1][0] || req[i][2]) valid=0;
    for(int j=0;j<3;j++) if(req[9][j]!=0xa5a5a5a5a5a5a5a5UL) valid=0;
    n=11;
    if(sc6(570,id,(i64)buf,(i64)&n,0,0,0,&f) || f || n!=9 || call(650,id)!=0) valid=0;
    for(int i=0,j=0;i<11;i++) if(i!=7 && i!=8) {
        for(int k=0;k<3;k++) if(buf[j][k]!=retail[1][i][k]) valid=0;
        j++;
    }
    n=1; if(sc6(570,id,(i64)buf,(i64)&n,0,0,0,&f) || f || n!=1) valid=0;
    check(valid,"568 creates ShellCore nine-kind budget with bounded aliased granted output");
    if(id<0) return;
    check(spawn_type(1,251,0x1030,id,1,0) && call(609,0)==0,
          "571 created game join updates pre-exec type and kind-four mask and survives exec");
    check(call(650,id)==0 && call(569,id)==0 && call(650,id)==-ESRCH && call(571,id)==-ESRCH,
          "569 deletes after last child exit and removes created lookup and join");
    n=11; i64 r=sc6(570,id,(i64)buf,(i64)&n,0,0,0,&f);
    check(f && r==ESRCH && call(569,id)==-ESRCH && call(569,0)==-EPERM,
          "569 deleted id is ESRCH and default budget cannot be deleted");
    for(int i=0;i<11;i++) for(int j=0;j<3;j++) buf[i][j]=retail[3][i][j];
    i64 system=create("authored-system",2,buf,n,buf);
    check(system>=4 && spawn_type(1,251,0x1030,system,1,2) && call(569,system)==0,
          "568 mini-syscore limit-count create and RFCFDG child join exec work together");
    int good=1;
    if(create("bad",-1,req,9,0)!=-EINVAL || create("bad",4,req,9,0)!=-EINVAL ||
       create("bad",0,req,0,0)!=-EINVAL || create("bad",0,req,12,0)!=-EINVAL ||
       create((void *)1,0,req,9,0)!=-EFAULT || create("bad",0,(void *)1,9,0)!=-EFAULT ||
       create("bad",0,req,9,(void *)1)!=-EFAULT) good=0;
    char longname[32]; for(int i=0;i<32;i++) longname[i]='x';
    if(create(longname,0,req,9,0)!=-ENAMETOOLONG) good=0;
    u64 old=req[0][0]; req[0][0]=req[1][0];
    if(create("duplicate",0,req,9,0)!=-EINVAL) good=0; req[0][0]=old;
    check(good,"568 rejects invalid type count kinds names and user pointers without leaking slots");
    i64 ids[16]; int made=0;
    for(int i=0;i<16;i++) { ids[i]=create("capacity",0,req,9,0); if(ids[i]>=4) made++; }
    good=made==16 && create("full",0,req,9,0)==-ENOMEM;
    if(made==16) {
        if(call(569,ids[3])) good=0;
        i64 replacement=create("reuse",0,req,9,0);
        if(replacement!=ids[3]) good=0;
        ids[3]=replacement;
    }
    for(int i=0;i<16;i++) if(ids[i]>=4 && call(569,ids[i])) good=0;
    check(good,"568 bounded capacity returns ENOMEM and 569 releases slots for reuse");
}
int main(long *ap) {
    char **argv=(char **)(ap+1);
    const char *mode=ap[0]>1?argv[1]:"title";
    check(memory_profile_matches(same(mode,"system")), "budget memory profile matches invocation mode");
    int f;
    i64 id=call(609,0);
    if(same(mode,"after-created") || same(mode,"after-set") || same(mode,"after-default")) {
        i64 expected=0;
        if(ap[0]!=4) return 90;
        for(const char *s=argv[2];*s;s++) expected=expected*10+*s-'0';
        int type=argv[3][0]-'0';
        if(same(mode,"after-default")) { expected=1; type=0; }
        /* ASSUMED: title refusal is independent of inherited membership. */
        if(id!=-ENOSYS || call(610,-1)!=type || call(650,expected)!=type) return 91;
        if(same(mode,"after-created"))
            return !(create("denied",0,0,1,0)==-EACCES && call(569,expected)==-EPERM);
        return 0;
    }
    if(!same(mode,"system")) {
        /* MEASURED: t4_dmem_ctx line 10, t4_flex_charge line 4; no signal. */
        check(id==-ENOSYS, "609 title returns ENOSYS and process survives");
        check(call(610,-1)==0 && call(650,1)==0,
              "unassigned title keeps policy default type and separate budget");
        check(call(571,0)==-EPERM && call(609,0)==-ENOSYS,
              "571 denies joining another existing budget with EPERM");
        check(create("denied",0,0,1,0)==-EACCES && call(569,0)==-EPERM,
              "568 title create is EACCES without wrapper retries and 569 title delete is EPERM");
        return fails;
    }
    u64 untouched[2]={0xa5a5a5a5a5a5a5a5UL,0xa5a5a5a5a5a5a5a5UL};
    check(call(609,(i64)untouched)==0 && untouched[0]==0xa5a5a5a5a5a5a5a5UL &&
          untouched[1]==untouched[0] && call(609,1)==0,
          "609 ignores rdi and returns system budget zero");
    check(call(610,-1)==2 && call(650,0)==2,
          "650 returns system budget type two");
    check(tables(), "570 returns every measured system and limit table word");
    int n=11; u64 buf[12][3];
    i64 r=sc6(570,-1,(i64)buf,(i64)&n,0,0,0,&f);
    check(f && r==ESRCH && n==11, "570 minus one is ESRCH without count change");
    r=sc6(570,0x7fffffff,(i64)buf,(i64)&n,0,0,0,&f);
    check(f && r==ESRCH, "570 absent id is ESRCH");
    r=sc6(570,0,(i64)buf,1,0,0,0,&f);
    check(f && r==EFAULT, "570 bad count pointer is EFAULT");
    n=1; r=sc6(570,0,1,(i64)&n,0,0,0,&f);
    check(f && r==EFAULT && n==1, "570 bad entry pointer is EFAULT without count update");
    n=-1; r=sc6(570,0,(i64)buf,(i64)&n,0,0,0,&f);
    check(f && r==EINVAL && n==-1, "570 negative count is EINVAL");
    check(call(650,-1)==-ESRCH && call(650,-2)==-ESRCH && call(650,0x7fffffff)==-ESRCH,
          "650 absent and limit ids are ESRCH");
    check(call(571,-1)==-ESRCH && call(571,0x7fffffff)==-ESRCH && call(609,0)==0,
          "571 missing id is ESRCH and leaves membership unchanged");
    /* Parent has never set membership. The child's assignment cannot change it. */
    check(spawn(1,2,0,id), "571 assignment in child survives exec");
    check(spawn(0,2,0,id), "fork copies membership and unassigned exec follows policy");
    check(spawn(1,251,0x34,id), "RFMEM child budget assignment survives exec independently");
    check(spawn(1,251,0x1030,id), "SysCore RFCFDG RFMEM spawn budget survives exec");
    check(spawn(0,2,0,id) && call(609,0)==0,
          "child assignment leaves parent identity unassigned");
    created_budgets();
    return fails;
}
