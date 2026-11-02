/* ADR-013: own Orbis parent, own native child, raw syscalls only. */
#include "mmap_probe.h"
#include "dmem_select.h"
#define RFPROC 0x10
#define RFMEM 0x20
#define RFFDG 4
#define RFCFDG 0x1000
#define ECHILD 10
#define EBUSY 16
#define NOTE_EXIT 0x80000000U
#define NOTE_EXEC 0x20000000U
#define EVFILT_PROC (-5)
#define MOD "/root/orbis/dynlib/testmod.prx"

struct kev { u64 ident; short filter; unsigned short flags; unsigned fflags; i64 data; u64 udata; };
struct child_args { int pipefd, shared, handle, wait, stress; };
static unsigned char child_stack[65536] __attribute__((aligned(16384)));
static unsigned char mutator_stack[65536] __attribute__((aligned(16384)));
static volatile int go, shared_result, stress_round, stress_seen, stop, mutator_error;
static volatile i64 mutator_done;
static i64 mutator_tid;
static int exits_seen, signals_seen;	/* wait4 statuses matched so far */
static u64 test_page;
extern i64 fork_child(i64 nr, i64 flags, void *stack, int (*entry)(void *), void *arg);

/* Diagnostic line for a failed check; never starts with "ok" or "FAIL". */
static void note(const char *what, i64 v) {
    char b[19]; u64 x=(u64)v;
    b[0]='0'; b[1]='x';
    for(int i=0;i<16;i++) { unsigned d=(x>>(60-4*i))&15; b[2+i]=(char)(d<10?'0'+d:'a'+d-10); }
    b[18]=0;
    out("# "); out(what); out(" "); out(b); out("\n");
}
/* Orbis record size 1096 (t2_syscore_threads); native-derived ki_ssize
 * (pages, from vm_ssize) at 296. Read through kern.proc.pid.<pid>. */
