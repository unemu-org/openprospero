#include <stdio.h>
static struct proc target_process;
static int exec_race;
static void detach_during_lookup(void) {
 struct sce_proc *old=target_process.sp;
 assert(old->refs==2 && old->dmem_live);
 lookup_hook=NULL;
 if(exec_race) sce_proc_exec(&target_process);
 else sce_proc_free(&target_process);
 assert(old->refs==1 && !old->dmem_live);
}
static void no_grants(struct sce_aspace *sa) {
 struct sce_dmem_allocation *a=TAILQ_FIRST(&sa->dmem[0].allocations);
 assert(a);
 for(unsigned i=0;i<SCE_DMEM_GRANTS;i++) assert(!a->grants[i].image);
}
int main(void) {
 process.sp=NULL;process.p_sysent=NULL;process.p_pid=100;
 process.p_ucred=&host_cred;td.td_ucred=&host_cred;
 struct sce_proc *owner=sce_proc_exec(&process);
 process.p_sysent=sce_exec_sysvec;state.aspace=owner->aspace;
 space.vm_map.header.next=&space.vm_map.header;
 target_process=(struct proc){.p_sysent=sce_exec_sysvec,.p_pid=101,
  .p_pptr=&process,.p_ucred=&host_cred};
 host_target=&target_process;
 struct sce_dmem_alloc_args a={0,SCE_DMEM_CAPACITY,0x10000,0,3,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&a));
 struct sce_dmem_protect_args p={a.start,a.len,101,0x33};
 for(unsigned i=0;i<SCE_DMEM_GRANTS*2;i++) {
  sce_proc_get(&target_process);exec_race=i&1;lookup_hook=detach_during_lookup;
  assert(dio(0,SCE_DMEM_PROTECT,&p)==ESRCH);
  no_grants(owner->aspace);
  sce_proc_get(&target_process);
  assert(!dio(0,SCE_DMEM_PROTECT,&p));
  sce_proc_free(&target_process); /* publication-before-detach order too */
  no_grants(owner->aspace);
 }
 sce_proc_get(&target_process);gate_error=EINTR;
 assert(dio(0,SCE_DMEM_PROTECT,&p)==EINTR && target_process.sp->refs==1);
 gate_error=0;
 /* RFMEM owner survives the creator; a device-only hold does not. */
 struct sce_aspace *retained=owner->aspace;
 sce_aspace_hold(retained);
 struct sce_proc *peer=sce_proc_alloc(NULL);
 sce_aspace_hold(retained);peer->aspace=retained;sce_dmem_attach(peer);
 sce_proc_free(&target_process);target_process.sp=peer;
 sce_proc_free(&process);
 assert(retained->dmem[0].registered && retained->dmem[0].owners==1);
 sce_proc_free(&target_process);
 assert(retained->refs==1 && !retained->dmem[0].registered);
 assert(!TAILQ_EMPTY(&retained->dmem[0].allocations));
 sce_proc_exec(&process);state.aspace=process.sp->aspace;
 struct sce_dmem_type_args q={.token=a.start};
 assert(dio(0,SCE_DMEM_GET_TYPE,&q)==ENOENT);
 sce_aspace_release(retained); /* closing the last device reference */
 sce_proc_free(&process);
 assert(TAILQ_EMPTY(&sce_dmem_pools) && !objects && !lifecycle_heap);
 puts("dmem real lifecycle PASS");return 0;
}
