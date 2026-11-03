/* Primitive doubles only: production submit, scanout and fork gate run below.
 * READ race schedules, not new retail measurements. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef int64_t sbintime_t;
struct sx { bool locked; };
struct gc_export { struct gc_export *next; uint64_t va, size, exported; uint32_t ctx, attr; };
struct sce_aspace {
    struct sx lock;
    unsigned fork_copies;
    bool gpu_busy, gpu_failed;
    void *gpu_changing;
    struct gc_export *gpu_exports;
};
struct sce_proc { struct sce_aspace *aspace; uint32_t gpu_context; uint64_t gpu_epoch, gpu_submit; };
struct proc { struct sce_proc *sp; };
struct thread { struct proc *td_proc; };
struct gc_target { struct proc *process; struct sce_proc *state; uint32_t execution_fault, eop_ident; };
struct opgpu_transfer { bool present; uint64_t epoch; };
struct orbis_gc_ib { uint32_t header, low, high, words; };
static struct sce_aspace space;
static struct sce_proc state = { .aspace = &space, .gpu_context = 1, .gpu_epoch = 1 };
static struct proc process = { &state };
static struct thread td = { &process };
static bool graphics = true, repinned, scanout_race, contend_after_fork;
static int submit_sleeps, fork_sleeps, revokes, pins, sends;
static int lock_error, submit_error, fork_error, revoke_error;
static uint64_t sent_flip;
static uint32_t sent_ident;
static struct sce_proc *sce_proc_get(struct proc *p) { return p->sp; }
#define SA_XLOCKED 1
#define PCATCH 1
#define KASSERT(c,m) assert(c)
#define sx_assert(s,m) assert((s)->locked)
#define trunc_page(n) ((n) & ~4095ULL)
#define round_page(n) (((n) + 4095) & ~4095ULL)
#define M_GC_EXEC 0
#define M_WAITOK 0
#define M_ZERO 0
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) free(p)
static void sx_xlock(struct sx *s) { assert(!s->locked); s->locked = true; }
static void sx_xunlock(struct sx *s) { assert(s->locked); s->locked = false; }
static int sx_xlock_sig(struct sx *s) {
    if (lock_error) return lock_error;
    sx_xlock(s); return 0;
}
static void orbis_graphics_leave(void) { assert(graphics); graphics = false; }
static void orbis_graphics_enter(void) { assert(!graphics); graphics = true; }
static int sx_sleep(void *chan, struct sx *s, int flags, const char *name, int ticks) {
    assert(chan == &space && s == &space.lock && flags == PCATCH && !ticks);
    sx_xunlock(s);
    if (!strcmp(name, "gcsubmit")) {
        assert(!graphics && !space.fork_copies);
        submit_sleeps++;
        space.gpu_busy = false; space.gpu_changing = NULL;
        /* A copying fork starts during the submit's contention sleep. */
        space.fork_copies = 1;
        sx_xlock(s); return submit_error;
    }
    assert(!strcmp(name, "scefork") && !space.gpu_busy);
    fork_sleeps++;
    space.fork_copies = 0;
    if (scanout_race) repinned = true;
    /* The gate wait itself can admit a competing revoke. Submit must
     * recheck gpu_changing as well, then recheck fork after its next sleep. */
    if (contend_after_fork) { space.gpu_changing = &space; contend_after_fork = false; }
    sx_xlock(s); return fork_error;
}
/* GATE */
static int opgpu_transfer(struct opgpu_transfer *p) { p->present = true; p->epoch = 1; return 0; }
static int gc_revoke(struct sce_aspace *sa, uint64_t lo, uint64_t hi,
    uint32_t ctx, void *object) {
    assert(sa->lock.locked && lo < hi && ctx == 1 && !object);
    revokes++; repinned = false;
    if (scanout_race && revokes == 1) {
        sx_xunlock(&sa->lock); sa->fork_copies = 1; sx_xlock(&sa->lock);
    }
    return revoke_error;
}
static int gc_pin(struct thread *t, struct gc_export **out, uint64_t lo, uint64_t hi) {
    assert(t == &td && out == &space.gpu_exports && lo < hi);
    assert(space.lock.locked && !space.fork_copies && space.gpu_busy && !repinned);
    assert(!space.gpu_changing);
    pins++; return 0;
}
static int gc_publish(struct sce_proc *sp) { assert(sp == &state && !space.lock.locked); return 0; }
static int gc_retire_submit(struct sce_aspace *sa, uint32_t ctx, int error, uint32_t code) {
    assert(sa == &space && ctx == 1 && !code && graphics && !sa->lock.locked);
    sa->gpu_busy = false; return error;
}
static sbintime_t sbinuptime(void) { return 0; }
static void gc_phase(const char *name, uint64_t id, sbintime_t start) { (void)name; (void)id; (void)start; }
static int orbis_gpu_context(struct thread *t) { assert(t == &td && space.gpu_busy); return 0; }
static int orbis_dce_take(struct thread *t, uint64_t token) { (void)t; (void)token; return 0; }
static int orbis_dce_surface(struct thread *t, uint64_t token, uint64_t *va, uint64_t *size) {
    (void)t; (void)token; *va = 0x10000; *size = 0x4000; return 0;
}
static int orbis_dce_finish(struct thread *t, uint64_t token, uint64_t id, bool ok) {
    (void)t; (void)token; (void)id; (void)ok; return 0;
}
static int gc_send(uint64_t epoch, uint32_t ctx, uint16_t type, const void *body,
    size_t size, uint64_t id, struct gc_target *target) {
    assert(epoch == 1 && ctx == 1 && type == 0x30 && body && size && id && target);
    assert(!graphics && !space.lock.locked && space.gpu_busy && !space.fork_copies);
    uint32_t queue,flags,count;
    memcpy(&queue,(const char *)body+4,4);memcpy(&flags,(const char *)body+24,4);
    memcpy(&count,(const char *)body+28,4);memcpy(&sent_flip,(const char *)body+16,8);
    assert(queue==0 && flags==0 && count==1 && size==48);
    sent_ident=target->eop_ident;sends++; return 0;
}
/* SCANOUT */
/* SUBMIT */
static void reset(void) {
    memset(&space, 0, sizeof(space));
    graphics = true; repinned = scanout_race = contend_after_fork = false;
    submit_sleeps = fork_sleeps = revokes = pins = sends = 0;
    lock_error = submit_error = fork_error = revoke_error = 0;
    sent_flip=0;
}
int main(void) {
    struct orbis_gc_ib ib = { .words = 1 };
    reset();
    assert(!orbis_gc_forward_flip(&td,&ib,1,0,0x123456789abcdef0ULL));
    assert(sent_ident==0x40 && sent_flip==0x123456789abcdef0ULL && sends==1 && pins==2 && graphics && !space.gpu_busy);
    reset();
    assert(!orbis_gc_forward_flip(&td,&ib,1,3,0) && sent_ident==0x41 && sends==1);
    /* Busy submit and in-flight revoke both use gcsubmit. Cover another
     * contender admitted during scefork as well as a single wakeup. */
    for (unsigned busy = 0; busy < 2; busy++) for (unsigned again = 0; again < 2; again++) {
        reset(); space.gpu_busy = busy;
        space.gpu_changing = busy ? NULL : &space;
        contend_after_fork = again;
        assert(!orbis_gc_forward_flip(&td, &ib, 1, 0, 0));
        assert(submit_sleeps == 1 + (int)again && fork_sleeps == submit_sleeps);
        assert(pins == 1 && sends == 1 && !space.gpu_busy && !space.lock.locked && graphics);
    }
    const int errors[] = { EINTR, 85 }; /* FreeBSD ERESTART */
    for (unsigned i = 0; i < 2; i++) for (unsigned at_fork = 0; at_fork < 2; at_fork++) {
        reset(); space.gpu_busy = true;
        if (at_fork) fork_error = errors[i]; else submit_error = errors[i];
        assert(orbis_gc_forward_flip(&td, &ib, 1, 0, 0) == errors[i]);
        assert(!pins && !sends && !space.lock.locked && graphics && !space.gpu_busy);
    }
    struct gc_export cached = { .va = 0x10000, .size = 0x4000, .ctx = 1 };
    for (unsigned i = 0; i < 3; i++) {
        reset(); space.gpu_exports = &cached; scanout_race = true;
        fork_error = i ? errors[i-1] : 0;
        assert(orbis_gpu_scanout(&td, 0x10000, 0x4000) == fork_error);
        assert(revokes == (i ? 1 : 2) && fork_sleeps == 1 && pins == (i ? 0 : 1));
        assert(!space.lock.locked && !space.gpu_busy && graphics);
    }
    reset(); space.gpu_exports = &cached; revoke_error = EIO;
    assert(orbis_gpu_scanout(&td, 0x10000, 0x4000) == EIO && !pins && !fork_sleeps);
    reset(); lock_error = EINTR;
    assert(orbis_gc_forward_flip(&td, &ib, 1, 0, 0) == EINTR && graphics && !space.lock.locked);
    puts("GC fork admission PASS");
    return 0;
}
