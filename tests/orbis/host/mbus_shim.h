/* Execute both production HID state and Mbus adapters in one host process. */
#include "hid_shim.h"
#define M_SCEMBUS 0
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
#define MA_OWNED 1
#define POLLIN 1
#define POLLRDNORM 0x40
#define EVFILT_READ (-1)
#define EVFILT_WRITE (-2)
#define EV_ERROR 0x4000
struct filterops {
 int f_isfd; void (*f_detach)(struct knote *); int (*f_event)(struct knote *,long);
};
struct knote {
 void *kn_hook; struct filterops *kn_fop; int kn_filter,kn_flags; long kn_data;
};
struct knlist { struct mtx *lock; struct knote *kn; };
struct selinfo { struct knlist si_note; unsigned registrations,wakes; };
static void mtx_assert(struct mtx *m,int mode) { (void)m;assert(mode==MA_OWNED && held_locks); }
static void knlist_init_mtx(struct knlist *list,struct mtx *m) { list->lock=m; }
static void knlist_destroy(struct knlist *list) { assert(!list->kn); }
static void knlist_add(struct knlist *list,struct knote *kn,int locked) {
 assert(!locked && !list->kn);list->kn=kn;
}
static void knlist_remove(struct knlist *list,struct knote *kn,int locked) {
 assert(!locked && list->kn==kn);list->kn=NULL;
}
static void notify(struct knlist *list,long hint) {
 if(list->kn) list->kn->kn_fop->f_event(list->kn,hint);
}
#define KNOTE_LOCKED(list,hint) notify(list,hint)
static void wakeup(void *chan) { assert(chan); }
static void selrecord(struct thread *t,struct selinfo *s) { assert(t);s->registrations++; }
static void selwakeup(struct selinfo *s) { s->wakes++; }
static void seldrain(struct selinfo *s) { (void)s; }
static void (*during_copy)(void);
static int uiomove(void *from,int n,struct uio *uio) {
 assert(!held_locks && n<=uio->uio_resid);
 if(during_copy) during_copy();
 if(!uio->buf) return EFAULT;
 memcpy(uio->buf,from,n);uio->buf+=n;uio->uio_resid-=n;return 0;
}
