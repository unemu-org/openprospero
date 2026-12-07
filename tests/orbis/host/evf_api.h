struct actor { struct proc p; struct sce_proc sp; struct thread td; struct ucred cred; };
static struct actor actors[8];
static struct prison prisons[3];
void setup(void) {
 memset(actors,0,sizeof(actors));memset(prisons,0,sizeof(prisons));memset(&prison0,0,sizeof(prison0));
 copy_fault_address=0;copy_gate_address=0;
 host_clock=0;host_deadline=0;
 mtx_init(&prison0.pr_mtx,"",0,0);
 for(int i=0;i<3;i++){mtx_init(&prisons[i].pr_mtx,"",0,0);prisons[i].pr_parent=&prison0;}
 prisons[1].pr_parent=&prisons[0];
 for(int i=0;i<8;i++) {
  struct actor *a=&actors[i];pthread_mutex_init(&a->sp.lock.m,0);
  a->sp.title=true;
  a->p=(struct proc){sce_exec_sysvec,&a->sp,100+i};
  a->cred.cr_prison=&prison0;
  a->td.td_proc=&a->p;a->td.td_ucred=&a->cred;a->td.td_priority=100;
 }
 evf_init(0);
}
/* Each wait uses a distinct td, while sharing the selected process owner. */
long probe(int who,int op,uint32_t id,uint64_t bits,uint32_t mode,void *p,void *q) {
 struct thread td={.td_proc=&actors[who].p,.td_ucred=&actors[who].cred,
  .td_priority=mode>>16};
 current=&td; int e;
 switch(op) {
 case 538: {struct orbis_evf_create_args a={p,mode,bits};e=sys_orbis_evf_create(&td,&a);break;}
 case 539: {struct orbis_evf_delete_args a={id};e=sys_orbis_evf_delete(&td,&a);break;}
 case 540: {struct orbis_evf_open_args a={p};e=sys_orbis_evf_open(&td,&a);break;}
 case 541: {struct orbis_evf_close_args a={id};e=sys_orbis_evf_close(&td,&a);break;}
 case 542: {struct orbis_evf_wait_args a={id,bits,mode&0xffff,p,q};e=sys_orbis_evf_wait(&td,&a);break;}
 case 543: {struct orbis_evf_trywait_args a={id,bits,mode&0xffff,p};e=sys_orbis_evf_trywait(&td,&a);break;}
 case 544: {struct orbis_evf_set_args a={id,bits};e=sys_orbis_evf_set(&td,&a);break;}
 case 545: {struct orbis_evf_clear_args a={id,bits};e=sys_orbis_evf_clear(&td,&a);break;}
 case 546: {struct orbis_evf_cancel_args a={id,bits,p};e=sys_orbis_evf_cancel(&td,&a);break;}
 default: abort();
 }
 if(consumed){osd_free_reserved(consumed);consumed=0;}
 return e ? -e : td.td_retval[0];
}
void detach(int who) {
 struct sce_evf_owner *o=actors[who].sp.evf;
 actors[who].sp.evf=0;sce_evf_detach(o);
}
int teardown(void) {
 for(int i=0;i<8;i++)detach(i);
 if(prison0.osd){osd_destructor(prison0.osd);prison0.osd=0;}
 for(int i=0;i<3;i++)if(prisons[i].osd){osd_destructor(prisons[i].osd);prisons[i].osd=0;}
 for(int i=0;i<8;i++)pthread_mutex_destroy(&actors[i].sp.lock.m);
 for(int i=0;i<3;i++)mtx_destroy(&prisons[i].pr_mtx);
 mtx_destroy(&prison0.pr_mtx);return allocations;
}
/* Snapshot/pin under the registry lock; never take an object lock under it. */
static int object_cvs(int who,int action) {
 struct sce_evf_owner *o=actors[who].sp.evf;if(!o)return 0;
 struct evf_domain *d=o->domain;struct evf_object *v,*objects[EVF_DOMAIN_MAX];
 unsigned n=0,total=0;
 mtx_lock(&d->lock);
 TAILQ_FOREACH(v,&d->objects,link){v->refs++;objects[n++]=v;}
 mtx_unlock(&d->lock);
 for(unsigned i=0;i<n;i++) {
  v=objects[i];mtx_lock(&v->lock);total+=v->changed.waiters;
  if(action)cv_broadcast(&v->changed);
  mtx_unlock(&v->lock);
 }
 mtx_lock(&d->lock);
 for(unsigned i=0;i<n;i++)evf_drop(objects[i]);
 mtx_unlock(&d->lock);evf_gc(d);return total;
}
int waiters(int who) {return object_cvs(who,0);}
void interrupt_waiters(int who,int error) {
 /* Host CV double observes this at return, including ERESTART. */
 host_interrupt=error;object_cvs(who,1);
}
void spurious(int who) {object_cvs(who,1);}
/* Deliberately stall one object's state lock to test independent progress.
 * These helpers run on the same host thread and own a real syscall pin. */
static _Thread_local struct evf_handle *held_handle;
void hold_object(int who,uint32_t id) {
 struct sce_evf_owner *o=actors[who].sp.evf;
 assert(!held_handle);refcount_acquire(&o->refs);
 held_handle=evf_get(o,id);assert(held_handle);
}
unsigned object_pins(void) {return __atomic_load_n(&held_handle->refs,__ATOMIC_SEQ_CST);}
void delete_held(void) {
 assert(held_handle && held_handle->creator);
 evf_kill(held_handle->object);evf_remove_handle(held_handle);
}
void release_object(void) {
 if(!held_handle)return;
 struct evf_handle *h=held_handle;held_handle=0;
 struct sce_evf_owner *o=h->owner;
 mtx_unlock(&h->object->lock);evf_handle_drop(h);evf_owner_drop(o);
}
void native(int who) { actors[who].p.p_sysent=0; }
void system_profile(int who,int ptype) { actors[who].sp.title=false;actors[who].sp.ptype=ptype; }
void title_profile(int who,int ptype) { actors[who].sp.title=true;actors[who].sp.ptype=ptype; }
void jail(int who,int n) { actors[who].cred.cr_prison=&prisons[n]; }
int attach_to(int who,int n) { return evf_attach(&prisons[n],&actors[who].td); }
int same_domain(int a,int b) { return actors[a].sp.evf->domain==actors[b].sp.evf->domain; }
void next_id(int who,uint32_t n) { actors[who].sp.evf->domain->next_id=n; }
void clock_at_us(int64_t us) { host_clock=ustosbt(us); }
int64_t deadline_sbt(void) { return host_deadline; }
void fault_at(uint64_t p) { copy_fault_address=p; }
void gate_at(uint64_t p) {copy_gate_state=0;copy_gate_address=p;}
int gate_waiting(void) {return copy_gate_state==1;}
void release_gate(void) {
 pthread_mutex_lock(&copy_gate_mutex);copy_gate_address=0;copy_gate_state=2;
 pthread_cond_broadcast(&copy_gate_cv);pthread_mutex_unlock(&copy_gate_mutex);
}
/* OSD can drop its reference while active image owners still pin the domain. */
void remove_jail(int who) {
 struct prison *pr=evf_root(actors[who].cred.cr_prison);
 void *d=pr->osd;pr->osd=0;if(d)osd_destructor(d);
}
