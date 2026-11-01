/* Minimal knote environment; the filter and translation run from sce_event.c. */
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/types.h>
#ifndef __offsetof
#define __offsetof __builtin_offsetof
#endif
#include <compat/sce/sce_event.h>
#define EVFILT_USER (-11)
#define EVFILT_TIMER (-7)
#define EVFILT_SENDFILE (-12)
#define EV_ADD 1
#define EV_CLEAR 0x20
#define EV_ERROR 0x4000
#define NOTE_NSECONDS 4
#define EVENT_REGISTER 1
#define EVENT_PROCESS 2
struct bintime { int64_t sec; uint64_t frac; };
struct kevent {
    uint64_t ident;
    short filter;
    unsigned short flags;
    unsigned int fflags;
    int64_t data;
    void *udata;
    uint64_t ext[4];
};
struct knote {
    struct kevent kn_kevent;
    void *kn_hook;
    int kn_hookid;
    unsigned int kn_sfflags;
    int64_t kn_sdata;
};
#define kn_flags kn_kevent.flags
#define kn_data kn_kevent.data
#define kn_fflags kn_kevent.fflags
struct knlist { struct knote *notes[8]; unsigned n; };
struct sce_proc { struct knlist events; unsigned refs; };
static void refcount_acquire(unsigned *r) {(*r)++;}
static void sce_proc_release(struct sce_proc *s) {assert(s->refs>0);s->refs--;}
struct proc { void *p_sysent; struct sce_proc *p_emuldata; };
static int sony_sysvec;
static void *sce_exec_sysvec = &sony_sysvec;
static struct sce_proc state;
static struct proc process = { &sony_sysvec, &state }, *curproc = &process;
static struct sce_proc *sce_proc_get(struct proc *p) { return p->p_emuldata; }
static void knlist_add(struct knlist *l, struct knote *k, int locked) {
    (void)locked; assert(l->n < 8); l->notes[l->n++] = k;
}
static void knlist_remove(struct knlist *l, struct knote *k, int locked) {
    (void)locked;
    for (unsigned i = 0; i < l->n; i++) if (l->notes[i] == k) {
        l->notes[i] = l->notes[--l->n]; return;
    }
    abort();
}
struct filterops {
    int f_isfd;
    int (*f_attach)(struct knote *);
    void (*f_detach)(struct knote *);
    int (*f_event)(struct knote *, long);
    void (*f_touch)(struct knote *, struct kevent *, u_long);
};
static void knote_post(struct knlist *, long);
#define KNOTE_UNLOCKED(l, h) knote_post(l, h)
#define panic(...) abort()
static int copyin(const void *s, void *d, size_t n) {
    if ((uintptr_t)s < 4096) return EFAULT;
    memcpy(d, s, n); return 0;
}
static int copyout(const void *s, void *d, size_t n) {
    memcpy(d, s, n); return 0;
}

#ifndef MIN
#define MIN(a,b) ((a)<(b)?(a):(b))
#endif

#define SDT_PROVIDER_DECLARE(...)
#define SDT_PROBE_DEFINE3(...)
#define SDT_PROBE3(...)