static i64 parent_ssize;
static i64 evf_id;	/* the parent's event flag; ADR-013 point 3: never the child's */
static i64 stack_pages(void) {
    static union { u64 align; unsigned char b[1096]; } kp;
    int f, mib[4]={1,14,1,0};
    mib[3]=(int)sc6(20,0,0,0,0,0,0,&f);
    u64 len=sizeof(kp);
    sc6(202,(i64)mib,4,(i64)kp.b,(i64)&len,0,0,&f);
    if(f || len!=sizeof(kp) || *(int *)kp.b!=1096 || *(int *)(kp.b+72)!=mib[3]) return -1;
    return *(i64 *)(kp.b+296);
}
/* FreeBSD COMPAT10 pipe (42) returns its two descriptors in rax and rdx. */
static int pipe_pair(int fds[2]) {
    i64 nr=42, second=0;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1" : "+a"(nr), "=qm"(carry), "+d"(second)
                     : : "rcx","r11","r8","r9","r10","memory","cc");
    if(carry) return 0;
    fds[0]=(int)nr; fds[1]=(int)second;
    return 1;
}
static void yield(void) { int f; sc6(331, 0, 0, 0, 0, 0, 0, &f); }
static void closefd(int fd) { int f; sc6(6, fd, 0, 0, 0, 0, 0, &f); }
static int load(void) {
    int f, h=-1;
    sc6(594, (i64)MOD, 0, (i64)&h, 0, 0, 0, &f);
    return f ? -1 : h;
}
static int unload(int h) { int f; sc6(595,h,0,0,0,0,0,&f); return !f; }
static unsigned refs(int h) {
    union { u64 align; unsigned char b[0x1a8]; } info;
    int f;
    info.align=sizeof(info);
    sc6(608,h,1,(i64)&info,0,0,0,&f);
    return f ? 0 : *(unsigned *)(info.b+0x1a4);
}
static int symbols(int required) {
    int f, handles[256], found=required<0;
    u64 count=0, addr=0;
    sc6(592,(i64)handles,256,(i64)&count,0,0,0,&f);
    if(f || !count || count>256 || handles[0]!=0) return 0;
    for(u64 i=1;i<count;i++) {
        sc6(591,handles[i],(i64)"testmod_add",(i64)&addr,0,0,0,&f);
        struct map_info m;
        if(f || !addr || !map_info(addr,1,&m) || !(m.prot&PROT_EXEC) ||
           ((int (*)(int,int))addr)(2,3)!=5) return 0;
        if(handles[i]==required) found=1;
    }
    return found;
}
static int child_entry(void *arg) {
    struct child_args *a=arg;
    int f;
    char token;
    if(a->shared) {
        while(!__atomic_load_n(&go,__ATOMIC_ACQUIRE)) yield();
    } else if(a->pipefd>=0) {
        i64 r=sc6(3,a->pipefd,(i64)&token,1,0,0,0,&f);
        if(f || r!=1) return 70;
    }
    if(!symbols(a->handle)) return 71;
    if(test_page) {
        /* A copied private page is copy-on-write here: check access, not map flags. */
        struct map_info m;
        if(!map_info(test_page,PAGE16,&m) || m.prot!=3 || m.type==GUARD_TYPE ||
           *(volatile unsigned char *)test_page!=0x37) return 75;
        if(!a->shared && !a->stress) *(volatile unsigned char *)test_page=0x99;
    }
    /* Kernel-object handle tables start empty in every child (ADR-013 point 3). */
    if(!a->stress && evf_id>0) {
        i64 r=sc6(544,evf_id,1,0,0,0,0,&f);
        if(!f || r!=3) return 77;
    }
    /* The fixed Sony stack has no grow-down entry; the fork handler keeps
     * the parent's stack accounting in the copied vmspace. */
    if(!a->shared && !a->stress && (parent_ssize<=0 || stack_pages()!=parent_ssize)) return 76;
    if(!a->shared && !a->stress && a->handle>=0 &&
       (!unload(a->handle) || refs(a->handle)!=1)) return 72;
    /* Failure before VM replacement must leave inherited state usable. */
    char *badargs[]={"absent",0}, *env[]={0};
    i64 r=sc6(59,(i64)"/root/orbis/no-fork-image",(i64)badargs,(i64)env,0,0,0,&f);
    if(!f || r!=2 || !symbols(a->handle)) return 73;
    if(a->shared) __atomic_store_n(&shared_result,1,__ATOMIC_RELEASE);
    char *args[]={"fork_native",a->wait?"signal":"exit",0};
    sc6(59,(i64)"/root/orbis/fork_native",(i64)args,(i64)env,0,0,0,&f);
    return 74;
}
/* kern.proc.appinfo.<pid> (Sony MIB 1.14.35): 72 bytes for an Orbis process. */
static int appinfo_zero(i64 pid) {
    int mib[4]={1,14,35,(int)pid}, f;
    unsigned char info[72];
    u64 len=sizeof(info);
    for(u64 i=0;i<len;i++) info[i]=0xee;
    sc6(202,(i64)mib,4,(i64)info,(i64)&len,0,0,&f);
    if(f || len!=sizeof(info)) return 0;
    for(u64 i=0;i<len;i++) if(info[i]) return 0;
    return 1;
}
static int child_identity_ok;
static int wait_status(i64 pid, int wanted) {
    int f,status=-1;
    i64 r=sc6(7,pid,(i64)&status,0,0,0,0,&f);
    if(!f && r==pid && status==wanted) {
        if(status==(23<<8)) exits_seen++;
        if(status==15) signals_seen++;
        return 1;
    }
    note("wait4 pid",pid); note("wait4 result",f?-r:r); note("wait4 status",status);
    return 0;
}
static int events(int kq, unsigned wanted, i64 pid) {
    int f;
    unsigned seen=0;
    const i64 timeout[2]={5,0};
    for(int i=0;i<4 && (seen&wanted)!=wanted;i++) {
        struct kev e;
        i64 n=sc6(363,kq,0,0,(i64)&e,1,(i64)timeout,&f);
        if(f || n!=1 || e.ident!=(u64)pid || e.filter!=EVFILT_PROC || (e.flags&0x4000)) {
            note("kevent result",f?-n:n); note("kevent seen",seen);
            return 0;
        }
        seen|=e.fflags;
    }
    if((seen&wanted)!=wanted) note("kevent incomplete",seen);
    return (seen&wanted)==wanted;
}
/* FreeBSD sigset and siginfo prefix (signo, errno, code, pid), as in freebsd_state.c. */
struct sigset9 { unsigned bits[4]; };
struct info9 { int signo, err, code, pid; unsigned uid; int status; void *addr; u64 value; char pad[40]; };
#define SIGUSR1_BIT (1U<<29)
/* native_signal: the native child sends SIGUSR1 to this Orbis parent (blocked
 * here, consumed with 345) and then dies by its own SIGTERM. 37 stays missing
 * in Orbis until Sony signal return exists, so the parent never calls kill. */
