/* op-mol.75 TARGET: measured retail sequence plus explicit ASSUMED negatives.
 * Only owned memory/children. No firmware, GPU submission or console sender.
 */
#include "freebsd_test.h"
#include "memory_expect.h"
typedef unsigned int uint32_t;
typedef int int32_t;
typedef unsigned char uint8_t;
typedef u64 uint64_t;
#define __offsetof(s,f) __builtin_offsetof(s,f)
#include <compat/sce/sce_dmem.h>
#include <compat/sce/sce_vm_query.h>
#define L 0x200000UL
static unsigned char stack[65536] __attribute__((aligned(16384)));
extern i64 fork_child(i64,i64,void *,int (*)(void *),void *);
static int to[2], from[2];
static int cross_profile, peer_system;
struct packet { u64 token; int phase, ok; };
static int pipes(int fds[2]) {
    register i64 n __asm__("rax")=42; i64 second; unsigned char cf;
    __asm__ volatile("syscall; setc %2":"+a"(n),"=d"(second),"=r"(cf)::"rcx","r11","memory","cc");
    if(cf) return 0; fds[0]=n;fds[1]=second;return 1;
}
struct pollfd9 { int fd; short events,revents; };
static int packet(int fd,struct packet *p,int write) {
    struct pollfd9 poll={fd,write?4:1,0};
    i64 n=S(209,&poll,1,3000);
    if(!success(n)||n!=1||(poll.revents&(write?4:1))==0) return 0;
    n=S(write?4:3,fd,p,sizeof(*p));return success(n)&&n==sizeof(*p);
}
static int exchange(u64 token,int phase) {
    struct packet p={token,phase,0};
    return packet(to[1],&p,1)&&packet(from[0],&p,0)&&p.phase==phase&&p.ok;
}
static int vq(i64 va,u64 token,int prot) {
    struct { u64 pre;struct sce_vm_query q;u64 post; } q={.pre=17,.post=19};
    i64 n=C(572,va,0,&q.q,sizeof(q.q),0,0);
    return success(n)&&q.pre==17&&q.post==19&&q.q.start<=(u64)va&&
        q.q.end>=(u64)va+L&&q.q.offset==token&&q.q.prot==prot&&q.q.mtype==3&&q.q.flags==0x12;
}
/* READ: Query carries the selected fd unit, including after a Sony exec.
 * Foreign tokens are global; they do not select this argument. */
