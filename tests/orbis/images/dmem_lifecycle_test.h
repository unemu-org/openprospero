#include "dmem_select.h"
/* Real fork/exec/exit regressions; all IPC waits are bounded by packet(). */
static int life_report[2],life_go[2],life_token[2],life_ack[2],life_wait[2];
static i64 life_gc;
static int life_exec_mode;
static unsigned char life_stack[65536] __attribute__((aligned(16384)));
static void life_close(int f[2]) { close_fd(f[0]);close_fd(f[1]); }

static int life_owner_exec(int report,int waitfd) {
    struct packet p={0,12,1};
    return packet(report,&p,1)&&packet(waitfd,&p,0)?0:1;
}
static int life_worker(void *unused) {
    (void)unused;
    struct packet p={0};
    if(!packet(life_token[0],&p,0)) return 1;
    struct dmem_selection selected;
    i64 fd=dmem_select(&selected,&failed),va=C(477,0,L,0x33,1,fd,p.token);
    int ok=success(va)&&vq(va,p.token,0x33)&&query(fd,selected.unit,p.token,1);
    if(ok) ok=*(volatile u64 *)va==0x13579bdf;
    p.ok=ok;
    if(!packet(life_report[1],&p,1)||!packet(life_ack[1],&p,1)) return 2;
    if(!packet(life_go[0],&p,0)) return 3;
    /* gc still pins the old owner's aspace; only live VM views survive. */
    ok &= success(S(92,life_gc,1,0))&&query(fd,selected.unit,p.token,0);
    i64 fresh=C(477,0,L,0x33,1,fd,p.token);
    int denied=error(fresh,13);
    if(!denied&&success(fresh)) S(73,fresh,L,0);
    ok &= denied;
    int done=-1;
    i64 n=batch(fd,va,p.token,&done);
    ok &= error(n,13)&&done==0;
    if(ok) ok=vq(va,p.token,0x33)&&*(volatile u64 *)va==0x13579bdf;
    ok &= success(S(6,life_gc,0,0));
    if(ok) ok=vq(va,p.token,0x33)&&*(volatile u64 *)va==0x13579bdf;
    if(va>0) ok &= success(S(73,va,L,0));
    close_fd(fd);p.ok=ok;
    /* Drop every resource before reporting; orphan exit is reaped by init. */
    life_close(life_go);life_close(life_token);life_close(life_ack);life_close(life_wait);
    close_fd(life_report[0]);
    return packet(life_report[1],&p,1)&&ok?0:4;
}
static int life_owner(void *unused) {
    (void)unused;
    life_gc=S(5,"/dev/gc",2,0);
    if(!success(life_gc)) return 1;
    i64 pid=fork_child(2,0,life_stack+sizeof(life_stack),life_worker,0);
    if(pid<=0) return 2;
    struct dmem_selection selected;
    i64 fd=dmem_select(&selected,&failed);
    struct sce_dmem_alloc_args a={0,selected.capacity,L,L,3,0};
    if(!success(S(54,fd,SCE_DMEM_ALLOCATE,&a))) return 3;
    i64 va=C(477,0,L,0x33,1,fd,a.start);
    if(!success(va)) return 4;
    *(volatile u64 *)va=0x13579bdf;
    struct packet p={a.start,10,protect(fd,a.start,pid,0x33)};
    if(!p.ok||!packet(life_token[1],&p,1)||!packet(life_ack[0],&p,0)||!p.ok) return 5;
    if(!success(S(6,life_gc,0,0))) return 7; /* only the worker retains the gc file */
    if(life_exec_mode) {
        char report[24],waitfd[24];decimal(life_report[1],report);decimal(life_wait[0],waitfd);
        char *argv[]={"dmem_share","owner",report,waitfd,0},*env[]={0};
        S(59,"/root/orbis/dmem_share",argv,env);return 6;
    }
    return 0; /* real process exit, with the worker's inherited gc still open */
}
static int life_owner_case(int exec_mode) {
    if(!pipes(life_report)||!pipes(life_go)||!pipes(life_token)||!pipes(life_ack)||!pipes(life_wait)) return 0;
    life_exec_mode=exec_mode;
    i64 pid=fork_child(2,0,life_stack+sizeof(life_stack),life_owner,0);
    struct packet p={0};
    int ok=pid>0&&packet(life_report[0],&p,0)&&p.ok;
    u64 token=p.token;
    if(exec_mode) ok &= packet(life_report[0],&p,0)&&p.phase==12&&p.ok;
    else ok &= reap(pid); /* waitpid confirms withdrawal before new-map probes */
    p=(struct packet){token,11,1};
    ok &= packet(life_go[1],&p,1)&&packet(life_report[0],&p,0)&&p.ok;
    if(exec_mode) {
        ok &= packet(life_wait[1],&p,1);
        ok &= reap(pid);
    }
    life_close(life_report);life_close(life_go);life_close(life_token);life_close(life_ack);life_close(life_wait);
    return ok;
}

