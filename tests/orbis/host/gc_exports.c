/* Primitive doubles for the production export helpers; ASan/UBSan enabled. */
#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sched.h>
typedef unsigned int u_int;
struct object { int refs; };
struct page { int holds; };
typedef struct object *vm_object_t;
typedef struct page *vm_page_t;
/* STRUCTURE */
struct sx { pthread_mutex_t mutex; pthread_cond_t cv; };
struct sce_aspace {
    struct sx lock;
    struct gc_export *gpu_exports, *gpu_revoking;
    uint64_t gpu_revoke_drops;
    unsigned gpu_busy; bool gpu_failed;
    void *gpu_changing;
};
static _Thread_local int locked;
static unsigned held_exports, quarantined;
static int sleeping, sending, block_send, fail_send;
static bool graphics_held = true;
static void orbis_graphics_leave(void) { assert(graphics_held); graphics_held = false; }
static void orbis_graphics_enter(void) { assert(!graphics_held); graphics_held = true; }
static uint64_t sent_va[16], sent_size[16];
static unsigned sends;
static pthread_mutex_t wire = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t wire_cv = PTHREAD_COND_INITIALIZER;
#define __packed __attribute__((packed))
#define M_GC_EXEC 0
#define M_WAITOK 0
#define PAGE_MASK 4095
#define atop(x) ((x) / 4096)
#define MIN(a,b) ((a) < (b) ? (a) : (b))
#define MAX(a,b) ((a) > (b) ? (a) : (b))
#define KASSERT(c,m) assert(c)
#define SA_XLOCKED 1
#define sx_assert(s,m) assert(locked)
#define curthread ((void *)1)
#define malloc(n,t,f) malloc(n)
#define free(p,t) free(p)
#define atomic_add_int(p,n) __atomic_fetch_add(p,n,__ATOMIC_SEQ_CST)
#define atomic_store_rel_int(p,n) __atomic_store_n(p,n,__ATOMIC_RELEASE)
static void sx_xlock(struct sx *s) { assert(!locked);pthread_mutex_lock(&s->mutex);locked=1; }
static void sx_xunlock(struct sx *s) { assert(locked);locked=0;pthread_mutex_unlock(&s->mutex); }
static int sx_sleep(void *chan, struct sx *s, int flags, const char *name, int ticks) {
    (void)chan;(void)flags;(void)name;(void)ticks;
    assert(locked);locked=0;__atomic_add_fetch(&sleeping,1,__ATOMIC_SEQ_CST);
    pthread_cond_wait(&s->cv,&s->mutex);
    __atomic_sub_fetch(&sleeping,1,__ATOMIC_SEQ_CST);locked=1;return 0;
}
static void wakeup(struct sce_aspace *sa) { pthread_cond_broadcast(&sa->lock.cv); }
static void vm_object_reference(vm_object_t object) { object->refs++; }
static void gc_unpin(struct gc_export *list) {
    while(list) {
        struct gc_export *next=list->next;
        for(unsigned i=0;i<list->count;i++) assert(list->pages[i]->holds--==1);
        assert(list->object->refs-->0);held_exports--;
        free(list->pages,0);free(list,0);list=next;
    }
}
static int gc_send(uint64_t epoch, uint32_t ctx, uint16_t ty, const void *body,
    size_t size, uint64_t id, void *target) {
    (void)epoch;(void)ctx;(void)size;(void)id;(void)target;
    assert(!locked && ty==0x21);
    pthread_mutex_lock(&wire);
    memcpy(&sent_va[sends],(const char *)body+4,8);
    memcpy(&sent_size[sends],(const char *)body+12,8);sends++;
    __atomic_store_n(&sending,1,__ATOMIC_SEQ_CST);pthread_cond_broadcast(&wire_cv);
    while(block_send) pthread_cond_wait(&wire_cv,&wire);
    pthread_mutex_unlock(&wire);return fail_send ? EIO : 0;
}
/* HELPERS */
static struct sce_aspace space={.lock={PTHREAD_MUTEX_INITIALIZER,PTHREAD_COND_INITIALIZER}};
static struct object object;
static struct page pages[3];
static struct gc_export *populate(void) {
    struct gc_export *r=calloc(1,sizeof(*r));
    r->object=&object;object.refs=1;
    r->va=0x10000;r->size=r->exported=0x3000;r->count=3;
    r->ctx=1;r->epoch=1;
    r->pages=calloc(3,sizeof(*r->pages));
    for(unsigned i=0;i<3;i++) { pages[i].holds=1;r->pages[i]=&pages[i]; }
    space.gpu_exports=r;space.gpu_failed=false;held_exports=1;sends=0;
    return r;
}
static void *revoke_middle(void *unused) {
    (void)unused;sx_xlock(&space.lock);
    assert(sce_gpu_revoke(&space,0x11000,0x12000)==0);
    sx_xunlock(&space.lock);return NULL;
}
static void await(int *value) { while(!__atomic_load_n(value,__ATOMIC_SEQ_CST)) sched_yield(); }
int main(void) {
    struct gc_export *saved = populate(); space.gpu_busy = true;
    assert(gc_retire_submit(&space, 1, EINVAL, OPGPU_E_BAD_PACKET) == 0);
    assert(!locked && graphics_held && !space.gpu_busy && !space.gpu_failed);
    assert(space.gpu_exports == saved && held_exports == 1 && object.refs == 1);
    assert(saved->exported == 0x3000 && sends == 0);
    for(unsigned i=0;i<3;i++) assert(pages[i].holds == 1);
    /* A subsequent valid submit retains the same mappings; a real VM revoke
     * still retires all pins and object ownership exactly once. */
    space.gpu_busy = true;
    assert(gc_retire_submit(&space, 1, 0, 0) == 0 && sends == 0);
    sx_xlock(&space.lock);
    assert(sce_gpu_revoke(&space, 0, UINT64_MAX) == 0);
    assert(sends == 1 && !held_exports && !object.refs);
    sx_xunlock(&space.lock);
    const int failed[] = { EFAULT, ETIMEDOUT, EIO, EINVAL };
    const uint32_t codes[] = { OPGPU_E_BAD_ADDRESS, OPGPU_E_BAD_PACKET, OPGPU_E_BAD_PACKET, 0 };
    for(unsigned i=0;i<4;i++) {
        populate(); space.gpu_busy = true;
        assert(gc_retire_submit(&space, 1, failed[i], codes[i]) == failed[i]);
        assert(!locked && graphics_held && sends == 1 && !held_exports && !object.refs);
    }
    populate();sx_xlock(&space.lock);
    assert(sce_gpu_revoke(&space,0x11000,0x12000)==0);
    assert(sends==1 && sent_va[0]==0x11000 && sent_size[0]==0x1000);
    assert(held_exports==2 && object.refs==2 && pages[1].holds==0);
    assert(space.gpu_exports->va==0x10000 && space.gpu_exports->size==0x1000);
    assert(space.gpu_exports->next->va==0x12000 && space.gpu_exports->next->size==0x1000);
    assert(sce_gpu_revoke_object(&space,&object,0,UINT64_MAX)==0);
    assert(!held_exports && !object.refs);sx_xunlock(&space.lock);

    populate();space.gpu_busy=2;pthread_t revoker, overlap;
    pthread_create(&revoker,NULL,revoke_middle,NULL);await(&sleeping);
    assert(gc_retire_submit(&space,1,0,0)==0&&space.gpu_busy==1&&sends==0&&held_exports==1);
    sx_xlock(&space.lock);
    assert(sce_gpu_revoke(&space,0x40000,0x41000)==0); /* unrelated mmap */
    assert(sends==0);sx_xunlock(&space.lock);
    assert(gc_retire_submit(&space,1,0,0)==0);
    pthread_join(revoker,NULL);
    sx_xlock(&space.lock);assert(sce_gpu_revoke(&space,0,UINT64_MAX)==0);sx_xunlock(&space.lock);

    populate();sending=0;block_send=1;
    pthread_create(&revoker,NULL,revoke_middle,NULL);await(&sending);
    sx_xlock(&space.lock);
    assert(space.gpu_revoking && sce_gpu_revoke(&space,0x40000,0x41000)==0);
    sx_xunlock(&space.lock);
    pthread_create(&overlap,NULL,revoke_middle,NULL);await(&sleeping);
    pthread_mutex_lock(&wire);block_send=0;pthread_cond_broadcast(&wire_cv);pthread_mutex_unlock(&wire);
    pthread_join(revoker,NULL);pthread_join(overlap,NULL);assert(sends==1);
    sx_xlock(&space.lock);assert(sce_gpu_revoke(&space,0,UINT64_MAX)==0);sx_xunlock(&space.lock);

    struct gc_export *retained=populate();fail_send=1;sx_xlock(&space.lock);
    assert(sce_gpu_revoke(&space,0,UINT64_MAX)==EIO);
    assert(space.gpu_failed && quarantined && held_exports==1 && object.refs==1);
    assert(sce_gpu_revoke(&space,0,UINT64_MAX)==EIO);
    gc_unpin(retained); /* simulated VM destruction: host-only teardown */
    sx_xunlock(&space.lock);
    puts("partial revoke, in-flight wait, unrelated mmap, quarantine PASS");
}
