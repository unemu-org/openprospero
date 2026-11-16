"""Run the production adapter against faultable kernel-service doubles.

These check ABI conversion, publication, permissions and ownership. Actual
thread execution, ULE, procstat and jail checks live in the guest probes.
"""
from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import unittest

import build
import run

REPO = Path(__file__).resolve().parents[2]
SHIM = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <sys/types.h>
#include <signal.h>
#include "compat/sce/sce_xi.h"
#include "compat/sce/sce_xi_dynlib.h"
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#undef strlcpy
#define strlcpy test_strlcpy
#undef ENAMETOOLONG
#define ENAMETOOLONG 63
#define MAXCOMLEN 19
#define THR_SUSPENDED 1
#define THR_SYSTEM_SCOPE 2
#define THR_C_RUNTIME 4
#define RTP_LOOKUP 0
#define RTP_SET 1
#define RTP_PRIO_FIFO 10
#define RTP_PRIO_REALTIME 2
#define RTP_PRIO_NORMAL 3
#define M_WAITOK 1
#define M_ZERO 2
#define MALLOC_DEFINE(a,b,c) static int a __unused
#define SDT_PROVIDER_DECLARE(a)
#define SDT_PROBE_DEFINE2(a,b,c,d,e,f)
#define SDT_PROBE2(a,b,c,d,e,f) ((void)0)
#define SYSINIT(a,b,c,d,e) static void (*init_hook)(void *) = d
#define SYSUNINIT(a,b,c,d,e) static void (*fini_hook)(void *) = d
struct rtprio { unsigned short type, prio; };
struct proc { void *p_sysent; int locked; };
#define MA_OWNED 1
#define PROC_LOCK_ASSERT(p, how) assert((p)->locked)
#define FOREACH_THREAD_IN_PROC(p, t) for ((t) = &creator; (t) != NULL; (t) = (t) == &creator ? &created : NULL)
#define SIGFILLSET(s) ((s) = ~0UL)
#define SIG_CANTMASK(s) ((s) &= ~0x10100UL)
struct thread {
    struct proc *td_proc;
    long td_tid;
    char td_name[MAXCOMLEN+1];
    void *osd;
    unsigned long td_sigmask;
    struct rtprio native;
};
struct thr_param {
    void (*start_func)(void *);
    void *arg, *stack_base;
    size_t stack_size;
    void *tls_base;
    size_t tls_size;
    long *child_tid, *parent_tid;
    int flags;
    struct rtprio *rtp;
    void *spare[3];
};
struct orbis_thr_new_args { struct thr_param *param; int param_size; };
struct rtprio_thread_args { int function; int lwpid; struct rtprio *rtp; };
struct orbis_rtprio_thread_args { int function; int lwpid; struct rtprio *rtp; };
static int sysvec;
static void *sce_exec_sysvec = &sysvec;
static struct proc proc = {&sysvec,0}, otherproc = {&sysvec,0};
static struct thread creator = {.td_proc=&proc,.td_tid=1,.native={3,0}};
static struct thread created = {.td_proc=&proc,.td_tid=2,.native={3,0}};
static struct thread foreign = {.td_proc=&otherproc,.td_tid=3,.native={3,0}};

static bool translated;
static int adopt_error, cancels __unused, context_exits __unused;
static bool sce_xi_translated(struct proc *p) { (void)p; return translated; }
static void sce_thread_context_exit(struct thread *td) { assert(td->td_proc->locked); context_exits++; }
static void sce_thread_context_prepare(struct thread *td) { assert(!td->td_proc->locked); }
static int sce_thread_context_xi_enter_locked(struct thread *td,const struct xi_ctx *c) {
    (void)c;assert(td->td_proc->locked);return 0;
}
static void sce_thread_context_xi_leave_locked(struct thread *td) { assert(td->td_proc->locked); }
static void sce_xi_thr_cancel(struct thread *td) { (void)td; cancels++; }
static int sce_xi_thr_adopt(struct thread *td, struct rtprio *rtp, struct thr_param *param,
    void (*install)(struct thread *, void *, uint64_t), void *arg) {
    (void)rtp; (void)param;
    if(adopt_error) return adopt_error;
    assert(td == &creator);
    install(&created, arg, 0x7e0000000040);
    created.td_sigmask = td->td_sigmask;
    return 0;
}