static int query(i64 fd,int unit,u64 token,int exists) {
    struct sce_dmem_type_args t={.token=token};struct sce_dmem_info i={0};
    struct sce_dmem_query_args q={.container=unit,.token=token,.info=(u64)&i,.size=sizeof(i)};
    i64 n=S(54,fd,SCE_DMEM_GET_TYPE,&t);
    int ok=exists ? success(n)&&t.start<=token&&t.end>=token+L&&t.type==3 : error(n,2);
    n=S(54,fd,SCE_DMEM_QUERY,&q);
    return ok&&(exists ? success(n)&&i.start<=token&&i.end>=token+L&&i.type==3 : error(n,13));
}
static i64 batch(i64 fd,i64 va,u64 token,int *done) {
    struct sce_dmem_batch_entry e={va,token,L,0x33,{0xaa,0xbb,0xcc},0};
    return C(548,fd,0x10,&e,1,done,0);
}
static int protect(i64 fd,u64 token,int pid,unsigned prot) {
    struct sce_dmem_protect_args p={token,L,pid,prot};
    return success(S(54,fd,SCE_DMEM_PROTECT,&p));
}
static int reap(i64 pid);
static int plain_child(void *unused) { (void)unused;return 0; }
static void decimal(u64 n,char *s) {
    char tmp[24];unsigned i=0,j=0;do { tmp[i++]='0'+n%10;n/=10; } while(n);
    while(i) s[j++]=tmp[--i];s[j]=0;
}
static u64 number(const char *s) { u64 n=0;while(*s) n=n*10+*s++-'0';return n; }
static int exec_child(int writefd,u64 token) {
    struct dmem_selection selected;
    i64 fd=dmem_select(&selected,&failed),va=C(477,0,L,0,0x1002,-1,0);
    int ok=success(va),done=-1;
    i64 n=batch(fd,va,token,&done);
    ok &= error(n,13)&&done==0&&query(fd,selected.unit,token,1);
    if(va>0) S(73,va,L,0);close_fd(fd);
    struct packet p={token,9,ok};
    return packet(writefd,&p,1)?0:1;
}
static int child(void *unused) {
    (void)unused;(void)same;
    struct dmem_selection selected;
    i64 fd=dmem_select(&selected,&failed),va=-1;int done,ok;
    if(!success(fd)) return 1;
    i64 ptype=S(610,-1,0,0);
    struct packet ready={selected.unit,-1,success(ptype)&&ptype==(peer_system?2:0)&&
        memory_profile_matches(peer_system)};
    if(!packet(from[1],&ready,1)) return 1;
    for(unsigned attempts=0;attempts<12;attempts++) {
        struct packet p;
        if(!packet(to[0],&p,0)) return 2;
        ok=1;
        if(p.phase==0) {
            if(va>0) ok=success(S(73,va,L,0));
            va=C(477,0,L,0,0x1002,-1,0);ok &= success(va)&&query(fd,selected.unit,p.token,1);
            done=-1; i64 n=batch(fd,va,p.token,&done);
            ok &= error(n,13)&&done==0; /* reservation survives failed map */
            struct sce_dmem_protect_args grant={p.token,L,0,0x33};
            ok &= error(S(54,fd,SCE_DMEM_PROTECT,&grant),13);
            grant.pid=(int)S(39,0,0,0);
            /* A title cannot target its parent. A listed peer can target it,
             * but cannot grant a range owned by that parent's aspace. */
            ok &= error(S(54,fd,SCE_DMEM_PROTECT,&grant),peer_system?13:1);
        } else if(p.phase==1||p.phase==6) {
            done=-1;i64 n=batch(fd,va,p.token,&done);
            ok=success(n)&&n==va&&done==1&&vq(va,p.token,0x33)&&query(fd,selected.unit,p.token,1);
            if(ok) { ok=*(volatile u64 *)va==0x12345678;*(volatile u64 *)va=0xabcdef; }
            /* A copying fork with foreign direct metadata must fail closed. */
            if(p.phase==1) {
                i64 copied=fork_child(2,0,stack+sizeof(stack),plain_child,0);
                ok &= copied==-16;
                if(copied>0) { S(37,copied,9,0);reap(copied); }
            }
        } else if(p.phase==2) {
            ok=vq(va,p.token,0x33)&&success(S(74,va,L,0x33))&&vq(va,p.token,0x33);
            /* Downgraded grant cannot authorize a fresh RW map. */
            done=-1;i64 n=batch(fd,va,p.token,&done);
            ok &= error(n,13)&&done==0&&vq(va,p.token,0x33);
        } else if(p.phase==3) {
            done=-1;i64 n=batch(fd,va,p.token,&done);
            ok=error(n,13)&&done==0&&vq(va,p.token,0x33);
        } else if(p.phase==4) {
            ok=success(S(73,va,L,0));va=C(477,0,L,0,0x1002,-1,0);ok &= success(va);
        } else if(p.phase==5) {
            ok=query(fd,selected.unit,p.token,0);
        } else if(p.phase==7) {
            /* ASSUMED retained backing after owner release, still queryable by VA. */
            ok=vq(va,p.token,0x33)&&query(fd,selected.unit,p.token,0);
            if(ok) ok=*(volatile u64 *)va==0xabcdef;
        } else if(p.phase==9) {
            if(va>0) S(73,va,L,0);close_fd(fd);
            char writer[24],token[24];decimal(from[1],writer);decimal(p.token,token);
            char *args[]={"dmem_share","exec",writer,token,0},*env[]={0};
            S(59,"/root/orbis/dmem_share",args,env);
            return 7;
        } else if(p.phase==8) {
            ok=success(S(73,va,L,0));close_fd(fd);p.ok=ok;
            return packet(from[1],&p,1)?0:3;
        } else return 4;
        p.ok=ok;
        if(!packet(from[1],&p,1)) return 5;
    }
    return 6;
}
/* Exec before the owner allocates: the ready packet confirms the new image
 * and grant generation. Both directions run the complete sharing protocol. */
