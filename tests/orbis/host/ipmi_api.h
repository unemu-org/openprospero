struct actor { struct proc p;struct sce_proc sp;struct thread td;struct ucred cred; };
static struct actor actors[8];
static struct prison prisons[4];
void setup(void) {
 fatal_option=0;copy_fault_address=0;diag_fired=0;diag_pid=0;diag_kid=0;diag_size=0;
 memset(diag_record,0,sizeof(diag_record));
 connect_failure_count=0;
 memset(actors,0,sizeof(actors));memset(prisons,0,sizeof(prisons));memset(&prison0,0,sizeof(prison0));
 mtx_init(&prison0.pr_mtx,"",0,0);
 for(int i=0;i<4;i++){mtx_init(&prisons[i].pr_mtx,"",0,0);prisons[i].pr_parent=&prison0;}
 prisons[1].pr_parent=&prisons[0];
 for(int i=0;i<8;i++) {
  struct actor *a=&actors[i];pthread_mutex_init(&a->sp.lock.m,0);
  a->p=(struct proc){sce_exec_sysvec,&a->sp,100+i};
  a->cred.cr_prison=&prison0;
  a->td.td_proc=&a->p;a->td.td_ucred=&a->cred;a->td.td_tid=1000+i;
 }
 ipmi_init(0);
}
int probe(int actor,uint32_t op,uint32_t kid,void *arg,size_t n,int32_t *result) {
 struct orbis_ipmimgr_call_args u={op,kid,result,arg,n,0x1234};
 current=&actors[actor].td;
 if(setjmp(fatal_jump))return -SIGABRT;
 int e=sys_orbis_ipmimgr_call(current,&u);
 if(consumed){osd_free_reserved(consumed);consumed=0;}
 return e;
}
void detach(int actor) {
 struct actor *a=&actors[actor];struct sce_ipmi_owner *o=a->sp.ipmi;a->sp.ipmi=0;sce_ipmi_detach(o);
}
int connect_failure(int *pid,uint32_t *kid,char *name,int *error) {
 pthread_mutex_lock(&connect_failure_lock);
 *pid=connect_failure_pid;*kid=connect_failure_kid;*error=connect_failure_errno;
 memcpy(name,connect_failure_name,sizeof(connect_failure_name));
 int count=connect_failure_count;
 pthread_mutex_unlock(&connect_failure_lock);
 return count;
}
int teardown(void) {
 for(int i=0;i<8;i++)detach(i);
 for(int i=0;i<8;i++)osd_thread_exit(&actors[i].td);
 if(prison0.osd){osd_destructor(prison0.osd);prison0.osd=0;}
 for(int i=0;i<4;i++)if(prisons[i].osd){osd_destructor(prisons[i].osd);prisons[i].osd=0;}
 for(int i=0;i<8;i++)pthread_mutex_destroy(&actors[i].sp.lock.m);
 for(int i=0;i<4;i++)mtx_destroy(&prisons[i].pr_mtx);
 mtx_destroy(&prison0.pr_mtx);
 return allocations;
}
void native(int actor) { actors[actor].p.p_sysent=0; }
/* Test input to the real owner-publication path, not a metadata getter double. */
void title_profile(int actor,int title) {
 sx_xlock(&actors[actor].sp.lock);actors[actor].sp.title=title!=0;
 sx_xunlock(&actors[actor].sp.lock);
}
void jail(int actor,int n) { actors[actor].cred.cr_prison=&prisons[n]; }
int attach_to(int actor,int n) { return ipmi_attach(&prisons[n],&actors[actor].td); }
void interrupt(int actor,int error) {
 struct actor *a=&actors[actor];struct sce_ipmi_domain *d=a->sp.ipmi->domain;
 mtx_lock(&d->lock);a->td.interrupt=error;cv_broadcast(&d->changed);mtx_unlock(&d->lock);
}
uint64_t bytes(int actor) {
 struct sce_ipmi_domain *d=actors[actor].sp.ipmi->domain;
 mtx_lock(&d->lock);uint64_t v=d->bytes;mtx_unlock(&d->lock);return v;
}
int request_state(int actor) {
 struct sce_ipmi_owner *o=actors[actor].sp.ipmi;if(!o)return -1;
 struct sce_ipmi_domain *d=o->domain;
 mtx_lock(&d->lock);struct ipmi_request *r=TAILQ_FIRST(&d->requests);
 int state=r ? r->state : -1;mtx_unlock(&d->lock);return state;
}
void spurious(int actor) {
 struct sce_ipmi_domain *d=actors[actor].sp.ipmi->domain;
 mtx_lock(&d->lock);cv_broadcast(&d->changed);mtx_unlock(&d->lock);
}