static void (*destructor)(void *);
static int allocations, delegated, native_sets, cansee, cansched;
static int upcall_error, tls_error, create_error, before_run;
static void *test_malloc(size_t n,int flags) {
    void *p = flags & M_ZERO ? calloc(1,n) : malloc(n);
    assert(p); allocations++; return p;
}
static void test_free(void *p) { if(p) allocations--; free(p); }
#define malloc(n,t,f) test_malloc(n,f)
#define free(p,t) test_free(p)
static void **osd_reserve(unsigned slot) { assert(slot==1); return test_malloc(sizeof(void *),M_ZERO); }
static void osd_free_reserved(void **p) { test_free(p); }
static unsigned osd_thread_register(void (*fn)(void *)) { destructor=fn; return 1; }
static void osd_thread_deregister(unsigned slot) {
    assert(slot==1);
    struct thread *threads[]={&creator,&created,&foreign};
    for(unsigned i=0;i<3;i++) if(threads[i]->osd) {
        destructor(threads[i]->osd); threads[i]->osd=0;
    }
}
static void *osd_thread_get(struct thread *td,unsigned slot) { assert(slot==1); return td->osd; }
static int osd_thread_set_reserved(struct thread *td,unsigned slot,void **rsv,void *p) {
    assert(slot==1 && !td->osd); test_free(rsv); td->osd=p; return 0;
}
static void osd_thread_del(struct thread *td,unsigned slot) {
    assert(slot==1); if(td->osd) destructor(td->osd); td->osd=0;
}
#define PROC_LOCK(p) do { assert(!(p)->locked); (p)->locked=1; } while(0)
#define PROC_UNLOCK(p) do { assert((p)->locked); (p)->locked=0; } while(0)
static struct { uintptr_t start; size_t len; int writable; } regions[32];
static unsigned nregions;
static void allow(void *p,size_t n,int w) {
    assert(nregions<32);
    regions[nregions].start=(uintptr_t)p; regions[nregions].len=n;
    regions[nregions++].writable=w;
}
static int accessible(const void *p,size_t n,int w) {
    uintptr_t a=(uintptr_t)p;
    for(unsigned i=0;i<nregions;i++) if(a>=regions[i].start &&
        a-regions[i].start<=regions[i].len && n<=regions[i].len-(a-regions[i].start) &&
        (!w || regions[i].writable)) return 1;
    return 0;
}
static int copyin(const void *p,void *to,size_t n) {
    if(!accessible(p,n,0)) return EFAULT; memcpy(to,p,n); return 0;
}
static int copyout(const void *p,void *to,size_t n) {
    if(!accessible(to,n,1)) return EFAULT; memcpy(to,p,n); return 0;
}
static int copyinstr(const void *p,char *to,size_t n,size_t *done) {
    const char *s=p;
    for(size_t i=0;i<n;i++) {
        if(!accessible(s+i,1,0)) return EFAULT;
        to[i]=s[i]; if(!s[i]) {if(done) *done=i+1; return 0;}
    }
    return ENAMETOOLONG;
}
static size_t strlcpy(char *to,const char *s,size_t n) {
    size_t len=strlen(s); if(n) {size_t m=len<n-1?len:n-1; memcpy(to,s,m);to[m]=0;} return len;
}
static int suword(void *p,long n) { return copyout(&n,p,sizeof(n)) ? -1 : 0; }
static int cpu_set_upcall(struct thread *td,void (*fn)(void *),void *arg,stack_t *s) {
    (void)td;(void)fn;(void)arg; assert(s->ss_size==32768); return upcall_error;
}
static int cpu_set_user_tls(struct thread *td,void *tls,int flags) {
    (void)td;(void)tls;(void)flags;return tls_error;
}
static struct thread *tdfind(int id,int pid) {
    assert(pid==-1);
    struct thread *t=id==2?&created:id==3?&foreign:NULL;
    if(t) PROC_LOCK(t->td_proc); return t;
}
static int p_cansee(struct thread *td,struct proc *p) { (void)td;assert(p->locked);return cansee; }
static int p_cansched(struct thread *td,struct proc *p) { (void)td;assert(p->locked);return cansched; }
static void pri_to_rtp(struct thread *td,struct rtprio *r) { assert(td->td_proc->locked);*r=td->native; }
static int rtp_to_pri(struct rtprio *r,struct thread *td) {
    assert(td->td_proc->locked);native_sets++;
    if(r->type!=3 || r->prio>167) return EINVAL;
    td->native=*r;return 0;
}
static int sys_rtprio_thread(struct thread *td,struct rtprio_thread_args *a) {
    delegated++;
    if(a->lwpid==99) return ESRCH;
    if(a->function==1) {
        struct rtprio r;
        int e=copyin(a->rtp,&r,sizeof(r)); if(e) return e;
        if(r.type==3 && (a->lwpid==0 || a->lwpid==td->td_tid || a->lwpid==2)) {
            struct thread *target=a->lwpid==2?&created:td;
            PROC_LOCK(target->td_proc);
            e=cansched?cansched:rtp_to_pri(&r,target);
            PROC_UNLOCK(target->td_proc);
            return e;
        }
        return (r.type&7)==2 ? EPERM : EINVAL;
    }
    return EINVAL;
}
static int thread_create(struct thread *td,struct rtprio *r,int (*init)(struct thread *,void *),void *arg) {
    assert(td==&creator);
    if(r) {
        if(r->type==2 || r->type==10) return EPERM;
        if(r->type!=3) return EINVAL;
        r->prio=0;
    }
    if(create_error) return create_error;
    created.native=creator.native;
    int error=init(&created,arg); if(error) return error;
    before_run=created.osd!=NULL;
    if(r && !(creator.native.type==3 && r->type==3)) {
        PROC_LOCK(created.td_proc);
        error=rtp_to_pri(r,&created);
        PROC_UNLOCK(created.td_proc);
        assert(!error);
    }
    strcpy(created.td_name,"process-name");
    return 0;
}
'''
CASES = r'''
static int priority(int op,int tid,struct rtprio *r) {
    struct orbis_rtprio_thread_args a={op,tid,r};
    return sys_orbis_rtprio_thread(&creator,&a);
}
static int native_priority(int tid,struct rtprio *r) {
    struct rtprio_thread_args a={1,tid,r};
    return sys_rtprio_thread(&creator,&a);
}
static int spawn(struct thr_param *p,int size) {
    struct orbis_thr_new_args a={p,size};return sys_orbis_thr_new(&creator,&a);
}
static void clear_created(void) {osd_thread_del(&created,1); before_run=0;}
int main(int argc,char **argv) {
    assert(xi_start_flags_valid(0));
    assert(argc==2); init_hook(NULL);
    int which=atoi(argv[1]);
    struct rtprio r={10,700},got={0};
    struct thr_param p={.stack_size=32768,.rtp=&r};
    long ctid=0,ptid=0;
    char name[]="OpThrPrio:FIFO256-name-too-long";
    allow(&p,sizeof(p),1);allow(&r,sizeof(r),1);allow(&got,sizeof(got),1);
    allow(&ctid,sizeof(ctid),1);allow(&ptid,sizeof(ptid),1);allow(name,sizeof(name),0);
    if(which==0) {
        unsigned short priorities[]={256,500,680,700,767};
        for(int type=2;type<=10;type+=8) for(unsigned i=0;i<5;i++) {
            r.type=type;r.prio=priorities[i];
            creator.native.type=10; /* explicit request must force normal */
            assert(spawn(&p,sizeof(p))==0 && before_run);
            assert(created.native.type==3 && created.native.prio==0);
            assert(priority(0,2,&got)==0 && got.type==type && got.prio==r.prio);
            r.type=type==10?2:10;r.prio=300;
            assert(priority(1,2,&r)==0 && priority(0,2,&got)==0);
            assert(got.type==r.type && got.prio==300 && created.native.type==3);
            clear_created();
        }
    } else if(which==1) {
        unsigned short outside[]={0,31,255,768,1000,65535};
        for(int type=2;type<=10;type+=8) for(unsigned i=0;i<6;i++) {
            r.type=type;r.prio=outside[i];
            assert(spawn(&p,sizeof(p))==EPERM && !before_run);
            assert(priority(1,0,&r)==EPERM);
        }
        r.type=4;assert(spawn(&p,sizeof(p))==EINVAL);
        r.type=123;assert(spawn(&p,sizeof(p))==EINVAL);
        assert(priority(1,0,&r)==EINVAL);
        assert(priority(99,0,&r)==EINVAL);
    } else if(which==2) {
        p.rtp=(void *)1;assert(spawn(&p,sizeof(p))==EFAULT);
        assert(spawn(&p,-1)==EINVAL && spawn(&p,sizeof(p)+1)==EINVAL);
        assert(spawn((void *)1,sizeof(p))==EFAULT);
        assert(priority(1,0,(void *)1)==EFAULT && priority(0,0,(void *)1)==EFAULT);
        assert(priority(0,99,&got)==ESRCH);
        assert(priority(1,99,(void *)1)==ESRCH); /* native lookup precedes cierror */
        p.rtp=&r;p.flags=0x8000;assert(spawn(&p,sizeof(p))==EINVAL);
    } else if(which==3) {
        p.spare[0]=name; assert(spawn(&p,sizeof(p))==0);
        assert(!strcmp(created.td_name,"process-name"));
        sce_thread_schedtail(&created);
        assert(!strncmp(created.td_name,name,MAXCOMLEN) && !created.td_name[MAXCOMLEN]);
        strcpy(created.td_name,"renamed");sce_thread_schedtail(&created);
        assert(!strcmp(created.td_name,"renamed"));clear_created();
        p.spare[0]=(void *)1;assert(spawn(&p,sizeof(p))==0);
        sce_thread_schedtail(&created);assert(!strcmp(created.td_name,"process-name"));
    } else if(which==4) {
        int start=allocations;
        p.child_tid=&ctid;p.parent_tid=(void *)1;
        assert(spawn(&p,sizeof(p))==EFAULT && ctid==2 && allocations==start);
        p.parent_tid=&ptid;upcall_error=EINVAL;
        assert(spawn(&p,sizeof(p))==EINVAL && allocations==start);
        upcall_error=0;tls_error=EFAULT;
        assert(spawn(&p,sizeof(p))==EFAULT && allocations==start);
        tls_error=0;create_error=ENOMEM;
        assert(spawn(&p,sizeof(p))==ENOMEM && allocations==start);
        create_error=0;assert(spawn(&p,sizeof(p))==0 && ctid==2 && ptid==2);
        clear_created();assert(allocations==start);
    } else if(which==5) {
        assert(priority(1,0,&r)==0);
        p.rtp=NULL;assert(spawn(&p,sizeof(p))==0);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        clear_created();sce_thread_fork(&creator,&created);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        r.type=2;r.prio=500;assert(priority(1,0,&r)==0);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        sce_thread_exec(&creator);
        assert(priority(0,0,&got)==0 && got.type==3);
        assert(priority(0,2,&got)==0 && got.type==10); /* independent allocation */
        sce_thread_start(&creator);
        assert(priority(0,0,&got)==0 && got.type==10 && got.prio==700);
        assert(creator.native.type==3 && creator.native.prio==0);
        sce_thread_exec(&creator);
        assert(priority(0,0,&got)==0 && got.type==3); /* native exec clears */
    } else if(which==6) {
        cansee=EACCES;assert(priority(0,0,&got)==EACCES);cansee=0;
        cansched=EPERM;int calls=native_sets;
        assert(priority(1,0,&r)==EPERM && native_sets==calls && !creator.osd);
        cansched=0;otherproc.p_sysent=NULL;
        assert(priority(1,3,&r)==EPERM && !foreign.osd && delegated==1);
        assert(priority(1,0,&r)==0);
        r.type=3;r.prio=768;
        assert(priority(1,0,&r)==EINVAL);
        assert(priority(0,0,&got)==0 && got.type==10 && got.prio==700);
        r.prio=0;assert(priority(1,0,&r)==0);
        assert(priority(0,0,&got)==0 && got.type==3);
        r.type=10;r.prio=500;assert(priority(1,0,&r)==0);
        creator.native.type=4;creator.native.prio=7;
        assert(priority(0,0,&got)==0 && got.type==4 && got.prio==7);
    } else if(which==7) {
        assert(spawn(&p,sizeof(p))==0 && priority(1,0,&r)==0);
        r.type=3;r.prio=168;
        assert(native_priority(2,&r)==EINVAL);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        /* Native NORMAL changes are invisible without a hook (documented). */
        r.prio=7;assert(native_priority(2,&r)==0);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        assert(priority(0,0,&got)==0 && got.type==10 && got.prio==700);
        r.prio=0;assert(native_priority(2,&r)==0);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        r.type=2;r.prio=500;assert(priority(1,2,&r)==0);
        assert(priority(0,2,&got)==0 && got.type==2 && got.prio==500);
    } else if(which==8) {
        int classes[]={2,4,10};
        for(unsigned i=0;i<3;i++) {
            assert(priority(1,0,&r)==0);
            creator.native.type=classes[i];creator.native.prio=7;
            assert(priority(0,0,&got)==0 && got.type==classes[i] && got.prio==7);
            creator.native.type=3;creator.native.prio=0;
            assert(priority(0,0,&got)==0 && got.type==3 && got.prio==0);
        }
    } else if(which==9) {
        creator.native.prio=42; /* thread_create skips NORMAL -> NORMAL */
        assert(spawn(&p,sizeof(p))==0 && created.native.prio==42);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        clear_created();assert(priority(1,0,&r)==0);
        r.type=3;r.prio=7;assert(native_priority(0,&r)==0);
        p.rtp=NULL;assert(spawn(&p,sizeof(p))==0);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        assert(priority(0,0,&got)==0 && got.type==10 && got.prio==700);
        clear_created();r.type=10;r.prio=700;assert(priority(1,0,&r)==0);
        r.type=3;r.prio=7;assert(native_priority(0,&r)==0);
        created.native=creator.native; /* native fork scheduler inheritance */
        sce_thread_fork(&creator,&created);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        assert(priority(0,0,&got)==0 && got.type==10 && got.prio==700);
        /* The adapter's own NORMAL SET still clears the record. */
        r.type=3;r.prio=0;assert(priority(1,0,&r)==0);
        assert(priority(0,0,&got)==0 && got.type==3);
        clear_created();r.type=10;r.prio=700;assert(priority(1,0,&r)==0);
        creator.native.type=4;creator.native.prio=7;
        assert(spawn(&p,sizeof(p))==0);
        assert(priority(0,2,&got)==0 && got.type==4 && got.prio==7);
        creator.native.type=3;creator.native.prio=0;
        assert(priority(0,0,&got)==0 && got.type==3); /* inheritance observed the change */
    } else if(which==10) {
        assert(priority(1,0,&r)==0);
        creator.native.prio=51; /* ULE tick/wakeup, not an explicit SET */
        p.rtp=NULL;assert(spawn(&p,sizeof(p))==0);
        assert(priority(0,0,&got)==0 && got.type==10 && got.prio==700);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        created.native.prio=65; /* child's ULE priority changes independently */
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        clear_created();
        sce_thread_fork(&creator,&created);
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
        clear_created();p.rtp=&r;
        assert(spawn(&p,sizeof(p))==0 && created.native.prio==51);
        created.native.prio=52;
        assert(priority(0,2,&got)==0 && got.type==10 && got.prio==700);
    } else if(which==11) {
        assert(priority(1,0,&r)==0);
        r.type=3;r.prio=0;assert(native_priority(0,&r)==0); /* identical native pair */
        assert(priority(0,0,&got)==0 && got.type==10 && got.prio==700);
        r.type=10;r.prio=700;assert(priority(1,0,&r)==0);
        r.type=3;r.prio=7;assert(native_priority(0,&r)==0);
        r.prio=0;assert(native_priority(0,&r)==0); /* restored before LOOKUP */
        assert(priority(0,0,&got)==0 && got.type==10 && got.prio==700);
    } else assert(0);
    fini_hook(NULL);assert(allocations==0 && !proc.locked && !otherproc.locked);
    return 0;
}
'''


class ThreadPriorities(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="orbis-thr-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.exe = Path(cls.tmp.name, "adapter")
        source = (REPO / "kernel/sys/compat/sce/sce_thread.c").read_text()
        source = re.sub(r"^#include[^\n]*\n", "", source, flags=re.M)
        cfile = Path(cls.tmp.name, "adapter.c")
        cfile.write_text(SHIM + source + CASES)
        cc = os.environ.get("CC") or shutil.which("clang")
        subprocess.run([cc, "-std=gnu17", "-Wall", "-Wextra", "-Werror", "-Wcast-qual",
                        "-I" + str(REPO / "kernel/sys"),
                        "-fsanitize=address,undefined",
                        str(cfile), "-o", str(cls.exe)], check=True)

    def test_creation_and_set_readback_for_both_classes_all_priorities(self):
        subprocess.run([self.exe, "0"], check=True)

    def test_outside_sony_domain_retains_native_errors(self):
        subprocess.run([self.exe, "1"], check=True)

    def test_faults_invalid_sizes_flags_selectors_and_missing_target(self):
        subprocess.run([self.exe, "2"], check=True)

    def test_name_before_userspace_truncation_fault_and_no_tid_pointers(self):
        subprocess.run([self.exe, "3"], check=True)

    def test_failed_initialization_and_reaping_release_all_state(self):
        subprocess.run([self.exe, "4"], check=True)

    def test_thread_and_fork_inheritance_and_exec_cleanup(self):
        subprocess.run([self.exe, "5"], check=True)

    def test_initial_default_is_only_published_at_sony_setregs(self):
        source = (REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text()
        setregs = source.split('orbis_exec_setregs(', 1)[1].split('\n}', 1)[0]
        self.assertIn('sce_thread_start(td);', setregs)
        self.assertEqual(source.count('sce_thread_start(td);'), 1)

    def test_visibility_native_target_and_normal_reset(self):
        subprocess.run([self.exe, "6"], check=True)

    def test_native_normal_change_limitation_and_failed_set_preserves(self):
        subprocess.run([self.exe, "7"], check=True)

    def test_observed_class_change_cannot_revive_sony_record(self):
        subprocess.run([self.exe, "8"], check=True)

    def test_inheritance_native_normal_limitation_and_observed_class_reset(self):
        subprocess.run([self.exe, "9"], check=True)

    def test_ule_recalculation_preserves_readback_creation_and_inheritance(self):
        subprocess.run([self.exe, "10"], check=True)

    def test_identical_native_set_and_unobserved_round_trip_limitation(self):
        subprocess.run([self.exe, "11"], check=True)

    def test_option_b_requires_no_native_scheduling_patch(self):
        self.assertFalse((REPO / "tools/build/patches/rtprio-generation.patch").exists())
        for name in ("tools/pins", "tools/build/patches/README",
                     "kernel/sys/compat/sce/sce_thread.c"):
            source = (REPO / name).read_text()
            self.assertNotIn("rtprio-generation", source)
            self.assertNotIn("td_rtpgen", source)

    def test_guest_probes_compile(self):
        llvm = build.llvm_bin()
        for name, crt, function in (("thr_prio", "sce_crt.S", build.build_image),
                                    ("thr_prio_native", "native_crt.S", build.build_native)):
            function(llvm + "/clang", llvm + "/ld.lld", name,
                     [str(Path(build.IMAGES, x)) for x in (crt, name + ".c")], self.tmp.name)

    def test_contract_selection_and_jailed_plan(self):
        plan = run.make_plan({"self": {"refused": {}}})
        records = run.contracts.load_toml(str(REPO / "contracts/orbis/syscalls.toml"), "syscall")
        for selector in ("455", "466", "thr_prio", "thr_prio.c"):
            self.assertEqual(run.select_groups([selector], plan, records), {"setup", "thr_prio"})
        commands = [cmd for cmd, _, _, group in plan.commands if group == "thr_prio"]
        self.assertEqual(len(commands), 2)
        self.assertTrue(all(run.J in cmd for cmd in commands))
        cmd = commands[0]
        self.assertLess(cmd.index('procstat -t'), cmd.index('printf G >&3'))
        self.assertIn('kill -KILL "$p"', cmd)


if __name__ == "__main__":
    unittest.main()