static int spawn(i64 nr, int flags, int h, int native_signal) {
    int f, pipefd[2]={-1,-1}, shared=(nr==66 || (flags&RFMEM));
    struct child_args a={-1,shared,h,native_signal,0};
    struct sigset9 usr1={{SIGUSR1_BIT,0,0,0}}, old={{0}};
    if(native_signal) { sc6(340,1,(i64)&usr1,(i64)&old,0,0,0,&f); if(f) return 0; }
    if(!shared) {
        if(!pipe_pair(pipefd)) { note("pipe failed",0); return 0; }
        a.pipefd=pipefd[0];
    }
    go=shared_result=0;
    i64 pid=fork_child(nr,flags,child_stack+sizeof(child_stack),child_entry,&a);
    if(pid<0) { note("fork_child error",-pid); if(!shared) { closefd(pipefd[0]);closefd(pipefd[1]); } return 0; }
    int kq=sc6(362,0,0,0,0,0,0,&f);
    int ok=!f;
    if(!ok) kq=-1;
    if(ok) {
        struct kev k={(u64)pid,EVFILT_PROC,1|0x20,NOTE_EXEC|NOTE_EXIT,0,0};
        sc6(363,kq,(i64)&k,1,0,0,0,&f);
        ok=!f;
    }
    if(shared) {
        /* The RFMEM child exists before this first module load. It sees
         * this new object through the common aspace before it execs. */
        if(nr!=66) { int fresh=load(); if(fresh<0) ok=0; else a.handle=fresh; }
        __atomic_store_n(&go,1,__ATOMIC_RELEASE);
    } else {
        /* Before the token the copy child is still the Orbis image: its
         * identity was published by the fork handler, not by an exec. */
        child_identity_ok |= appinfo_zero(pid) && appinfo_zero(sc6(20,0,0,0,0,0,0,&f));
        char token='G';
        sc6(4,pipefd[1],(i64)&token,1,0,0,0,&f); ok&=!f;
        closefd(pipefd[0]);closefd(pipefd[1]);
    }
    if(ok) ok &= events(kq,NOTE_EXEC|NOTE_EXIT,pid);
    ok &= wait_status(pid,native_signal?15:23<<8);
    if(shared) ok &= shared_result==1;
    if(native_signal) {
        struct info9 info={0};
        const i64 zero[2]={0,0};
        i64 r=sc6(345,(i64)&usr1,(i64)&info,(i64)zero,0,0,0,&f);
        if(f || r!=30 || info.signo!=30 || info.pid!=pid) {
            note("sigtimedwait result",f?-r:r); note("siginfo pid",info.pid);
            ok=0;
        }
        sc6(340,3,(i64)&old,0,0,0,0,&f);
    }
    if(kq>=0) closefd(kq);
    return ok;
}
/* A Sony child that dies by its own SIGTERM (432 thr_self, 433 thr_kill). */
static int dying_child(void *arg) {
    int f; i64 tid=0;
    (void)arg;
    sc6(432,(i64)&tid,0,0,0,0,0,&f);
    if(!f) sc6(433,tid,15,0,0,0,0,&f);
    for(;;) yield();
}
static int signal_death(int shared) {
    i64 pid=fork_child(shared?251:2,0x1030,child_stack+sizeof(child_stack),dying_child,0);
    return pid>0 && wait_status(pid,15);
}
static int no_child(void) {
    int f,status=0;
    i64 r=sc6(7,-1,(i64)&status,1,0,0,0,&f);
    return f && r==ECHILD;
}
static void errors(void) {
    int f,ok=1;
    const int bad[]={0,RFPROC,RFMEM,RFPROC|RFFDG|RFCFDG,RFPROC|0x4000};
    for(u64 i=0;i<sizeof(bad)/sizeof(*bad);i++) {
        i64 r=sc6(251,bad[i],0,0,0,0,0,&f);
        ok &= f && r==EINVAL && no_child();
    }
    check(ok,"rfork unsupported flags return EINVAL and create no child");
    struct dmem_selection selected;
    int fd=dmem_select(&selected,&f);
    struct alloc {u64 start,end,len,align;unsigned type,pad;} a={0,selected.capacity,PAGE16,PAGE16,0,0};
    if(f) {check(0,"copying fork with live dmem returns EBUSY and no child");return;}
    sc6(54,fd,0xc0288001UL,(i64)&a,0,0,0,&f);
    ok=!f;
    i64 r=sc6(2,0,0,0,0,0,0,&f);
    if(!f && !r) sys_exit(89);
    ok &= f && r==EBUSY && no_child();
    check(ok,"copying fork with live dmem returns EBUSY and no child");
    struct release {u64 start,len;} rel={a.start,a.len};
    sc6(54,fd,0x80108002UL,(i64)&rel,0,0,0,&f); closefd(fd);
    fd=sc6(653,0,0,0,0,0,0,&f);
    if(f) {check(0,"copying fork with pool reservation returns EBUSY and no child");return;}
    i64 va=sc6(477,0,0x10000,0x33,1,fd,0,&f);
    ok=!f;
    r=sc6(2,0,0,0,0,0,0,&f);
    if(!f && !r) sys_exit(89);
    ok &= f && r==EBUSY && no_child();
    check(ok,"copying fork with pool reservation returns EBUSY and no child");
    if(va>0) unmap(va,0x10000);
    closefd(fd);
}
static void mutator(void *arg) {
    int f,last=0;
    (void)arg;
    while(!__atomic_load_n(&stop,__ATOMIC_ACQUIRE)) {
        int round=__atomic_load_n(&stress_round,__ATOMIC_ACQUIRE);
        if(round==last) {yield();continue;}
        __atomic_store_n(&stress_seen,round,__ATOMIC_RELEASE);
        for(int i=0;i<3;i++) {
            int h=load();
            if(h<0 || !unload(h)) mutator_error=1;
        }
        last=round;
    }
    sc6(431,(i64)&mutator_done,0,0,0,0,0,&f);
    for(;;) yield();
}
static i64 now_seconds(void) {
    i64 ts[2]={0,0}; int f;
    sc6(232,4,(i64)ts,0,0,0,0,&f);	/* CLOCK_MONOTONIC */
    return f ? -1 : ts[0];
}
static int exists(const char *path) {
    int f;
    i64 fd=sc6(5,(i64)path,0,0,0,0,0,&f);
    if(f) return 0;
    closefd((int)fd);
    return 1;
}
/* Rounds go on until the runner creates stop_path (it saw both the gate sleep
 * and fork1's SINGLE_BOUNDARY in DTrace) or STRESS_LIMIT seconds pass. Both
 * events depend on timing; the runner reports the one it did not see. The
 * first 32 rounds load fresh module objects; later rounds hold one reference
 * so load/unload only count references and the object table stays bounded. */
