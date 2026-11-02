/* Kernel primitives only; production fork code follows this shim. */
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define MALLOC_DECLARE(x)
#define RFPROC 0x10
#define RFMEM 0x20
#define RFFDG 4
#define RFCFDG 0x1000
#define RFPPWAIT 0x80000000
#define PCATCH 1
#define SA_SLOCKED 1
#define sx_slock sx_xlock
#define sx_sunlock sx_xunlock
#ifndef ERESTART
#define ERESTART 85
#endif
static _Atomic int sleeping, interrupt_wait, interrupt_lock;
static int sx_xlock_sig(struct sx *s) {
 int error=atomic_exchange(&interrupt_lock, 0); /* the errno to return */
 if (error) return error;
 sx_xlock(s); return 0;
}
static int sx_sleep(void *chan, struct sx *s, int flags, const char *name, int ticks) {
 (void)chan; (void)flags; (void)name; (void)ticks;
 assert(sce_locked == 1); sce_locked--; sleeping++;
 int error=0;
 if ((error=atomic_exchange(&interrupt_wait, 0)) != 0) {}
 else assert(!pthread_cond_wait(&s->cv, &s->mutex));
 sleeping--; sce_locked++; return error;
}
static void wakeup(void *chan) {
 struct sce_aspace *sa=chan;
 assert(!pthread_cond_broadcast(&sa->lock.cv));
}
struct fork_req { int fr_flags; int *fr_pidp; };
struct orbis_fork_args { int dummy; };
struct orbis_vfork_args { int dummy; };
struct orbis_rfork_args { int flags; };
typedef void *eventhandler_tag;
#define EVENTHANDLER_PRI_ANY 0
static void (*handler)(void *, struct proc *, struct proc *, int);
#define EVENTHANDLER_REGISTER(event, fn, arg, pri) (handler=(fn), (void *)1)
#define EVENTHANDLER_DEREGISTER(event, tag) do { (void)(tag); handler=NULL; } while (0)
static int logs;
static void sce_unsupported(struct thread *td, const char *name, const char *fmt, ...) {
 (void)td; (void)name; (void)fmt; logs++;
}
static void vm_map_lock_read(struct vm_map *m) { assert(!m->readers); m->readers++; }
static void vm_map_unlock_read(struct vm_map *m) { assert(m->readers==1); m->readers--; }
static struct vmspace parent_vm={.vm_ssize=512, .snapshot=1234}, child_vm;
static struct proc parent={.mutex=PTHREAD_MUTEX_INITIALIZER,.p_sysent=(void *)1,.p_vmspace=&parent_vm};
static struct proc child={.mutex=PTHREAD_MUTEX_INITIALIZER,.p_sysent=(void *)1,.p_vmspace=&child_vm};
static struct thread parent_td={.td_proc=&parent};
static struct thread child_td={.td_proc=&child};
static _Thread_local struct thread *active_fork_td;
#define curthread active_fork_td
#define FIRST_THREAD_IN_PROC(p) ((void)(p), &child_td)
/* Scheduling records have their own production-adapter harness. Here check
 * that process fork invokes their copy after publishing child process state. */
static int thread_copies;
static void sce_thread_fork(struct thread *td, struct thread *newtd) {
 assert(td==active_fork_td && newtd==&child_td && child.p_emuldata);
 thread_copies++;
}
static int fork_error, calls;
static void (*during_fork)(void);
static int fork1(struct thread *td, struct fork_req *fr) {
 assert(!sce_locked); calls++;
 if(during_fork) during_fork();
 if(fork_error) return fork_error;
 child.p_sysent=td->td_proc->p_sysent;
 child_vm.vm_ssize=0; /* native vmspace_fork loses fixed stack accounting */
 child_vm.snapshot=td->td_proc->p_vmspace->snapshot;
 child.p_vmspace=(fr->fr_flags & RFMEM) ? td->td_proc->p_vmspace : &child_vm;
 assert(!child.p_emuldata);
 active_fork_td=td;
 int before=thread_copies;
 handler(NULL,td->td_proc,&child,fr->fr_flags);
 assert(thread_copies==before+1);
 active_fork_td=NULL;
 *fr->fr_pidp=42;
 return 0;
}

static void (*during_revoke)(struct sce_aspace *);
static int sce_gpu_revoke(struct sce_aspace *sa, uint64_t start, uint64_t end) {
 (void)start;(void)end;assert(sce_locked);
 if(during_revoke) {
  sx_xunlock(&sa->lock);
  during_revoke(sa);
  sx_xlock(&sa->lock);
 }
 return 0;
}
