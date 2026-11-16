/* Synthetic state; calls the production adapters/handler/cleanup/gate. */
#include <sched.h>
#include <stdio.h>
static struct sce_proc *ps(void) { return sce_proc_get(&parent); }
static struct sce_proc *cs(void) { return sce_proc_get(&child); }
static void seed(void) {
 struct sce_proc *sp=ps(); struct sce_aspace *sa=sp->aspace;
 sp->xi.selected=true; /* native-oracle parent, without translation state */
 assert(sa->mem->unit==0 && sa->mem->flex_total==(768ULL<<20));
 sx_xlock(&sa->lock);sce_dmem_profile(sa,true);sx_xunlock(&sa->lock);
 assert(sa->mem->unit==1 && sa->dmem[1].capacity==0x120000000ULL);
 assert(sp->title && sp->dmem_identity); /* lazy state has no broker privilege */
 memset(&sp->authinfo,0xa7,sizeof(sp->authinfo));
 memset(sp->appinfo,0x32,sizeof(sp->appinfo));
 sp->flex_logged=1;
 sp->launch.last_state=7; sp->launch.active=9;
 sp->launch.zero_seen=true; sp->launch.zero_mode=3; sp->launch_logged=31;
 strcpy(sp->sandbox_word,"yqDfRmVrtg");
 strcpy(sp->sandbox_path,"/system_ex/app/NPXS20001/eboot.bin");
 parent_vm.snapshot=90;
 sp->budget=malloc(sizeof(*sp->budget),0,M_WAITOK|M_ZERO);
 sp->budget->refs=1; sp->budget_set=true;
 sp->ptype=5; sp->proc_type_flags=0x1234; sp->title=true;
 memset(sp->net_p2p_seed,1,sizeof(sp->net_p2p_seed)); sp->net_p2p_seed_set=true;
 sa->next_handle=90; sa->next_tls_index=6; sa->static_tls_size=123;
 sa->gc_status_mapped=true;
 sa->static_tls_align=64; sa->startup_done=true; sa->startup_error=7;
 sa->static_exec=malloc(sizeof(*sa->static_exec),2,M_WAITOK|M_ZERO);
 sa->static_exec->entry=0x400080; sa->static_exec->procparam=0x490000;
 sa->static_exec->procparam_size=0x60; sa->static_exec->module.name="";
 sa->static_exec->compiled_sdk_version=0x01000051;
 struct sce_obj *o=malloc(sizeof(*o),2,M_WAITOK|M_ZERO);
 o->handle=34; o->refs=3; o->relocated=true; o->tls_index=5;
 o->dynlib_size=512; o->dynlib=malloc(512,2,M_WAITOK|M_ZERO);
 strcpy(o->dynlib+8,"own-module"); o->strtab=o->dynlib;
 o->symtab=(void *)(o->dynlib+32); o->rela=(void *)(o->dynlib+64);
 o->jmprel=(void *)(o->dynlib+96); o->module.name=o->dynlib+8;
 o->nneeded=o->nexports=o->nimports=1;
 o->needed[0].name=o->exports[0].name=o->imports[0].name=o->dynlib+8;
 TAILQ_INSERT_TAIL(&sa->objs,o,link);
 struct sce_obj *stat=malloc(sizeof(*stat),2,M_WAITOK|M_ZERO);
 stat->module.name=""; stat->unloaded=true; TAILQ_INSERT_TAIL(&sa->objs,stat,link);
 struct sce_mmap_attr *a=malloc(sizeof(*a),2,M_WAITOK|M_ZERO);
 a->start=0x8000; a->end=0xc000; a->gpu_prot=0x30; strcpy(a->name,"own-heap");
 a->charged=true; a->kind=SCE_MMAP_FLEXIBLE; sa->flex_charged=0x4000;
 TAILQ_INSERT_TAIL(&sa->mmap_attrs,a,link);
 struct thread td={.td_proc=&parent};
 struct orbis_namedobj_create_args named={"own-handle",123,1};
 assert(!sys_orbis_namedobj_create(&td,&named));
}
static void identity(void) {
 assert(cs()->xi.selected && !cs()->xi.translated);
 assert(!strcmp(cs()->sandbox_word,ps()->sandbox_word));
 cs()->sandbox_word[0]='X'; assert(ps()->sandbox_word[0]=='y');
 assert(!strcmp(cs()->sandbox_path,ps()->sandbox_path));
 cs()->sandbox_path[1]='X';
 assert(ps()->sandbox_path[1]=='s');
 assert(cs()!=ps() && cs()->ptype==5 && cs()->proc_type_flags==0x1234 && cs()->title);
 assert(cs()->budget==ps()->budget && cs()->budget_set && cs()->budget->refs==2);
 cs()->budget_set=false; assert(ps()->budget_set);
 assert(!memcmp(&cs()->authinfo,&ps()->authinfo,sizeof(ps()->authinfo)));
 assert(!memcmp(cs()->appinfo,ps()->appinfo,sizeof(ps()->appinfo)));
 assert(!cs()->ipmi && !cs()->evf && !cs()->sema && !cs()->net_p2p_seed_set);
 assert(!cs()->flex_logged && ps()->flex_logged==1);
 assert(!cs()->launch.last_state && !cs()->launch.active && !cs()->launch.zero_seen && !cs()->launch_logged);
 assert(ps()->launch.last_state==7 && ps()->launch.active==9 && ps()->launch.zero_seen);
 assert(TAILQ_EMPTY(&cs()->namedobjs.objects));
 cs()->appinfo[0]=0x77; assert(ps()->appinfo[0]==0x32);
}
static void copied(void) {
 struct sce_aspace *a=ps()->aspace,*b=cs()->aspace;
 assert(a->mem==b->mem && b->mem->unit==1 && !b->dmem[0].capacity);
 assert(b->dmem[1].capacity==a->dmem[1].capacity);
 assert(a->flex_charged==0x4000 && b->flex_charged==a->flex_charged);
 assert(TAILQ_FIRST(&b->mmap_attrs)->charged);
 b->flex_charged=0; TAILQ_FIRST(&b->mmap_attrs)->charged=false;
 assert(a->flex_charged==0x4000 && TAILQ_FIRST(&a->mmap_attrs)->charged);
 assert(a!=b && a->refs==1 && b->refs==1 && !b->fork_copies);
 assert(b->next_handle==90 && b->next_tls_index==6 && b->static_tls_size==123);
 assert(b->static_tls_align==64 && b->startup_done && b->startup_error==7);
 assert(b->gc_status_mapped && a->gc_status_mapped);
 assert(b->static_exec && b->static_exec!=a->static_exec && !b->static_exec->dynlib);
 assert(b->static_exec->entry==0x400080 && b->static_exec->procparam==0x490000);
 assert(b->static_exec->compiled_sdk_version==0x01000051);
 b->static_exec->compiled_sdk_version=0x07508001;
 assert(a->static_exec->compiled_sdk_version==0x01000051);
 b->static_exec->procparam=0x4c4000; assert(a->static_exec->procparam==0x490000);
 struct sce_obj *o=TAILQ_FIRST(&a->objs),*n=TAILQ_FIRST(&b->objs);
 assert(n!=o && n->dynlib!=o->dynlib && n->handle==34 && n->refs==3 && n->relocated);
 assert(n->strtab==n->dynlib && (char *)n->symtab==n->dynlib+32);
 assert((char *)n->rela==n->dynlib+64 && (char *)n->jmprel==n->dynlib+96);
 assert(n->module.name==n->dynlib+8 && !strcmp(n->module.name,"own-module"));
 assert(n->needed[0].name==n->module.name && n->exports[0].name==n->module.name);
 assert(n->imports[0].name==n->module.name);
 assert(TAILQ_NEXT(n,link)->unloaded && !strcmp(TAILQ_NEXT(n,link)->module.name,""));
 n->dynlib[8]='X'; assert(o->dynlib[8]=='o');
 assert(TAILQ_FIRST(&a->mmap_attrs)!=TAILQ_FIRST(&b->mmap_attrs));
 assert(!strcmp(TAILQ_FIRST(&b->mmap_attrs)->name,"own-heap"));
 assert(child.p_vmspace->vm_ssize==512 && child_vm.snapshot==parent_vm.snapshot);
}
static void *mutator(void *unused) {
 (void)unused;
 int error=sce_aspace_xlock(ps()->aspace); assert(!error);
 ps()->aspace->next_handle++; parent_vm.snapshot=ps()->aspace->next_handle;
 sx_xunlock(&ps()->aspace->lock); return NULL;
}
static int calls_since(int before) { return calls-before; }
static pthread_t waiter;
static void wait_for_blocked_mutator(void) {
 assert(!pthread_create(&waiter,NULL,mutator,NULL));
 while(!sleeping) sched_yield();
 /* Gate wait dropped sx: fork1 can reach the eventhandler. */
 assert(ps()->aspace->next_handle==90);
}
/* Deterministic peer allocation/expand while fork's revoke drops sa->lock. */
static struct sce_dmem_allocation revoke_allocation;
static bool revoke_pool;
static void allocate_during_revoke(struct sce_aspace *sa) {
 assert(!sce_aspace_xlock(sa));
 TAILQ_INSERT_TAIL(&sa->dmem[1].allocations,&revoke_allocation,link);
 if(revoke_pool) sa->bpool.total=0x10000;
 sx_xunlock(&sa->lock);
}
static void fork_revalidates_memory(void) {
 int before=calls, oldlogs=logs;
 during_revoke=allocate_during_revoke;
 for(int pool=0;pool<2;pool++) {
  revoke_pool=pool;
  assert(sys_orbis_fork(&parent_td,NULL)==EBUSY);
  assert(!sce_locked && calls==before && !child.p_emuldata);
  assert(!ps()->aspace->fork_copies && logs==++oldlogs);
  TAILQ_REMOVE(&ps()->aspace->dmem[1].allocations,&revoke_allocation,link);
  ps()->aspace->bpool.total=0;
 }
 during_revoke=NULL;
}
int main(void) {
 assert(!sce_fork_load());
 for(int cycle=0;cycle<100;cycle++) {
  seed();
  fork_revalidates_memory();
  assert(!sys_orbis_fork(&parent_td,NULL)); identity(); copied();
  assert(!ps()->aspace->fork_copies); sce_proc_free(&child);
  struct orbis_rfork_args rf={RFPROC|RFMEM|RFCFDG};
  assert(!sys_orbis_rfork(&parent_td,&rf)); identity();
  assert(cs()->aspace==ps()->aspace && ps()->aspace->refs==2);
  assert(cs()->aspace->mem==ps()->aspace->mem && cs()->aspace->mem->unit==1);
  assert(cs()->aspace->flex_charged==0x4000);
  PROC_LOCK(&child); struct sce_proc *old=sce_proc_hold(&child); PROC_UNLOCK(&child);
  sce_proc_free(&child); assert(ps()->aspace->refs==2);
  assert(sce_proc_get(&child)->aspace!=ps()->aspace); /* exec new image */
  assert(!sce_proc_get(&child)->aspace->gc_status_mapped);
  assert(sce_proc_get(&child)->sandbox_path[0]==0);
  assert(sce_proc_get(&child)->aspace->mem->unit==0);
  sce_proc_release(old); assert(ps()->aspace->refs==1); sce_proc_free(&child);
  fork_error=ENOMEM; assert(sys_orbis_fork(&parent_td,NULL)==ENOMEM);
  assert(!ps()->aspace->fork_copies && !child.p_emuldata); fork_error=0;
  int before=calls;
  int bad[]={0,RFPROC,RFMEM,RFPROC|0x4000,RFPROC|RFFDG|RFCFDG};
  for(unsigned i=0;i<sizeof(bad)/sizeof(*bad);i++) {
   rf.flags=bad[i]; assert(sys_orbis_rfork(&parent_td,&rf)==EINVAL);
  }
  struct sce_dmem_allocation d={0};
  TAILQ_INSERT_TAIL(&ps()->aspace->dmem[0].allocations,&d,link);
  assert(sys_orbis_fork(&parent_td,NULL)==EBUSY);
  TAILQ_REMOVE(&ps()->aspace->dmem[0].allocations,&d,link);
  TAILQ_FIRST(&ps()->aspace->mmap_attrs)->kind=SCE_MMAP_POOL;
  assert(sys_orbis_fork(&parent_td,NULL)==EBUSY);
  TAILQ_FIRST(&ps()->aspace->mmap_attrs)->kind=SCE_MMAP_OTHER;
  assert(calls==before && !child.p_emuldata && !ps()->aspace->fork_copies);
  /* Interrupted waits return the sleep's own errno: EINTR without
   * SA_RESTART, ERESTART with it; never a converted value. */
  interrupt_lock=EINTR; assert(sys_orbis_fork(&parent_td,NULL)==EINTR);
  interrupt_lock=ERESTART; assert(sys_orbis_fork(&parent_td,NULL)==ERESTART);
  assert(!calls_since(before) && !ps()->aspace->fork_copies);
  interrupt_lock=EINTR; assert(sce_aspace_xlock(ps()->aspace)==EINTR && !sce_locked);
  ps()->aspace->fork_copies=1; interrupt_wait=EINTR;
  assert(sce_aspace_xlock(ps()->aspace)==EINTR && !sce_locked);
  interrupt_wait=ERESTART;
  assert(sce_aspace_xlock(ps()->aspace)==ERESTART && !sce_locked);
  ps()->aspace->fork_copies=0;
  during_fork=wait_for_blocked_mutator;
  assert(!sys_orbis_fork(&parent_td,NULL));
  during_fork=NULL; assert(!pthread_join(waiter,NULL));
  assert(ps()->aspace->next_handle==91 && cs()->aspace->next_handle==90);
  assert(parent_vm.snapshot==91 && child_vm.snapshot==90);
  sce_proc_free(&child); sce_proc_free(&parent);
  assert(!live[0] && !live[1] && !live[2]);
 }
 sce_fork_unload(); assert(!handler);
 assert(logs && !evf_detaches && !sema_detaches && !ipmi_detaches);
 puts("fork host: copy share identity errors gate lifetime PASS"); return 0;
}
