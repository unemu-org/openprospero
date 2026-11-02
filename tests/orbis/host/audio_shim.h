/* Native devfs/eventhandler doubles; production callback is executed below. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdarg.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define LOG_WARNING 4
typedef unsigned int u_int;
typedef void *eventhandler_tag;
struct prison { const char *pr_name; };
struct ucred { struct prison *cr_prison; };
struct sce_proc { u_int audio_logged; };
struct proc { void *p_sysent; int p_pid; const char *p_comm; struct sce_proc sp; };
struct thread { struct proc *td_proc; struct ucred *td_ucred; };
struct cdev { unsigned refs; };
static int vector, native_vector;
static void *sce_exec_sysvec = &vector;
static struct prison sony_jail = {"sony"}, other_jail = {"other"}, prison0 = {""};
static struct ucred sony_cred = {&sony_jail}, other_cred = {&other_jail}, host_cred = {&prison0};
static struct proc sony = {&vector, 100, "audiod", {0}};
static struct thread thread = {&sony, &sony_cred};
static struct thread *curthread = &thread;
static struct cdev dsp;
static unsigned logs, invokes, registered, deregistered;
static bool present, fail_register;
static int jailed(struct ucred *cred) { return cred->cr_prison != &prison0; }
static struct sce_proc *sce_proc_get(struct proc *p) { return &p->sp; }
static int atomic_testandset_int(u_int *p, u_int bit) {
    return (__atomic_fetch_or(p, 1U << bit, __ATOMIC_SEQ_CST) & (1U << bit)) != 0;
}
static void audio_log(int level, const char *fmt, ...) {
    assert(level == LOG_WARNING); (void)fmt; logs++;
}
#define log audio_log
static void sce_audio_clone(void *, struct ucred *, char *, int, struct cdev **);
static void invoke(struct ucred *cred, char *name, int len, struct cdev **dev) {
    invokes++;
    /* Recursive dispatch must ignore dsp without changing an existing device. */
    sce_audio_clone(NULL, cred, name, len, dev);
    assert(!strcmp(name, "dsp") && len == 3);
    if (*dev == NULL && present) { dsp.refs++; *dev = &dsp; }
}
#define EVENTHANDLER_INVOKE(event,cred,name,len,dev) invoke(cred,name,len,dev)
static eventhandler_tag reg(void (*fn)(void *,struct ucred *,char *,int,struct cdev **),
    void *arg, int priority) {
    assert(fn == sce_audio_clone && arg == NULL && priority == 1000);
    registered++;
    return fail_register ? NULL : &dsp;
}
#define EVENTHANDLER_REGISTER(event,fn,arg,priority) reg(fn,arg,priority)
static void dereg(eventhandler_tag tag) { assert(tag == &dsp); deregistered++; }
#define EVENTHANDLER_DEREGISTER(event,tag) dereg(tag)
