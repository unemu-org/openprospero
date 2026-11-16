/* Faultable kernel services around the production handler (test_rdup.py).
 * Lock assertions model ownership; this is not a WITNESS kernel run. */
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define PGET_NOTWEXIT 0x10
#define PGET_NOTID 0x40
#define P_WEXIT 1
#define DFLAG_PASSABLE 1
#define FD_RESOLVE_BENEATH 2
#define O_RESOLVE_BENEATH 0x800
struct ucred { void *cr_prison; };
struct proc { int p_flag; struct ucred *p_ucred; };
struct thread { struct ucred *td_ucred; long td_retval[2]; };
struct orbis_rdup_args { int pid, fd; };
struct filecaps { int *ioctls; };
struct fileops { int fo_flags; };
struct file { struct fileops *f_ops; };

static struct ucred caller_cred, source_cred;
static struct proc source_proc = {0, &source_cred};
static struct thread td = {&caller_cred, {0, 0}};
static struct fileops ops;
static struct file file = {&ops};
static int locked, held, blocked, refs, caps_live, caps_freed;
static int lookup_error, debug_error, remote_error, install_error;
static int exit_after_wait, jail_after_wait, close_after_get;
static int lookup_calls, debug_calls, remote_calls, installs, drops, flags_seen;
static int *installed_caps;

static void proc_lock(struct proc *p)
{
    assert(p == &source_proc && !locked); locked = 1;
}
static void proc_unlock(struct proc *p)
{
    assert(p == &source_proc && locked); locked = 0;
}
#define PROC_LOCK(p) proc_lock(p)
#define PROC_UNLOCK(p) proc_unlock(p)
static void hold(struct proc *p)
{
    assert(p == &source_proc && locked && !held); held = 1;
}
static void rele(struct proc *p)
{
    assert(p == &source_proc && locked && held && !blocked); held = 0;
}
#define _PHOLD(p) hold(p)
#define _PRELE(p) rele(p)
static int pget(int pid, int flags, struct proc **p)
{
    lookup_calls++;
    assert(pid > 0 && flags == (PGET_NOTWEXIT | PGET_NOTID));
    if (lookup_error) return lookup_error;
    *p = &source_proc; PROC_LOCK(*p); return 0;
}
static void execve_block_wait(struct thread *t, struct proc *p)
{
    assert(t == &td && p == &source_proc && locked && held && !blocked);
    /* Simulate the invariants changing while block_wait dropped the lock. */
    if (exit_after_wait) p->p_flag |= P_WEXIT;
    if (jail_after_wait) source_cred.cr_prison = (void *)2;
    blocked = 1;
}
static void execve_unblock(struct thread *t, struct proc *p)
{
    assert(t == &td && p == &source_proc && locked && held && blocked);
    blocked = 0;
}
static int p_candebug(struct thread *t, struct proc *p)
{
    assert(t == &td && p == &source_proc && locked && held && blocked);
    debug_calls++; return debug_error;
}
static int fget_remote(struct thread *t, struct proc *p, int fd,
    struct filecaps *caps, uint8_t *flags, struct file **fp)
{
    assert(t == &td && p == &source_proc && !locked && held && blocked);
    assert(debug_calls == 1 && fd == 7);
    remote_calls++;
    if (remote_error) return remote_error;
    refs++; *fp = &file; *flags = 1 | FD_RESOLVE_BENEATH; /* source CLOEXEC */
    caps->ioctls = malloc(sizeof(int)); assert(caps->ioctls);
    *caps->ioctls = 123; caps_live++;
    if (close_after_get) refs--; /* source close after the snapshot */
    return 0;
}
static int finstall(struct thread *t, struct file *fp, int *fd, int flags,
    struct filecaps *caps)
{
    assert(t == &td && fp == &file && !locked && held && blocked && refs > 0);
    assert(caps->ioctls && *caps->ioctls == 123);
    installs++; flags_seen = flags;
    if (install_error) return install_error;
    refs++; *fd = 3;
    installed_caps = caps->ioctls; caps->ioctls = NULL;
    return 0;
}
static void fdrop(struct file *fp, struct thread *t)
{
    assert(fp == &file && t == &td && !locked && refs > 0);
    refs--; drops++;
}
static void filecaps_free(struct filecaps *caps)
{
    assert(!locked);
    if (caps->ioctls) { free(caps->ioctls); caps->ioctls = NULL; caps_live--; }
    caps_freed++;
}

static void sce_rdup_log_failure(struct thread *t, int pid, int fd, int error)
{
    (void)t; (void)pid; (void)fd; (void)error;
}
/* PRODUCTION_HANDLER */

static void reset(void)
{
    assert(!locked && !held && !blocked && !caps_live);
    lookup_error = debug_error = remote_error = install_error = 0;
    exit_after_wait = jail_after_wait = close_after_get = 0;
    lookup_calls = debug_calls = remote_calls = installs = drops = caps_freed = 0;
    flags_seen = -1; installed_caps = NULL; refs = 1;
    source_proc.p_flag = 0;
    caller_cred.cr_prison = source_cred.cr_prison = (void *)1;
    ops.fo_flags = DFLAG_PASSABLE; td.td_retval[0] = 0xdead;
}
static void attempt(int pid, int expected)
{
    struct orbis_rdup_args a = {pid, 7};
    assert(sys_orbis_rdup(&td, &a) == expected);
    assert(!locked && !held && !blocked);
    if (expected) {
        assert(td.td_retval[0] == 0xdead && refs == 1 && !caps_live);
    } else {
        assert(td.td_retval[0] == 3 && refs == (close_after_get ? 1 : 2));
        assert(installed_caps && *installed_caps == 123 && flags_seen == O_RESOLVE_BENEATH);
        free(installed_caps); installed_caps = NULL; caps_live--; refs--;
    }
}
int main(void)
{
    reset(); attempt(-1, ESRCH); assert(!lookup_calls);
    reset(); attempt(0, ESRCH); assert(!lookup_calls);
    reset(); lookup_error = ESRCH; attempt(123, ESRCH); assert(!debug_calls);
    reset(); exit_after_wait = 1; attempt(123, ESRCH); assert(!debug_calls);
    reset(); jail_after_wait = 1; attempt(123, ESRCH); assert(!debug_calls);
    reset(); source_cred.cr_prison = (void *)2; attempt(123, ESRCH); assert(!remote_calls);
    reset(); debug_error = EPERM; attempt(123, EPERM); assert(!remote_calls);
    reset(); debug_error = EACCES; attempt(123, EACCES); assert(!remote_calls);
    reset(); remote_error = EBADF; attempt(123, EBADF); assert(!drops && !installs);
    reset(); remote_error = ENOENT; attempt(123, ENOENT); assert(!drops && !installs);
    reset(); ops.fo_flags = 0; attempt(123, EOPNOTSUPP); assert(drops == 1 && caps_freed == 1 && !installs);
    reset(); install_error = EMFILE; attempt(123, EMFILE); assert(drops == 1 && caps_freed == 1);
    reset(); install_error = ENOMEM; attempt(123, ENOMEM); assert(drops == 1 && caps_freed == 1);
    reset(); attempt(123, 0); assert(drops == 1 && caps_freed == 1);
    reset(); close_after_get = 1; attempt(123, 0); assert(!refs);
    puts("rdup host: permissions, locks, exec rechecks, references, caps and failures PASS");
    return 0;
}
