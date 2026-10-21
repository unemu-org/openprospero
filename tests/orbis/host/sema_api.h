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
  a->p=(struct proc){sce_exec_sysvec,&a->sp,100+i};
  a->cred.cr_prison=&prison0;
  a->td.td_proc=&a->p;a->td.td_ucred=&a->cred;a->td.td_priority=100;
 }
 sema_init(0);
}
/* Each call uses a distinct td, sharing the selected process owner.
 * prio: td_priority snapshot for waits. */
long probe(int who,int op,uint32_t id,int a,int b,void *p,int prio) {
 struct thread td={.td_proc=&actors[who].p,.td_ucred=&actors[who].cred,.td_priority=prio};
 current=&td; int e;
 switch(op) {
 case 549: {struct orbis_osem_create_args x={p,(uint32_t)id,a,b};e=sys_orbis_osem_create(&td,&x);break;}
 case 550: {struct orbis_osem_delete_args x={id};e=sys_orbis_osem_delete(&td,&x);break;}
 case 551: {struct orbis_osem_open_args x={p};e=sys_orbis_osem_open(&td,&x);break;}
 case 552: {struct orbis_osem_close_args x={id};e=sys_orbis_osem_close(&td,&x);break;}
 case 553: {struct orbis_osem_wait_args x={id,a,p};e=sys_orbis_osem_wait(&td,&x);break;}
 case 554: {struct orbis_osem_trywait_args x={id,a};e=sys_orbis_osem_trywait(&td,&x);break;}
 case 555: {struct orbis_osem_post_args x={id,a};e=sys_orbis_osem_post(&td,&x);break;}
 case 556: {struct orbis_osem_cancel_args x={id,a,p};e=sys_orbis_osem_cancel(&td,&x);break;}
 default: abort();
 }
 if(consumed){osd_free_reserved(consumed);consumed=0;}
 return e ? -e : td.td_retval[0];
}
void detach(int who) {
 struct sce_sema_owner *o=actors[who].sp.sema;
 actors[who].sp.sema=0;sce_sema_detach(o);
}
int teardown(void) {
 for(int i=0;i<8;i++)detach(i);
 if(prison0.osd){osd_destructor(prison0.osd);prison0.osd=0;}
 for(int i=0;i<3;i++)if(prisons[i].osd){osd_destructor(prisons[i].osd);prisons[i].osd=0;}
 for(int i=0;i<8;i++)pthread_mutex_destroy(&actors[i].sp.lock.m);
 for(int i=0;i<3;i++)mtx_destroy(&prisons[i].pr_mtx);
 mtx_destroy(&prison0.pr_mtx);return allocations;
}
static struct sema_domain *domain_of(int who) {
 return actors[who].sp.sema ? actors[who].sp.sema->domain : 0;
}
int waiters(int who) {
 struct sema_domain *d=domain_of(who);if(!d)return 0;
 mtx_lock(&d->lock);unsigned n=d->changed.waiters;mtx_unlock(&d->lock);return n;
}
int credits(int who) {
 struct sema_domain *d=domain_of(who);if(!d)return -1;
 mtx_lock(&d->lock);int n=d->count;mtx_unlock(&d->lock);return n;
}
void interrupt_waiters(int who,int error) {
 struct sema_domain *d=domain_of(who);
 mtx_lock(&d->lock);host_interrupt=error;cv_broadcast(&d->changed);mtx_unlock(&d->lock);
}
void spurious(int who) {
 struct sema_domain *d=domain_of(who);
 mtx_lock(&d->lock);cv_broadcast(&d->changed);mtx_unlock(&d->lock);
}
void native(int who) { actors[who].p.p_sysent=0; }
void jail(int who,int n) { actors[who].cred.cr_prison=&prisons[n]; }
int attach_to(int who,int n) { return sema_attach(&prisons[n],&actors[who].td); }
int same_domain(int a,int b) { return domain_of(a)==domain_of(b); }
void next_id(int who,uint32_t n) { domain_of(who)->next_id=n; }
void clock_at_us(int64_t us) { host_clock=ustosbt(us); }
void fault_at(uint64_t p) { copy_fault_address=p; }
void remove_jail(int who) {
 struct prison *pr=sema_root(actors[who].cred.cr_prison);
 void *d=pr->osd;pr->osd=0;if(d)osd_destructor(d);
}
int64_t deadline_sbt(void) { return host_deadline; }