static int start_child(void *unused) {
    (void)unused;
    close_fd(to[1]);close_fd(from[0]);
    if(cross_profile) {
        char reader[24],writer[24];decimal(to[0],reader);decimal(from[1],writer);
        const char *path=peer_system?"/system/sys/SceSysCore.elf":"/root/orbis/dmem_share";
        const char *args[]={path,"peer",reader,writer,peer_system?"system":"title",0},*env[]={0};
        S(59,path,args,env);return 8;
    }
    return child(0);
}
static int reap(i64 pid) {
    int status=-1;
    for(unsigned i=0;i<100;i++) {
        i64 n=C(7,pid,&status,1,0,0,0);
        if(success(n)&&n==pid) return status==0;
        struct fb_time delay={0,10000000};S(240,&delay,0,0);
    }
    S(37,pid,9,0);
    for(unsigned i=0;i<100;i++) {
        if(C(7,pid,&status,1,0,0,0)==pid&&!failed) return 0;
        struct fb_time delay={0,10000000};S(240,&delay,0,0);
    }
    return 0;
}
#include "dmem_lifecycle_test.h"
int main(long *ap) {
    char **argv=(char **)(ap+1);
    if(ap[0]==5 && argv[1][0]=='p') {
        to[0]=number(argv[2]);from[1]=number(argv[3]);
        peer_system=argv[4][0]=='s';
        return child(0);
    }
    if(ap[0]==4) {
        if(argv[1][0]=='o') return life_owner_exec(number(argv[2]),number(argv[3]));
        if(argv[1][0]=='r') return life_race_run(number(argv[2]),number(argv[3]));
        return exec_child(number(argv[2]),number(argv[3]));
    }
    cross_profile=ap[0]==2;
    int system=cross_profile && argv[1][0]=='s';
    peer_system=cross_profile && !system;
    check(memory_profile_matches(system),"dmem_share owner selects expected profile");
    i64 owner_type=S(610,-1,0,0);
    check(success(owner_type)&&owner_type==(system?2:0),"dmem_share owner policy matches invocation mode");
    check(life_grant_race(),"dmem_share real exec and exit races do not exhaust grant slots");
    check(life_owner_case(0),"dmem_share real owner exit withdraws tokens despite inherited gc fd and preserves old view");
    check(life_owner_case(1),"dmem_share real owner exec withdraws tokens despite inherited gc fd and preserves old view");
    if(failures) return 1;
    if(!pipes(to)||!pipes(from)) return 1;
    i64 pid=fork_child(2,0,stack+sizeof(stack),start_child,0);
    check(pid>0,"dmem_share two independent processes fork before allocation");
    if(pid<=0) return 1;
    close_fd(to[0]);close_fd(from[1]);
    struct packet ready={0};
    int peer_ready=packet(from[0],&ready,0)&&ready.phase==-1&&ready.ok&&
        ready.token==(u64)memory_expected[peer_system].unit;
    check(peer_ready,"dmem_share peer selects expected profile before grants");
    if(!peer_ready) { S(37,pid,9,0);reap(pid);return 1; }
    struct dmem_selection selected;
    i64 fd=dmem_select(&selected,&failed);
    struct sce_dmem_alloc_args a={0,selected.capacity,L,L,3,0};
    check(success(S(54,fd,SCE_DMEM_ALLOCATE,&a)),"dmem_share allocate owned type 3");
    if(failures) { S(37,pid,9,0);reap(pid);return 1; }
    u64 token=a.start;
    i64 va=C(477,0,L,0x33,1,fd,token);
    check(success(va)&&vq(va,token,0x33),"dmem_share owner direct query verifies RW view");
    if(!failures) *(volatile u64 *)va=0x12345678;
    i64 ptype=S(610,-1,0,0);
    struct sce_dmem_transfer_args tr={token,L,ptype,0};
    check(success(S(54,fd,SCE_DMEM_TRANSFER,&tr))&&success(S(54,fd,SCE_DMEM_TRANSFER,&tr)),
        "dmem_share repeated own-class transfer succeeds");
    tr.selector=(ptype+1)%4;
    check(error(S(54,fd,SCE_DMEM_TRANSFER,&tr),45),"dmem_share cross-class transfer refused (ASSUMED)");
    check(protect(fd,token,0,0)&&vq(va,token,0x33),"dmem_share default deny leaves owner unaffected");
    check(exchange(token,0),"dmem_share child before grant gets EACCES and global queries succeed");
    check(protect(fd,token,pid,0x33)&&exchange(token,1),"dmem_share map-time grants across processes");
    check(vq(va,token,0x33)&&*(volatile u64 *)va==0xabcdef,"dmem_share coherent shared bytes");
    check(protect(fd,token,pid,0x11)&&exchange(token,2),"dmem_share downgrade leaves existing mapping and mprotect authority");
    check(protect(fd,token,pid,0)&&exchange(token,3),"dmem_share revoke refuses remap and preserves old mapping");
    check(exchange(token,4),"dmem_share child unmaps");
    struct sce_dmem_release_args rel={token,L};
    check(success(S(54,fd,SCE_DMEM_RELEASE,&rel))&&query(fd,selected.unit,token,0)&&exchange(token,5),
        "dmem_share parent release invalidates token globally");
    /* No foreign view remains: coordinates are reusable, grants are not. */
    a=(struct sce_dmem_alloc_args){0,selected.capacity,L,L,3,0};
    check(success(S(54,fd,SCE_DMEM_ALLOCATE,&a))&&a.start==token&&exchange(token,0),
        "dmem_share unmapped token reused without stale grant authority");
    token=a.start;va=C(477,0,L,0x33,1,fd,token);
    int verified=success(va)&&vq(va,token,0x33);
    check(verified,"dmem_share lifetime allocation owner mapping verified");
    if(verified) *(volatile u64 *)va=0x12345678;
    check(protect(fd,token,pid,0x33)&&exchange(token,6),"dmem_share lifetime child maps new owned allocation");
    rel=(struct sce_dmem_release_args){token,L};
    check(success(S(54,fd,SCE_DMEM_RELEASE,&rel))&&exchange(token,7),
        "dmem_share release retains existing foreign backing (ASSUMED)");
    a=(struct sce_dmem_alloc_args){0,selected.capacity,L,L,3,0};
    check(success(S(54,fd,SCE_DMEM_ALLOCATE,&a))&&a.start!=token,
        "dmem_share exec allocation owned by parent respects released-token quarantine");
    token=a.start;
    int exec_ok=protect(fd,token,pid,0x33)&&exchange(token,9);
    int reaped=reap(pid);
    check(exec_ok&&reaped,"dmem_share Sony exec invalidates image-bound grant with same PID");
    rel=(struct sce_dmem_release_args){token,L};
    check(success(S(54,fd,SCE_DMEM_RELEASE,&rel)),"dmem_share exec allocation released");
    check(reaped,"dmem_share bounded cleanup reaps only own child");
    close_fd(to[1]);close_fd(from[0]);close_fd(fd);
    return failures;
}
