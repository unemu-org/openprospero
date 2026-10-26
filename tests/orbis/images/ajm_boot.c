/* Own Sony AJM idle boot probe. No compressed data or decode execution. */
#include "freebsd_test.h"
typedef unsigned int uint32_t;
typedef u64 uint64_t;
#include <compat/orbis/dev/ajm/ajm.h>
#include "shm_pages.h"
static i64 fd;
static unsigned char stack[65536] __attribute__((aligned(16384)));
extern i64 fork_child(i64,i64,void *,int (*)(void *),void *);
static i64 io(i64 f,u64 command,void *p) { return S(54,f,command,p); }
static void fill(struct orbis_ajm_request *r,uint32_t module) {
    unsigned char *p=(void *)r;for(unsigned i=0;i<sizeof(*r);i++) p[i]=0xa5;
    r->module=module;
}
static int request(i64 f,u64 command,uint32_t module,uint32_t result) {
    struct orbis_ajm_request r,before;fill(&r,module);before=r;
    i64 rc=io(f,command,&r);before.result=result;
    return success(rc) && same(&r,&before,sizeof(r));
}
static int child(void *shared) {
    struct orbis_ajm_request r;fill(&r,1);
    i64 rc=io(fd,ORBIS_AJM_REGISTER,&r);
    return shared ? !(success(rc) && r.result==ORBIS_AJM_REGISTERED) : !error(rc,1);
}
static int execute(void *native) {
    char *sony_args[]={"ajm_boot","inherited",0},*native_args[]={"ajm_boot_native","inherited",0},*env[]={0};
    S(59,native ? "/root/orbis/ajm_boot_native" : "/root/orbis/ajm_boot",native ? native_args : sony_args,env);
    return 1;
}
static int waited(i64 pid) {
    int status=-1;return pid>0 && C(7,pid,&status,0,0,0,0)==pid && !failed && status==0;
}
int main(long *ap) {
    struct orbis_ajm_request r,before;
    if(ap[0]>1) {fill(&r,1);return !error(io(3,ORBIS_AJM_REGISTER,&r),1);}
    fd=S(5,"/dev/ajm",0,0);
    check(fd==3,"ajm_boot Sony read-only open creates context");
    if(failures) return 1;
    check(request(fd,ORBIS_AJM_REGISTER,1,0),"ajm_boot Audiodec type 1 module 1 exact result width");
    check(request(fd,ORBIS_AJM_REGISTER,0,0),"ajm_boot Audiodec type 2 module 0 exact result width");
    check(request(fd,ORBIS_AJM_REGISTER,1,ORBIS_AJM_REGISTERED),"ajm_boot duplicate registration has coherent library status");
    check(waited(fork_child(2,0,stack+sizeof(stack),child,0)),"ajm_boot copying fork refuses inherited context");
    check(waited(fork_child(251,0x34,stack+sizeof(stack),child,(void *)1)),"ajm_boot RFMEM retains shared registration");
    check(waited(fork_child(2,0,stack+sizeof(stack),execute,0)),"ajm_boot Sony exec invalidates inherited context");
    check(waited(fork_child(2,0,stack+sizeof(stack),execute,(void *)1)),"ajm_boot native exec refuses inherited context");
    const u64 commands[]={ORBIS_AJM_FINALIZE,ORBIS_AJM_REGISTER,ORBIS_AJM_UNREGISTER};
    for(unsigned i=0;i<3;i++) {
        fill(&r,1);before=r;
        check(error(io(fd,commands[i]^0x10000,&r),25) && same(&r,&before,sizeof(r)) &&
              error(io(fd,commands[i]^0x40000000,&r),25) && same(&r,&before,sizeof(r)),
              "ajm_boot altered size and direction refused without output");
        check(error(io(fd,commands[i],(void *)1),14),"ajm_boot bad inline pointer faults");
    }
    const uint32_t bad[]={23,0xffffffff};
    for(unsigned i=0;i<2;i++) {
        fill(&r,bad[i]);before=r;
        check(error(io(fd,ORBIS_AJM_REGISTER,&r),22) && same(&r,&before,sizeof(r)) &&
              error(io(fd,ORBIS_AJM_UNREGISTER,&r),22) && same(&r,&before,sizeof(r)),
              "ajm_boot unsupported module refuses without state or output");
    }
    for(uint32_t module=7;module<=10;module+=3) {
        check(request(fd,ORBIS_AJM_REGISTER,module,0),"ajm_boot audiod encoder idle registration");
        struct orbis_ajm_instance instance={.flags=~0UL,.module=module,.id=0xa5};
        check(success(io(fd,ORBIS_AJM_INSTANCE_CREATE,&instance)) &&
              instance.result==ORBIS_AJM_UNSUPPORTED && instance.id==0xffffffff && instance.flags==~0UL,
              "ajm_boot audiod encoder declines without instance or batch");
        check(request(fd,ORBIS_AJM_UNREGISTER,module,0),"ajm_boot audiod encoder registration released");
    }
    check(request(fd,ORBIS_AJM_REGISTER,2,ORBIS_AJM_UNSUPPORTED) &&
          request(fd,ORBIS_AJM_REGISTER,8,ORBIS_AJM_UNSUPPORTED),"ajm_boot other valid codec reports unsupported");
    struct orbis_ajm_instance instance={.module=7};
    check(success(io(fd,ORBIS_AJM_INSTANCE_CREATE,&instance)) && instance.result==ORBIS_AJM_ABSENT &&
          instance.id==0xffffffff,"ajm_boot absent module has no instance");
    instance.module=23;
    check(error(io(fd,ORBIS_AJM_INSTANCE_CREATE,&instance),22) &&
          error(io(fd,ORBIS_AJM_INSTANCE_CREATE^0x10000,&instance),25) &&
          error(io(fd,ORBIS_AJM_INSTANCE_CREATE^0x40000000,&instance),25) &&
          error(io(fd,ORBIS_AJM_INSTANCE_CREATE,(void *)1),14),"ajm_boot malformed instance request rejected");
    /* Poison every potential nested address. The driver must never read it. */
    u64 poison[5]={~0UL,~0UL,~0UL,~0UL,~0UL},copy[5];
    for(unsigned i=0;i<5;i++) copy[i]=poison[i];
    const u64 work[]={0xc0288901,0xc0288902,0xc0288906,0xc0288907,
        0xc0288908,0xc0288909,0xc028890a,0xc028890b};
    for(unsigned i=0;i<sizeof(work)/sizeof(work[0]);i++)
        check(error(io(fd,work[i],poison),25) && same(poison,copy,sizeof(copy)),
              "ajm_boot memory instance batch and wait refused before nested access");
    check(error(C(477,0,0x4000,1,1,fd,0),22),"ajm_boot mmap refuses device memory");
    check(error(S(3,fd,&r,1),19),"ajm_boot read unsupported");
    i64 rw=S(5,"/dev/ajm",2,0);
    check(success(rw) && error(S(4,rw,&r,1),19),"ajm_boot read-write open has unsupported write");close_fd(rw);
    i64 fresh=S(5,"/dev/ajm",0,0);
    check(success(fresh) && request(fresh,ORBIS_AJM_UNREGISTER,1,ORBIS_AJM_ABSENT) &&
          request(fresh,ORBIS_AJM_REGISTER,1,0),"ajm_boot separate open has independent registration");close_fd(fresh);
    i64 duplicate=S(41,fd,0,0);close_fd(fd);fd=duplicate;
    check(success(fd) && request(fd,ORBIS_AJM_REGISTER,0,ORBIS_AJM_REGISTERED),"ajm_boot duplicate retains state after original close");
    check(request(fd,ORBIS_AJM_UNREGISTER,0,0) && request(fd,ORBIS_AJM_UNREGISTER,0,ORBIS_AJM_ABSENT),
          "ajm_boot module unregister and absent status");
    check(request(fd,ORBIS_AJM_UNREGISTER,1,0),"ajm_boot other module registration survives malformed requests");
    check(request(fd,ORBIS_AJM_REGISTER,1,0),"ajm_boot module can register again");
    check(request(fd,ORBIS_AJM_FINALIZE,0xffffffff,0),"ajm_boot finalize ignores undefined fields and writes only result");
    for(unsigned i=0;i<3;i++) {
        fill(&r,1);before=r;
        check(error(io(fd,commands[i],&r),22) && same(&r,&before,sizeof(r)),"ajm_boot finalized context cannot be reused");
    }
    check(error(io(fd,0xc0288907,poison),25),"ajm_boot finalized context still refuses batches");close_fd(fd);
    fd=S(5,"/dev/ajm",0,0);
    check(success(fd) && request(fd,ORBIS_AJM_REGISTER,1,0),"ajm_boot last close and reopen starts fresh");close_fd(fd);
    shm_pages();
    return failures;
}