#define STRESS_FRESH 32
#define STRESS_LIMIT 60
static int stress(const char *stop_path) {
    struct param {void (*entry)(void *);void *arg,*stack;u64 stack_size;void *tls;u64 tls_size;
                  volatile i64 *child_tid,*parent_tid;int flags;void *rtp,*spare[3];};
    struct param p={.entry=mutator,.stack=mutator_stack,.stack_size=sizeof(mutator_stack),
                    .child_tid=&mutator_tid,.parent_tid=&mutator_tid};
    int f,ok=1,held=-1,i;
    i64 start=now_seconds();
    if(start<0 || !stop_path) return 1;
    sc6(455,(i64)&p,sizeof(p),0,0,0,0,&f);
    if(f) return 1;
    for(i=1;;i++) {
        if(i>STRESS_FRESH && (exists(stop_path) || now_seconds()-start>=STRESS_LIMIT)) break;
        if(i==STRESS_FRESH+1 && (held=load())<0) ok=0;
        __atomic_store_n(&stress_round,i,__ATOMIC_RELEASE);
        while(__atomic_load_n(&stress_seen,__ATOMIC_ACQUIRE)!=i) yield();
        struct child_args a={-1,0,-1,0,1};
        i64 pid=fork_child(2,0,child_stack+sizeof(child_stack),child_entry,&a);
        if(pid<0 || !wait_status(pid,23<<8)) ok=0;
    }
    __atomic_store_n(&stop,1,__ATOMIC_RELEASE);
    while(!__atomic_load_n(&mutator_done,__ATOMIC_ACQUIRE)) yield();
    if(held>=0 && !unload(held)) ok=0;
    note("fork stress rounds",i-1);
    check(ok && !mutator_error,"copying fork during module mutation inherits symbols with matching VM mappings");
    return fails;
}
/* ASSUMED ADR-013 amendment: copying fork copies the flexible charge,
 * then each aspace accounts independently. No live dmem or pool state. */