static int life_race_run(int reader,int writer) {
    struct packet p={0,42,1};
    if(!packet(writer,&p,1)||!packet(reader,&p,0)) return 1;
    if(p.phase<0) return 0;
    char readfd[24],writefd[24];decimal(reader,readfd);decimal(writer,writefd);
    char *argv[]={"dmem_share","race",readfd,writefd,0},*env[]={0};
    S(59,"/root/orbis/dmem_share",argv,env);return 2;
}
static int life_race_child(void *unused) { (void)unused;return life_race_run(life_go[0],life_report[1]); }
static volatile int life_exit_ready,life_exit_go;
static int life_exit_child(void *unused) {
    (void)unused;
    __atomic_store_n(&life_exit_ready,1,__ATOMIC_RELEASE);
    while(!__atomic_load_n(&life_exit_go,__ATOMIC_ACQUIRE)) S(331,0,0,0);
    return 0;
}
static int life_grant_race(void) {
    if(!pipes(life_report)||!pipes(life_go)) return 0;
    i64 pid=fork_child(2,0,life_stack+sizeof(life_stack),life_race_child,0);
    struct packet p={0};
    int ok=pid>0&&packet(life_report[0],&p,0)&&p.ok;
    struct dmem_selection selected;
    i64 fd=dmem_select(&selected,&failed);
    struct sce_dmem_alloc_args a={0,selected.capacity,L,L,3,0};
    ok &= success(S(54,fd,SCE_DMEM_ALLOCATE,&a));
    struct sce_dmem_protect_args grant={a.start,L,pid,0x33};
    for(unsigned i=0;ok&&i<SCE_DMEM_GRANTS+8;i++) {
        ok &= success(S(54,fd,SCE_DMEM_PROTECT,&grant));
        p.phase=1;ok &= packet(life_go[1],&p,1);
        for(unsigned j=0;j<8;j++) {
            i64 n=S(54,fd,SCE_DMEM_PROTECT,&grant);
            ok &= success(n)||error(n,3);
        }
        ok &= packet(life_report[0],&p,0)&&p.ok;
    }
    p.phase=-1;ok &= packet(life_go[1],&p,1);ok &= reap(pid);
    /* RFMEM permits creating an owned child with a live allocation. Each
     * image has a distinct grant generation, while the parent keeps the pool. */
    for(unsigned i=0;ok&&i<SCE_DMEM_GRANTS+8;i++) {
        life_exit_ready=life_exit_go=0;
        pid=fork_child(251,0x10|0x20,life_stack+sizeof(life_stack),life_exit_child,0);
        int ready=0;
        if(pid>0) for(unsigned j=0;j<200000;j++) {
            if(__atomic_load_n(&life_exit_ready,__ATOMIC_ACQUIRE)) { ready=1;break; }
            S(331,0,0,0);
        }
        grant.pid=pid;
        ok &= pid>0&&ready&&success(S(54,fd,SCE_DMEM_PROTECT,&grant));
        __atomic_store_n(&life_exit_go,1,__ATOMIC_RELEASE);
        if(pid>0) {
            for(unsigned j=0;j<8;j++) {
                i64 n=S(54,fd,SCE_DMEM_PROTECT,&grant);
                ok &= success(n)||error(n,3);
            }
            ok &= reap(pid);
        }
    }
    struct sce_dmem_release_args release={a.start,L};
    ok &= success(S(54,fd,SCE_DMEM_RELEASE,&release));
    close_fd(fd);life_close(life_report);life_close(life_go);return ok;
}
