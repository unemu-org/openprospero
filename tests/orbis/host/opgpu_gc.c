/* Production GC publish/retire/revoke on the threaded transport harness.
 * Pages/objects and host MAP authority are modeled; admission, accounting and
 * cleanup use the production bodies. No actual VM pages or device are used. */
#define MIN(a,b) ((a)<(b)?(a):(b))
#define PAGE_SIZE 4096ULL
#define PAGE_MASK (PAGE_SIZE-1)
#define atop(n) ((n)/PAGE_SIZE)
#define VM_PAGE_TO_PHYS(p) (p)
typedef uint64_t vm_page_t;
typedef void *vm_object_t;
/* EXPORT */
struct sce_aspace {
 pthread_mutex_t lock;
 struct gc_export *gpu_exports,*gpu_revoking;
 unsigned gpu_busy; bool gpu_failed;
 void *gpu_changing;
 unsigned gpu_revoke_drops;
};
struct sce_proc {struct sce_aspace *aspace;uint32_t gpu_context;uint64_t gpu_epoch;unsigned gpu_retired;};
#define atomic_load_acq_int(p) (*(p))
static unsigned held_exports,held_pages,quarantined,unmaps;
static bool mapped_pages[64];
static void sx_xlock(pthread_mutex_t *m){mtx_lock(m);}
static void sx_xunlock(pthread_mutex_t *m){mtx_unlock(m);}
#define sx_assert(m,flags) ((void)(m))
#define curthread ((void *)1)
static int sx_sleep(void *p,pthread_mutex_t *m,int flags,const char *why,int timeout){
 return msleep(p,m,flags,why,timeout);
}
static void orbis_graphics_leave(void){}
static void orbis_graphics_enter(void){}
static void vm_object_reference(vm_object_t p){(void)p;}
static void vm_object_deallocate(vm_object_t p){(void)p;}
static void vm_page_unhold_pages(vm_page_t *p,unsigned n){(void)p;(void)n;}
#define atomic_subtract_int(p,n) (*(p)-=(n))
#define atomic_add_int(p,n) (*(p)+=(n))
#define atomic_store_rel_int(p,n) (*(p)=(n))
#define KASSERT(c,msg) assert(c)
#define SDT_PROBE3(a,b,c,d,e,f,g) ((void)0)
/* Fail absent UNMAP just like the backend, so false export accounting reaches
 * the real quarantine branch instead of being masked by a successful mock. */