unsigned requests(int actor) {
 struct sce_ipmi_domain *d=actors[actor].sp.ipmi->domain;
 mtx_lock(&d->lock);unsigned n=0;struct ipmi_request *r;
 TAILQ_FOREACH(r,&d->requests,link)n++;
 mtx_unlock(&d->lock);return n;
}
void next_kid(int actor,uint32_t kid) {
 struct sce_ipmi_domain *d=actors[actor].sp.ipmi->domain;
 mtx_lock(&d->lock);d->next_kid=kid;mtx_unlock(&d->lock);
}

void gate_at(uint64_t address) { copy_gate_state=0;copy_gate_address=address; }
int gate_waiting(void) { return copy_gate_state==1; }
void release_gate(void) {
 pthread_mutex_lock(&copy_gate_mutex);copy_gate_address=0;copy_gate_state=2;
 pthread_cond_broadcast(&copy_gate_cv);pthread_mutex_unlock(&copy_gate_mutex);
}

/* Independent kernel thread in the same server image. */
int probe_dispatcher(int actor,uint32_t kid,void *arg,int32_t *result) {
 struct thread td={.td_proc=&actors[actor].p,.td_ucred=&actors[actor].cred,
  .td_tid=2000+actor};
 struct orbis_ipmimgr_call_args u={0x201,kid,result,arg,32,0x1234};
 current=&td;
 return sys_orbis_ipmimgr_call(&td,&u);
}
int probe_thread(int actor,int tid,uint32_t op,uint32_t kid,void *arg,size_t n,int32_t *result) {
 struct thread td={.td_proc=&actors[actor].p,.td_ucred=&actors[actor].cred,.td_tid=tid};
 struct orbis_ipmimgr_call_args u={op,kid,result,arg,n,0x1234};
 current=&td;
 int error=sys_orbis_ipmimgr_call(&td,&u);
 osd_thread_exit(&td);
 return error;
}
/* Reuse both the numeric TID and struct thread address after destruction. */
void recycle_thread(int actor) { osd_thread_exit(&actors[actor].td); }
unsigned waiters(int actor) {
 struct sce_ipmi_domain *d=actors[actor].sp.ipmi->domain;
 mtx_lock(&d->lock);unsigned n=d->changed.waiters;mtx_unlock(&d->lock);return n;
}
void fault_at(uint64_t address) { copy_fault_address=address; }

/* Last ipmi-diag probe firing: count, pid, kid, size and 64-byte record. */
int diag(int *pid,uint32_t *kid,size_t *size,uint64_t *record) {
 *pid=diag_pid;*kid=diag_kid;*size=diag_size;memcpy(record,diag_record,sizeof(diag_record));
 return diag_fired;
}
int owner(int actor) { return actors[actor].sp.ipmi!=0; }
int probe_cookie(int actor,uint32_t op,uint32_t kid,void *arg,size_t n,int32_t *result,uint64_t cookie) {
 struct orbis_ipmimgr_call_args u={op,kid,result,arg,n,cookie};
 current=&actors[actor].td;
 if(setjmp(fatal_jump))return -SIGABRT;
 int e=sys_orbis_ipmimgr_call(current,&u);
 if(consumed){osd_free_reserved(consumed);consumed=0;}
 return e;
}
unsigned objects(int actor) {
 struct sce_ipmi_owner *o=actors[actor].sp.ipmi;struct sce_ipmi_domain *d=o->domain;
 mtx_lock(&d->lock);unsigned n=o->objects;mtx_unlock(&d->lock);return n;
}

unsigned exception_option(void) { return fatal_option; }

int connecting(int actor, uint32_t kid) {
 struct sce_ipmi_domain *d=actors[actor].sp.ipmi->domain;
 mtx_lock(&d->lock);struct ipmi_object *v=ipmi_find(d,kid);
 int busy=v && v->connecting;mtx_unlock(&d->lock);return busy;
}
