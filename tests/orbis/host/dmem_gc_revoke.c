/* Primitive doubles only: production Release and GC revoke run together.
 * An admitted submit completes at the later type's deterministic sleep. */
#include <stdio.h>
#define __packed __attribute__((packed))
#define M_GC_EXEC 0
#define PAGE_MASK 4095
#define atop(x) ((x) / 4096)
#define atomic_add_int(p,n) (*(p) += (n))
#define atomic_store_rel_int(p,n) (*(p) = (n))
struct page { unsigned holds; };
typedef struct page *vm_page_t;
/* STRUCTURE */
static unsigned held_exports, quarantined, sends, submit_completions;
static const char *revoke_sleep;
static struct page pages[2][4];

static void assert_revoked(void) {
 assert(aspace.lock.locked && !aspace.fork_copies);
 assert(!aspace.gpu_exports && !aspace.gpu_revoking && !held_exports);
}
static void wakeup(struct sce_aspace *sa) { assert(sa->lock.locked); }
static void gc_unpin(struct gc_export *list) {
 while(list) {
  struct gc_export *next=list->next;
  for(unsigned i=0;i<list->count;i++) assert(list->pages[i]->holds--==1);
  vm_object_deallocate(list->object);held_exports--;
  free(list->pages,0);free(list,0);list=next;
 }
}
static int gc_send(uint64_t epoch, uint32_t ctx, uint16_t type, const void *body,
 size_t size, uint64_t id, void *target) {
 (void)epoch;(void)ctx;(void)body;(void)size;(void)id;(void)target;
 assert(!aspace.lock.locked && !sce_dmem_lock.locked && type==0x21);
 sends++;return 0;
}
/* HELPERS */

static void cache_export(unsigned type, unsigned slot) {
 assert(aspace.lock.locked);
 struct gc_export *r=malloc(sizeof(*r),0,M_ZERO);
 r->object=aspace.dmem[0].objects[type];vm_object_reference(r->object);
 r->va=0x880000000ULL+slot*0x4000;r->offset=slot*0x4000;
 r->size=r->exported=0x4000;r->ctx=1;r->epoch=1;r->count=4;
 r->pages=malloc(sizeof(*r->pages)*r->count,0,M_ZERO);
 for(unsigned i=0;i<r->count;i++) {
  assert(!pages[slot][i].holds);pages[slot][i].holds=1;r->pages[i]=&pages[slot][i];
 }
 r->next=aspace.gpu_exports;aspace.gpu_exports=r;held_exports++;
}
static int sx_sleep(void *chan, struct sx *lock, int flags, const char *name, int ticks) {
 if(flags==PCATCH) return gate_sleep(chan,lock,flags,name,ticks);
 assert(chan==&aspace && lock==&aspace.lock && !sce_dmem_lock.locked);
 assert(revoke_sleep && !strcmp(name,revoke_sleep) && !submit_completions);
 sx_xunlock(lock);
 sx_xlock(lock); /* deterministic completion by the competing submit */
 if(!strcmp(name,"gcchange")) aspace.gpu_changing=NULL;
 else assert(!strcmp(name,"gcrevoke") && aspace.gpu_busy);
 cache_export(0,0);aspace.gpu_busy=false;submit_completions++;
 sx_xunlock(lock);
 sx_xlock(lock);return 0;
}

static void release_race(unsigned long command, const char *sleep) {
 dreset();select_profile(0);
 struct sce_dmem_alloc_args a={0,0x8000,0x4000,0,0,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&a) && a.start==0);
 a=(struct sce_dmem_alloc_args){0x4000,0x8000,0x4000,0,3,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&a) && a.start==0x4000);
 assert(!probe(0x880000000ULL,0x4000,0x33,1,10,0,0x880000000ULL,0));
 assert(!probe(0x880004000ULL,0x4000,0x33,1,10,0x4000,0x880004000ULL,0));
 sx_xlock(&aspace.lock);cache_export(3,1);
 if(!strcmp(sleep,"gcchange")) aspace.gpu_changing=&td;
 else aspace.gpu_busy=true;
 sx_xunlock(&aspace.lock);
 revoke_sleep=sleep;sends=submit_completions=0;
 uint64_t drops=aspace.gpu_revoke_drops;
 struct sce_dmem_release_args release={0,0x8000};
 assert(!dio(0,command,&release));
 assert(submit_completions==1 && sends==2 && !held_exports && !quarantined);
 /* One contention sleep and two unlocked UNMAP sends, then a stable pass. */
 assert(aspace.gpu_revoke_drops-drops==3);
 assert(!aspace.lock.locked && !aspace.fork_copies && !aspace.gpu_changing);
 assert(!allocation_count() && !mapped(0x880000000ULL) && !mapped(0x880004000ULL));
 assert(removal_count()==4); /* both allocation ranges in both type objects */
 for(unsigned i=0;i<2;i++) for(unsigned j=0;j<4;j++) assert(!pages[i][j].holds);
}
int main(void) {
 (void)revoke_charge; /* unused VM-only fault injection */
 const unsigned long commands[]={SCE_DMEM_RELEASE,SCE_DMEM_CHECKED_RELEASE};
 for(unsigned i=0;i<nitems(commands);i++) {
  release_race(commands[i],"gcrevoke");
  release_race(commands[i],"gcchange");
 }
 dreset();sce_dmem_destroy(&aspace);assert(!objects);
 puts("dmem GC revoke sweep PASS");return 0;
}