static int gc_send(uint64_t epoch,uint32_t ctx,uint16_t type,const void *b,
 size_t n,uint64_t id,void *target){
 (void)target;assert(epoch==7&&ctx==9&&type==0x21&&n==20&&id==0);
 uint64_t va,size;memcpy(&va,(const char *)b+4,8);memcpy(&size,(const char *)b+12,8);
 unsigned first=(unsigned)atop(va)-16,count=(unsigned)atop(size);
 assert(first+count<=64);unmaps++;
 for(unsigned i=first;i<first+count;i++)if(!mapped_pages[i])return EFAULT;
 for(unsigned i=first;i<first+count;i++)mapped_pages[i]=false;
 return 0;
}
static struct opgpu_softc *gc_transport;
static int opgpu_transfer(struct opgpu_transfer *x){
 opgpu_transport_call(gc_transport,x);return x->error;
}
static unsigned capacity_retries;
static void pause(const char *why,int ticks){
 assert(!strcmp(why,"gcpcredit")&&ticks>0);
 mtx_lock(&gc_transport->mtx);capacity_retries++;wakeup(gc_transport);
 msleep(gc_transport,&gc_transport->mtx,0,why,ticks);mtx_unlock(&gc_transport->mtx);
}
/* CREDIT */
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) free(p)
/* UNPIN */
/* SPLIT_REVOKE */
/* RESULT */
/* RETIRE */
/* PUBLISH */
#undef malloc
#undef free
struct gc_caller {struct sce_proc sp;int error;bool done;};
static void *publish_gc(void *arg){
 struct gc_caller *c=arg;polling_ctx=c->sp.gpu_context;
 int error=gc_publish(&c->sp);
 c->error=gc_retire_submit(c->sp.aspace,c->sp.gpu_context,error,0);
 mtx_lock(&gc_transport->mtx);c->done=true;wakeup(gc_transport);mtx_unlock(&gc_transport->mtx);
 return NULL;
}
static void wait_admitted(struct opgpu_softc *s,uint32_t ctx){
 uint64_t until=get_cyclecount()+2000000000;
 for(;;){
  for(unsigned i=0;i<OPGPU_NLIVE;i++)
   if(s->outstanding[i].transfer&&s->outstanding[i].transfer->ctx==ctx)return;
  assert(get_cyclecount()<until);msleep(s,&s->mtx,0,"test",1);
 }
}
static void retire_maps(struct opgpu_softc *s,unsigned first,unsigned count){
 for(unsigned i=first;i<first+count;i++){
  const char *b=s->vq->published[i]->buffer;uint64_t va;
  assert(((const struct opgpu_header *)b)->type==0x20);memcpy(&va,b+20,8);
  unsigned page=(unsigned)atop(va)-16;assert(page<64&&!mapped_pages[page]);
  mapped_pages[page]=true;used(s,i);
 }
}
static void gc_scenario(unsigned mode){
 /* 0: accepted full MAP batch retries unpublished refusal behind a cold submit.
  * 1: batch reserves capacity ahead of younger small requests, then succeeds.
  * 2: a confirmed first batch survives an unpublished failing tail batch.
  * 3: partial publication remains uncertain and fails closed on cleanup. */
 capacity_retries=0;atomic_store(&clock_bias,0);held_exports=quarantined=unmaps=0;
 memset(mapped_pages,0,sizeof(mapped_pages));
 struct ring q={0};struct opgpu_softc s={.vq=&q,.epoch=7,.timeout_ms=1000,.submit_timeout_ms=60000};
 assert(!pthread_mutex_init(&s.mtx,NULL));assert(!pthread_rwlock_init(&s.run,NULL));
 unsigned char buffers[OPGPU_MAP_BATCH][OPGPU_FRAME_MAX]={0},submit[64]={0},small[52]={0};
 struct sglist sg[OPGPU_MAP_BATCH];
 for(unsigned i=0;i<OPGPU_MAP_BATCH;i++)
  s.command[i]=(struct opgpu_live_slot){.cookie_kind=2,.buffer=buffers[i],.sg=&sg[i]};
 ((struct opgpu_header *)submit)->type=0x30;((struct opgpu_header *)small)->type=0x20;
 struct caller cold={.s=&s,.x={.frame=submit,.size=64,.ctx=8,.epoch=7,.submit_id=91}};
 struct caller young={.s=&s,.x={.frame=small,.size=52,.ctx=10,.epoch=7}};
 pthread_t cold_thread,gc_thread,young_thread;
 assert(!pthread_create(&cold_thread,NULL,call,&cold));
 mtx_lock(&s.mtx);wait_published(&s,1);
 /* Model other retained heads occupying every remaining command slot.
  * This keeps the admission unpublished for the rollback/retry scenarios;
  * maximum-batch streaming beside one real head is covered separately. */
 for(unsigned i=1;i<OPGPU_MAP_BATCH;i++)s.command[i].busy=true;
 mtx_unlock(&s.mtx);
 struct sce_aspace sa={.gpu_busy=true};assert(!pthread_mutex_init(&sa.lock,NULL));
 struct gc_export *r=calloc(1,sizeof(*r));assert(r);held_exports++;
 r->count=mode==2?19:16;held_pages=r->count;r->size=r->count*PAGE_SIZE;r->va=16*PAGE_SIZE;r->ctx=9;r->epoch=7;
 r->pages=calloc(r->count,sizeof(*r->pages));assert(r->pages);
 /* Discontiguous physical pages force a full 16-frame MAP batch. */
 for(unsigned i=0;i<r->count;i++)r->pages[i]=(100+2*i)*PAGE_SIZE;
 sa.gpu_exports=r;gc_transport=&s;
 struct gc_caller gc={.sp={.aspace=&sa,.gpu_context=9,.gpu_epoch=7}};
 assert(!pthread_create(&gc_thread,NULL,publish_gc,&gc));
 mtx_lock(&s.mtx);wait_admitted(&s,9);mtx_unlock(&s.mtx);
 if(mode!=0)assert(!pthread_create(&young_thread,NULL,call,&young));
 mtx_lock(&s.mtx);
 if(mode!=0)wait_admitted(&s,10);
 assert(q.published_count==1); /* Older unpublished MAP reserves admission. */
 if(mode==0){
  atomic_store(&clock_bias,2000000000ULL);wakeup(&s);
  uint64_t limit=get_cyclecount()+2000000000;
  while(!capacity_retries){assert(get_cyclecount()<limit);msleep(&s,&s.mtx,0,"test",1);}
  assert(!gc.done&&!cold.done&&!s.dead&&held_exports==1&&held_pages==16&&!unmaps);
  for(unsigned i=1;i<OPGPU_MAP_BATCH;i++)s.command[i].busy=false;
  event(&s,0x51,1,8,91);used(&s,0);wait_done(&cold);
  wait_published(&s,17);retire_maps(&s,1,16);
 }else{
  if(mode==2)q.fail_after=17; /* next batch's first enqueue fails */
  if(mode==3)q.fail_after=6; /* five MAPs reached the ring */
  for(unsigned i=1;i<OPGPU_MAP_BATCH;i++)s.command[i].busy=false;
  event(&s,0x51,1,8,91);used(&s,0);wait_done(&cold);
  if(mode==3){
   wait_published(&s,6);
   /* gc_publish retained the entire attempted batch; missing mappings must
    * cause production cleanup to quarantine, rather than release pages. */
  }else{
   wait_published(&s,17);assert(q.published_count==17);
   retire_maps(&s,1,16);
  }
 }
 uint64_t until=get_cyclecount()+2000000000;
 while(!gc.done){assert(get_cyclecount()<until);msleep(&s,&s.mtx,0,"test",1);}
 if(mode==0){
  assert(gc.error==0&&capacity_retries&&!s.dead&&!sa.gpu_failed);
  assert(!unmaps&&held_exports==1&&r->exported==r->size&&!quarantined);
 }else if(mode==1){
  assert(gc.error==0&&!sa.gpu_busy&&!sa.gpu_failed&&r->exported==r->size);
  wait_published(&s,18);used(&s,17);
 }else if(mode==2){
  assert(gc.error==ENOSPC&&unmaps==1&&!s.dead&&!sa.gpu_failed);
  assert(!held_exports&&!sa.gpu_exports&&!quarantined);
 }else{
  assert(gc.error==EFAULT&&s.dead&&sa.gpu_failed&&quarantined&&held_exports==1);
  assert(r->exported==r->size&&unmaps==1);
  for(unsigned i=1;i<6;i++)used(&s,i);
  (void)opgpu_reap(&s,NULL); /* model reset/drain before test-only freeing */
 }
 if(mode!=0)wait_done(&young);
 if(mode==1)assert(young.x.error==0&&young.x.published);
 if(mode==2)assert(young.x.error==ENOSPC&&!young.x.published);
 if(mode==3)assert(young.x.error==ENXIO&&!young.x.published);
 /* Partial publication can poison the ring before the completed cold caller
  * wakes; production gives dead-transport status precedence over success. */
 assert(cold.x.published&&(cold.x.error==0||(mode==3&&cold.x.error==ENXIO)));
 mtx_unlock(&s.mtx);
 assert(!pthread_join(cold_thread,NULL));assert(!pthread_join(gc_thread,NULL));
 if(mode!=0)assert(!pthread_join(young_thread,NULL));
 if(mode<=1){
  mtx_lock(&sa.lock);assert(gc_revoke(&sa,0,UINT64_MAX,9,NULL)==0);mtx_unlock(&sa.lock);
  assert(unmaps==1&&!held_exports&&!quarantined);
 }
 if(mode==3)gc_unpin(r); /* quarantined pages are modeled heap objects only */
 assert(!pthread_mutex_destroy(&sa.lock));assert(!pthread_mutex_destroy(&s.mtx));
 assert(!pthread_rwlock_destroy(&s.run));
}