static int flexible_available(u64 *available) {
    const char *name="vm.budgets.mlock_avail";
    int meta[2]={0,3}, oid[24], f;
    u64 len=sizeof(oid);
    sc6(202,(i64)meta,2,(i64)oid,(i64)&len,(i64)name,slen(name),&f);
    if(f || len!=8) return 0;
    len=8;
    sc6(202,(i64)oid,2,(i64)available,(i64)&len,0,0,&f);
    return !f && len==8;
}
static void flexible_fork(void) {
    int f,ok;
    u64 before=0, charged=0, after=0;
    ok=flexible_available(&before);
    u64 addr=mm(0,PAGE16,3,MAP_ANON|MAP_PRIVATE,&f);
    check(ok && !f && flexible_available(&charged) && charged+PAGE16==before,
          "title anonymous map charges before copying fork");
    if(f) return;
    i64 pid=sc6(2,0,0,0,0,0,0,&f);
    if(!f && pid==0) {
        ok=flexible_available(&after) && after==charged;
        sc6(73,addr,PAGE16,0,0,0,0,&f);
        ok &= !f && flexible_available(&after) && after==before;
        u64 own=mm(0,2*PAGE16,3,MAP_ANON|MAP_PRIVATE,&f);
        ok &= !f && flexible_available(&after) && after+2*PAGE16==before;
        if(!f) sc6(73,own,2*PAGE16,0,0,0,0,&f);
        sys_exit(ok?23:88);
    }
    ok=!f && pid>0 && wait_status(pid,23<<8);
    ok &= flexible_available(&after) && after==charged;
    check(ok,"ASSUMED copying fork copies charge; child map/unmap leaves parent ledger independent");
    unmap(addr,PAGE16);
    check(flexible_available(&after) && after==before,"parent unmap independently refunds copied charge");
}
int main(long *ap) {
    char **argv=(char **)(ap+1);
    if(*ap>1 && argv[1][0]=='s') return stress(*ap>2 ? argv[2] : 0);
    int f;
    flexible_fork();
    (void)mapping; /* shared helper header; this fixture checks access only */
    parent_ssize=stack_pages();
        test_page=mm(0,PAGE16,3,MAP_ANON|0x2000,&f);
    if(f) return 1;
    *(volatile unsigned char *)test_page=0x37;
    evf_id=sc6(538,(i64)"OpForkEvf",0x21,0,0,0,0,&f);
    if(f) evf_id=0;
    int h=load();
    int loaded=h>=0 && load()==h && refs(h)==2;
    check(loaded,"fork fixture loads own module twice");
    if(!loaded) return 1;
    check(spawn(2,0,h,0),"2 copying fork inherits dynlib and executes native ELF");
    check(refs(h)==2 && symbols(h) && *(volatile unsigned char *)test_page==0x37,"copy child unload and native exec leave parent module references intact");
    check(evf_id>0 && !sc6(544,evf_id,1,0,0,0,0,&f) && !f,
          "fork children start with empty Sony handle tables; the parent's event flag stays usable");
    check(child_identity_ok,"fork child carries Sony identity before exec (appinfo of child and parent)");
    check(unload(h) && unload(h),"parent retires initial module before shared child starts");
    check(spawn(251,0x1030,-1,0),"251 rfork 0x1030 shares modules until native exec");
    h=load();
    check(h>=0 && symbols(h),"59 execve reaches native FreeBSD ELF and preserves parent state");
    /* vfork suspends the parent, so its child cannot await a parent token. */
    struct child_args a={-1,0,-1,0,1};
    i64 pid=fork_child(66,0,child_stack+sizeof(child_stack),child_entry,&a);
    check(pid>0 && wait_status(pid,23<<8),"66 vfork child uses its own stack and executes native ELF");
    check(spawn(2,0,h,1),"native child signals its Orbis parent and dies by SIGTERM after NOTE_EXEC");
    /* By now: native exits (status 23 << 8) and a native SIGTERM death (15). */
    check(exits_seen>=3 && signals_seen>=1 && no_child(),
          "7 wait4 returns native child status and signal death");
    check(signal_death(0) && signal_death(1) && symbols(h),
          "copy and RFMEM Sony signal death preserve parent address space");
    const int supported[]={RFPROC|RFFDG,RFPROC|RFCFDG,RFPROC|RFMEM,RFPROC|RFMEM|RFFDG};
    int ok=1;
    for(u64 i=0;i<sizeof(supported)/sizeof(*supported);i++) {
        struct child_args plain={-1,0,-1,0,1};
        pid=fork_child(251,supported[i],child_stack+sizeof(child_stack),child_entry,&plain);
        ok &= pid>0 && wait_status(pid,23<<8);
        /* Copying children write only their private page; a shared child
         * can write this page, so restore it after it has exited. */
        *(volatile unsigned char *)test_page=0x37;
    }
    check(ok,"rfork accepts process creation with shared VM or copied or cleared descriptors");
    errors();
    unmap(test_page,PAGE16);
    return fails;
}
