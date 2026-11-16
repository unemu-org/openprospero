"""M3t-4 host kernel adapters with native boundaries doubled; no kernel/VM build."""
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from build import llvm_bin
from test_xi_skeleton import function

ROOT = Path(__file__).resolve().parents[2]

SHIM = r'''
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>
#include <errno.h>
#include <signal.h>
#include <stdio.h>
/* Select the real XI placement branch without using native FreeBSD headers. */
#if defined(SCE_HOST_ARM64)
#define __FreeBSD__ 1
#ifndef __aarch64__
#define __aarch64__ 1
#define SHIM_UNDEF_ARM64 1
#endif
#endif
#include <compat/sce/sce_xi.h>
#if defined(SCE_HOST_ARM64)
#undef __FreeBSD__
#ifdef SHIM_UNDEF_ARM64
#undef __aarch64__
#endif
#endif
#define THR_C_RUNTIME 4
#define RFPROC 0x10
#define RFMEM 0x20
#define RFFDG 4
#define RFCFDG 0x1000
#define RFPPWAIT 0x80000000U
#define ERESTART 85
#define PRS_ZOMBIE 2
#define PID_MAX 99999
#define PAGE_SIZE 4096
#define LOG_WARNING 1
#define log(...) ((void)0)
#define MAX(a,b) ((a)>(b)?(a):(b))
#define MIN(a,b) ((a)<(b)?(a):(b))
#undef XI_GUEST_LIMIT
#define XI_GUEST_LIMIT(sv) (1ULL<<47)
#define MAP_ENTRY_IS_SUB_MAP 1
#define MAP_ENTRY_GUARD 2
typedef uint64_t syscallarg_t;
typedef unsigned u_int;
typedef int pid_t;
#define OBJT_SWAP 1
#define OBJT_VNODE 2
struct object { int type; bool locked; };
typedef struct object *vm_object_t;
#define VM_OBJECT_RLOCK(o) do { assert(!(o)->locked); (o)->locked=true; } while(0)
#define VM_OBJECT_RUNLOCK(o) do { assert((o)->locked); (o)->locked=false; } while(0)
struct entry { struct { vm_object_t vm_object; } object; uint64_t start,end; unsigned eflags,protection; struct entry *next; };
typedef struct entry *vm_map_entry_t;
struct map { struct entry header; };
typedef struct map *vm_map_t;
struct vmspace { struct map vm_map; };
struct thread;
struct xi_child_pending;
struct sce_xi_sigstate { struct xi_registration reg; struct sce_xi_sigstate *next; uint64_t start_out; struct thread *owner; bool ready,dispatcher,guest_signals; };
struct sce_proc { struct sce_xi_proc xi; uint64_t xi_image_epoch; struct xi_child_pending *xi_child_pending; struct sce_xi_sigstate *xi_signals; };
struct proc { struct sce_proc *p_emuldata; struct vmspace *p_vmspace; int p_pid,p_state; bool locked,killed; };
struct thread { struct proc *td_proc; uint64_t td_tid,td_retval[2],pc,stack,tls; };
static struct sce_proc sp,cp;
static struct proc parent,child;
static struct thread pt,ct;
static struct vmspace vm,other_vm;
static struct sce_xi_sigstate signal_state;
static struct xi_ctx publication;
static struct xi_start start_out;
static int copies, forks, reserve_error, ctx_error;
static bool gated, visible;
static unsigned alias_slot;
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
static bool xi_overlap(uint64_t a, uint64_t as, uint64_t b, uint64_t bs) {
 return a < b+bs && b < a+as;
}
bool sce_xi_signal_resources_overlap(const struct sce_xi_sigstate *, const struct sce_xi_sigstate *);
#define PROC_LOCK(p) do { assert(!(p)->locked); (p)->locked=true; } while(0)
#define PROC_UNLOCK(p) do { assert((p)->locked); (p)->locked=false; } while(0)
#define FIRST_THREAD_IN_PROC(p) (&ct)
static bool sce_xi_translated(struct proc *p) { return p->p_emuldata->xi.translated; }
static uint64_t sce_thread_xi_ctx(struct thread *t) { (void)t; return 0x10000; }
static int copyin(const void *s, void *d, size_t n) { copies++; memcpy(d,s,n); return 0; }
static int copyout(const void *s, void *d, size_t n) {
 if ((uintptr_t)d == XI_HOST_BAND_LO+24) { assert(n==8 && *(const uint64_t*)s==ct.td_tid); return 0; }
 memcpy(d,s,n); return 0;
}
static bool sce_xi_host_code(struct thread *t,uint64_t e) { (void)t; return e==XI_HOST_HOLE_LO; }
static int sce_xi_snapshot(struct thread *t,struct xi_ctx *c,uint32_t kind) { (void)t; assert(kind==XI_STATE_SYSCALL); *c=publication; return ctx_error; }
static bool sce_xi_lifecycle_gated_locked(struct proc *p) { assert(p->locked); return gated; }
static uint64_t xi_lc_image(void) { return 12345; }
static int cpu_set_upcall(struct thread *t, void *pc,void *arg,stack_t *s) {
 assert(t==&ct && arg==(void*)(XI_HOST_BAND_LO+0x8000));
 t->pc=(uintptr_t)pc; t->stack=(uintptr_t)s->ss_sp; return 0;
}
static int cpu_set_user_tls(struct thread *t,void *tls,int flags) { assert(flags==THR_C_RUNTIME); t->tls=(uintptr_t)tls; return 0; }
static struct sce_xi_sigstate parent_signal={.guest_signals=true,
 .reg={.xr_ctx=XI_HOST_BAND_LO+0x40000,.xr_slot=XI_HOST_BAND_LO+0x50000,
       .xr_host_stack_lo=XI_HOST_BAND_LO+0x60000},.start_out=XI_HOST_BAND_LO+0x80000};
static struct sce_xi_sigstate parent_peer={
 .reg={.xr_ctx=XI_HOST_BAND_LO+0x90000,.xr_slot=XI_HOST_BAND_LO+0xa0000,
       .xr_host_stack_lo=XI_HOST_BAND_LO+0xb0000},.start_out=XI_HOST_BAND_LO+0xd0000};
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *t) { assert(t==&pt && parent.locked); return &parent_signal; }
static int sce_xi_signal_reserve_child(struct thread *t,uint64_t reg,uint64_t out,bool mode,struct sce_xi_sigstate **s) {
 assert(mode && t==&ct && reg==123 && out==(uintptr_t)&start_out);
 if(reserve_error)return reserve_error;
 signal_state=(struct sce_xi_sigstate){.owner=t,
  .reg={.xr_ctx=XI_HOST_BAND_LO+0x1000,
        .xr_slot=alias_slot==1?parent_signal.reg.xr_slot:
                 alias_slot==2?parent_peer.reg.xr_slot:XI_HOST_BAND_LO,
        .xr_host_stack_lo=XI_HOST_BAND_LO+0x10000},
  .start_out=XI_HOST_BAND_LO+0x30000}; *s=&signal_state; return 0;
}
static int sce_thread_xi_signal_set_locked(struct thread *t,struct sce_xi_sigstate *s) {
 assert(t==&ct && child.locked && s->owner==t); return 0;
}
static void sce_xi_signal_release_locked(struct sce_xi_sigstate *s) { assert(child.locked && s==&signal_state); }
static void kern_psignal(struct proc *p,int sig) { assert(p->locked && sig==SIGKILL); p->killed=true; }
static struct proc *pfind_any(pid_t pid) { assert(pid==321); if(!visible)return NULL; PROC_LOCK(&child); return &child; }
static void vm_map_lock_read(vm_map_t m) { assert(m==&vm.vm_map); }
static void vm_map_unlock_read(vm_map_t m) { assert(m==&vm.vm_map); }
static vm_map_entry_t vm_map_entry_first(vm_map_t m) { return m->header.next; }
static vm_map_entry_t vm_map_entry_succ(vm_map_entry_t e) { return e->next; }
static bool sce_xi_va_conflict(uint64_t lo,uint64_t hi) { return lo < XI_HOST_HOLE_HI && hi > XI_HOST_HOLE_LO; }
bool sce_xi_shared_fork(struct thread *,struct proc *,struct sce_proc *);
static int sce_xi_fork_shared(struct thread *t,int flags) {
 assert(t==&pt && (flags==0x1030 || flags==0x34 || flags==0x30));
 forks++; assert(sce_xi_shared_fork(t,&child,&cp));
 assert(ct.pc==XI_HOST_HOLE_LO && ct.stack==XI_HOST_BAND_LO+0x10000 && ct.tls==XI_HOST_BAND_LO+0x2000);
 assert(parent.p_vmspace==child.p_vmspace);
 t->td_retval[0]=321; return 0;
}
'''

BODY = r'''
int main(void) {
 parent=(struct proc){.p_emuldata=&sp,.p_vmspace=&vm,.p_pid=123};
 child=(struct proc){.p_emuldata=&cp,.p_vmspace=&vm,.p_pid=321};
 pt=(struct thread){.td_proc=&parent,.td_tid=17};
 ct=(struct thread){.td_proc=&child,.td_tid=19};
 sp.xi.translated=sp.xi.registered=1;
 sp.xi_signals=&parent_signal;
 parent_signal.next=&parent_peer;
 publication.xc_state_kind=XI_STATE_SYSCALL; publication.xc_gpr[0]=251; publication.xc_gpr[7]=0x1030;
 struct xi_child request={.xch_size=sizeof(request),.xch_version=XI_VERSION,.xch_flags=0x1030,
  .xch_entry=XI_HOST_HOLE_LO,.xch_arg=XI_HOST_BAND_LO+0x8000,.xch_stack=XI_HOST_BAND_LO+0x10000,
  .xch_stack_size=65536,.xch_tls=XI_HOST_BAND_LO+0x2000,.xch_registration=123,.xch_start_out=(uintptr_t)&start_out};
 syscallarg_t args[]={XI_VERSION,(uintptr_t)&request,sizeof(request)};
 args[0]=4; assert(xi_child_create(&pt,args)==EINVAL && copies==0); args[0]=XI_VERSION;
 request.xch_flags=0x1034; assert(xi_child_create(&pt,args)==EINVAL && forks==0); request.xch_flags=0x1030;
 publication.xc_gpr[0]=2; assert(xi_child_create(&pt,args)==EPROTO && forks==0); publication.xc_gpr[0]=251;
 gated=true; assert(xi_child_create(&pt,args)==EBUSY && forks==0); gated=false;
 assert(!sce_xi_shared_fork(&pt,&child,&cp));
 assert(xi_child_create(&pt,args)==0 && forks==1 && pt.td_retval[0]==321);
 assert(!sp.xi_child_pending && sp.xi.registered && cp.xi.registered && cp.xi_image_epoch==12345);
 assert(signal_state.ready && signal_state.dispatcher && signal_state.owner==&ct && start_out.xs_tid==19);
 assert(!child.killed);
 /* Shared VM must never let a child bind a parent's service word. Even a
  * post-creation refusal preserves the real PID and kills that child. */
 for(alias_slot=1;alias_slot<=2;alias_slot++) {
  assert(xi_child_create(&pt,args)==0 && child.killed && pt.td_retval[0]==321);
  assert(!cp.xi.registered && !signal_state.ready);
 }
 alias_slot=0; child.killed=false;
 syscallarg_t poll[]={321}; visible=true;
 assert(!xi_child_poll(&pt,poll) && pt.td_retval[0]==0); /* failed exec / still attached */
 child.p_state=PRS_ZOMBIE; assert(!xi_child_poll(&pt,poll) && pt.td_retval[0]==1);
 child.p_state=0; child.p_vmspace=&other_vm; assert(!xi_child_poll(&pt,poll) && pt.td_retval[0]==1);
 visible=false; assert(!xi_child_poll(&pt,poll) && pt.td_retval[0]==1);
 reserve_error=ENOMEM; child.p_vmspace=&vm;
 assert(xi_child_create(&pt,args)==0 && child.killed && pt.td_retval[0]==321); /* real PID, never fabricated errno */
 struct entry a={.start=0x10000,.end=0x14000,.protection=5},b={.start=0x20000,.end=0x24000,.protection=3};
 vm.vm_map.header.next=&a; a.next=&b; b.next=&vm.vm_map.header;
 uint64_t out[3]; syscallarg_t query[]={0,(uintptr_t)out};
 assert(!xi_child_map(&pt,query) && out[0]==0x10000 && out[1]==0x14000 && out[2]==5);
 query[0]=out[1]; assert(!xi_child_map(&pt,query) && out[0]==0x20000 && out[2]==3);
 struct object device={.type=99}; b.object.vm_object=&device; query[0]=a.end;
 assert(!xi_child_map(&pt,query) && out[2]==(3|XI_CHILD_MAP_TRAP));
 assert(!device.locked);
 query[0]=out[1]; assert(!xi_child_map(&pt,query) && !out[0] && !out[1]);
 /* A later query must walk the live map, including new thread TLS/stacks,
  * rather than any map or execution snapshot cached by the parent. */
 struct entry tls={.start=0x30000,.end=0x34000,.protection=3},
              stack={.start=0x40000,.end=0x48000,.protection=3};
 b.next=&tls;tls.next=&stack;stack.next=&vm.vm_map.header;
 query[0]=b.end;assert(!xi_child_map(&pt,query) && out[0]==tls.start && out[1]==tls.end && out[2]==3);
 query[0]=out[1];assert(!xi_child_map(&pt,query) && out[0]==stack.start && out[1]==stack.end && out[2]==3);
 query[0]=out[1];assert(!xi_child_map(&pt,query) && !out[1]);
 return 0;
}
'''

class XiShared(unittest.TestCase):
    def test_sysarch_stages_live_caller_tls_independently_of_host_tls(self):
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <errno.h>
#include <compat/sce/sce_xi.h>
struct sce_thread {
 uint64_t xi_ctx; struct xi_ctx xi_entry;
 bool xi_call_active,xi_context_ready;
};
struct proc { void *p_sysent; bool locked; };
struct thread { struct proc *td_proc; struct sce_thread *record; uint64_t host_tls; };
static int sce_thread_slot;
#undef XI_GUEST_LIMIT
#define XI_GUEST_LIMIT(sv) (1ULL<<47)
#define PROC_LOCK(p) do { assert(!(p)->locked); (p)->locked=true; } while(0)
#define PROC_UNLOCK(p) do { assert((p)->locked); (p)->locked=false; } while(0)
static struct sce_thread *osd_thread_get(struct thread *td,int slot) {
 assert(td->td_proc->locked && slot==sce_thread_slot); return td->record;
}
static void sce_thread_context_prepare(struct thread *td) { assert(!td->td_proc->locked); }
static int sce_thread_context_xi_enter_locked(struct thread *td,const struct xi_ctx *ctx) {
 assert(td->td_proc->locked && ctx); return 0;
}
static void sce_thread_context_xi_leave_locked(struct thread *td) { assert(td->td_proc->locked); }
static int copyin(const void *s,void *d,size_t n) { memcpy(d,s,n); return 0; }
static int copyout(const void *s,void *d,size_t n) { memcpy(d,s,n); return 0; }
'''
        source += '\n'.join(line for line in (ROOT / 'kernel/sys/compat/sce/sce.h').read_text().splitlines()
                            if line.startswith('#define\tSCE_SYSARCH_')) + '\n'
        owner = (ROOT / 'kernel/sys/compat/sce/sce_thread.c').read_text()
        for name in ('sce_thread_xi_enter', 'sce_thread_xi_peek',
                     'sce_thread_xi_stage', 'sce_thread_xi_leave'):
            source += function(owner, name)
        source += function((ROOT / 'kernel/sys/compat/sce/sce_xi.c').read_text(),
                           'sce_xi_sysarch_fsbase')
        source += r'''
int main(void) {
 struct proc p={0};
 struct sce_thread caller={.xi_ctx=1},peer={.xi_ctx=2};
 struct thread td={&p,&caller,0xdead000},other={&p,&peer,0xbeef000};
 struct xi_ctx live={.xc_fsbase=0,.xc_gsbase=0x7000},result;
 uint64_t bases[]={0x4000,0x5000,0},got=1;
 bool complete;
 for(unsigned i=0;i<3;i++) {
  assert(!sce_thread_xi_enter(&td,&live));
  assert(!sce_xi_sysarch_fsbase(&td,SCE_SYSARCH_SET_FSBASE,&bases[i]));
  /* SET changes only the caller's staged translated entry. */
  assert(live.xc_fsbase==(i?bases[i-1]:0));
  assert(!sce_xi_sysarch_fsbase(&td,SCE_SYSARCH_GET_FSBASE,&got) && got==bases[i]);
  assert(sce_thread_xi_leave(&td,&result,&complete) && !complete);
  live=result; /* Runtime imports this completion before publishing rfork. */
  assert(live.xc_fsbase==bases[i] && live.xc_gsbase==0x7000);
  struct xi_ctx peer_entry={.xc_fsbase=0x9000,.xc_gsbase=0xa000};
  assert(!sce_thread_xi_enter(&other,&peer_entry));
  assert(!sce_xi_sysarch_fsbase(&other,SCE_SYSARCH_GET_FSBASE,&got) && got==0x9000);
  assert(sce_thread_xi_leave(&other,&result,&complete));
  assert(td.host_tls==0xdead000 && other.host_tls==0xbeef000);
 }
 return 0;
}
'''
        for arch in ('SCE_HOST_AMD64', 'SCE_HOST_ARM64'):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as tmp:
                src, exe = Path(tmp, 'tls.c'), Path(tmp, 'tls')
                src.write_text(source)
                subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                                '-fsanitize=address,undefined', '-fno-sanitize-recover=all',
                                '-D' + arch, '-I', str(ROOT / 'kernel/sys'),
                                str(src), '-o', str(exe)], check=True)
                subprocess.run([str(exe)], check=True, timeout=20)

    def test_exec_thr_new_and_set_sources_reach_get_on_both_hosts(self):
        shim, body = (ROOT / 'tests/orbis/host/xi_tls_sources.c').read_text().split('/* PRODUCTION */')
        xi = (ROOT / 'kernel/sys/compat/sce/sce_xi.c').read_text()
        owner = (ROOT / 'kernel/sys/compat/sce/sce_thread.c').read_text()
        operations = '\n'.join(line for line in (ROOT / 'kernel/sys/compat/sce/sce.h').read_text().splitlines()
                               if line.startswith('#define\tSCE_SYSARCH_')) + '\n'
        source = shim + operations
        for name in ('sce_thread_xi_enter', 'sce_thread_xi_peek',
                     'sce_thread_xi_stage', 'sce_thread_xi_leave'):
            source += function(owner, name)
        for name in ('sce_xi_setregs', 'sce_xi_thr_adopt', 'sce_xi_sysarch_fsbase'):
            source += function(xi, name)
        for arch in ('SCE_HOST_AMD64', 'SCE_HOST_ARM64'):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as tmp:
                src, exe = Path(tmp, 'sources.c'), Path(tmp, 'sources')
                src.write_text(source + body)
                subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                                '-fsanitize=address,undefined', '-fno-sanitize-recover=all',
                                '-D' + arch, '-I', str(ROOT / 'kernel/sys'),
                                str(src), '-o', str(exe)], check=True)
                subprocess.run([str(exe)], check=True, timeout=20)

    def test_shared_vm_service_publication_uses_only_the_owner_registration(self):
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <compat/sce/sce_xi.h>
struct thread;
struct lifecycle { uint64_t epoch; };
struct sce_xi_sigstate {
 struct xi_registration reg; struct thread *owner;
 struct lifecycle lifecycle;
 uint64_t sequence,notified_sequence;
 unsigned count; bool ready,dispatcher;
};
struct sigacts { int ps_mtx; };
struct proc { struct sigacts *p_sigacts; void *vm; bool locked; };
struct thread { struct proc *td_proc; struct sce_xi_sigstate *ss; bool suspended; };
#define PROC_LOCK(p) do {assert(!(p)->locked);(p)->locked=true;} while(0)
#define PROC_UNLOCK(p) do {assert((p)->locked);(p)->locked=false;} while(0)
static void mtx_lock(int *m) {assert(!*m);*m=1;}
static void mtx_unlock(int *m) {assert(*m);*m=0;}
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
 assert(td->td_proc->locked);return td->ss;
}
static struct lifecycle *sce_xi_host_lifecycle(struct sce_xi_sigstate *ss) {return &ss->lifecycle;}
static bool sce_thread_context_service_locked(struct thread *td) {
 assert(td->td_proc->locked);return td->suspended;
}
static void sce_xi_sigpost(struct thread *td) {
 assert(td->td_proc->locked && td->td_proc->p_sigacts->ps_mtx);
}
static int copyout(const void *s,void *d,size_t n) {memcpy(d,s,n);return 0;}
static void sce_xi_signal_fatal(struct thread *td,const char *why) {(void)td;(void)why;assert(0);}
'''
        source += function((ROOT / 'kernel/sys/compat/sce/sce_xi_signal.c').read_text(),
                           'sce_xi_signal_return')
        source += r'''
struct slot { _Alignas(64) unsigned char bytes[XI_HOST_SLOT_SIZE]; };
static uint32_t word(struct slot *slot) {
 uint32_t value;memcpy(&value,slot->bytes+XI_SERVICE_WORD_OFFSET,4);return value;
}
int main(void) {
 int shared_vm;
 struct sigacts ps={0},cs={0};
 struct proc parent={&ps,&shared_vm,false},child={&cs,&shared_vm,false};
 struct slot pslot,cslot;memset(&pslot,0x5a,sizeof pslot);memset(&cslot,0x5b,sizeof cslot);
 struct sce_xi_sigstate pss={.reg.xr_slot=(uintptr_t)&pslot,.ready=true,.count=1};
 struct sce_xi_sigstate css={.reg.xr_slot=(uintptr_t)&cslot,.ready=true};
 struct thread pt={&parent,&pss,true},ct={&child,&css,false};pss.owner=&pt;css.owner=&ct;
 assert(parent.vm==child.vm && pss.reg.xr_slot!=css.reg.xr_slot);
 sce_xi_signal_return(&pt);assert(word(&pslot)==1 && word(&cslot)==0x5b5b5b5b);
 sce_xi_signal_return(&ct);assert(word(&pslot)==1 && word(&cslot)==0);
 pss.lifecycle.epoch=55;sce_xi_signal_return(&pt);assert(word(&cslot)==0);
 css.count=1;sce_xi_signal_return(&ct);assert(word(&cslot)==1);
 css.count=0;css.lifecycle.epoch=77;sce_xi_signal_return(&ct);assert(word(&cslot)==1);
 css.lifecycle.epoch=0;sce_xi_signal_return(&ct);assert(word(&cslot)==0);
 ct.suspended=true;sce_xi_signal_return(&ct);assert(word(&cslot)==1);
 ct.suspended=false;sce_xi_signal_return(&ct);assert(word(&cslot)==0);
 /* A stale/mismatched binding cannot publish into either slot. */
 ct.ss=&pss;sce_xi_signal_return(&ct);assert(word(&pslot)==1 && word(&cslot)==0);
 return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='xi-shared-service-') as tmp:
            src, exe = Path(tmp, 'service.c'), Path(tmp, 'service')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=all',
                            '-I', str(ROOT / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_native_creation_registration_and_detach_on_both_hosts(self):
        source = (ROOT / 'kernel/sys/compat/sce/sce_xi_shared.c').read_text()
        overlap = function((ROOT / 'kernel/sys/compat/sce/sce_xi_signal.c').read_text(),
                           'sce_xi_signal_resources_overlap')
        for arch in ('SCE_HOST_AMD64', 'SCE_HOST_ARM64'):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as tmp:
                src, exe = Path(tmp, 'shared.c'), Path(tmp, 'shared')
                src.write_text(SHIM + overlap + source + BODY)
                subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                    '-fsanitize=address,undefined', '-fno-sanitize-recover=all', '-D'+arch,
                    '-I', str(ROOT / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
                subprocess.run([str(exe)], check=True, timeout=20)

    def test_child_syscall_snapshot_completion_and_get_set_on_both_hosts(self):
        shim, body = (ROOT / 'tests/orbis/host/xi_child_syscalls.c').read_text().split('/* PRODUCTION */')
        thread = (ROOT / 'kernel/sys/compat/sce/sce_thread.c').read_text()
        signal = (ROOT / 'kernel/sys/compat/sce/sce_xi_signal.c').read_text()
        xi = (ROOT / 'kernel/sys/compat/sce/sce_xi.c').read_text()
        md = re.sub(r'^#include[^\n]*\n', '',
                    (ROOT / 'kernel/sys/compat/sce/sce_xi_md.h').read_text(), flags=re.M)
        source = shim.replace('/* MD */', md)
        for name in ('sce_thread_xi_ctx', 'sce_thread_xi_signal_locked',
                     'sce_thread_xi_enter', 'sce_thread_xi_peek',
                     'sce_thread_xi_stage', 'sce_thread_xi_leave'):
            source += function(thread, name)
        for name in ('sce_xi_signal_snapshot', 'xi_guest_policy', 'sce_xi_snapshot', 'sce_xi_publish'):
            source += function(signal, name)
        for name in ('sce_xi_sysarch_fsbase', 'sce_xi_set_syscall_retval'):
            source += function(xi, name)
        for arch in ('SCE_HOST_AMD64', 'SCE_HOST_ARM64'):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory(prefix='xi-child-syscalls-') as tmp:
                src, exe = Path(tmp, 'child.c'), Path(tmp, 'child')
                src.write_text(source + body)
                subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                                '-fsanitize=address,undefined', '-fno-sanitize-recover=all',
                                '-D' + arch, '-I', str(ROOT / 'kernel/sys'),
                                str(src), '-o', str(exe)], check=True)
                subprocess.run([str(exe)], check=True, timeout=20)

    def test_authored_child_checks_tls_across_syscalls_for_both_callers(self):
        # Execute the authored child body with portable boundary/string-op
        # doubles. Negative controls prove the post-syscall checks are live.
        fixture = (ROOT / 'tests/orbis/images/xlate_rfork_mem.c').read_text()
        fixture = re.sub(r'__asm__\(.*?\);', '', fixture, count=1, flags=re.S)
        fixture = re.sub(r'__asm__ volatile\("movq %%fs:0x10,%0".*?\);',
                         'value = load_fs();', fixture)
        fixture = fixture.replace('value = load_fs();\n    int result',
                                  'initial = load_fs();\n    int result')
        fixture = re.sub(r'__asm__ volatile\("cld; rep stosq".*?\);',
                         'while (n--) *dst++ = 0x0123456789abcdefUL;', fixture, flags=re.S)
        fixture = re.sub(r'__asm__ volatile\("rep movsq".*?\);',
                         'while (n--) *dst++ = *src++;', fixture, flags=re.S)
        fixture = fixture.replace('__asm__ volatile("pause" ::: "memory")', '(void)0')
        fixture = fixture.replace('int main(long *ap)', 'int fixture_main(long *ap)')
        shim = r'''
#include <assert.h>
#include <setjmp.h>
#include <stdint.h>
typedef unsigned long u64;
typedef long i64;
static jmp_buf done;
static int status, break_at, calls;
static u64 fs;
static u64 load_fs(void) { return fs ? ((u64 *)fs)[2] : 0; }
static __attribute__((noreturn)) void sys_exit(int code) { status=code;longjmp(done,1); }
static i64 sc6(i64 code,i64 a,i64 b,i64 c,i64 d,i64 e,i64 g,int *f) {
 (void)c;(void)d;(void)e;(void)g;*f=0;calls++;
 if(code==20) { if(break_at==20)fs=0;return 321; }
 if(code==165) {
  if(a==128) { *(u64 *)b=fs;if(break_at==165 && calls>4)fs=0; }
  else { assert(a==129);fs=*(u64 *)b; }
  return 0;
 }
 if(code==340) { assert(a==1 && !b && c);if(break_at==340)fs=0;return 0; }
 if(code==6) {*f=1;return 9;}
 if(code==59) {*f=1;return 2;}
 assert(0);return -1;
}
static void out(const char *s) {(void)s;}
i64 rfmem_spawn(void) {return -1;}
'''
        body = r'''
int main(void) {
 for(unsigned source=0;source<2;source++) {
  u64 *tls=source?thread_tls:parent_tls;
  for(unsigned scenario=0;scenario<5;scenario++) {
   fs=(u64)tls;calls=0;status=-1;
   break_at=scenario==1?20:scenario==2?340:scenario==3?165:0;
   shared.expected_base=fs;shared.expected_tls=tls[2];shared.heartbeat=32;
   shared.phase=shared.failed=0;
   if(!setjmp(done))rfmem_child(1,scenario==4?0:tls[2]);
   assert(status==(scenario==1?99:scenario==2?101:scenario==3?96:scenario==4?91:37));
   if(!scenario)assert(shared.phase==2 && shared.child_pid==321 && calls==7);
  }
 }
 return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='xi-child-fixture-') as tmp:
            src, exe = Path(tmp, 'fixture.c'), Path(tmp, 'fixture')
            src.write_text(fixture.replace('#include "sce_test.h"', shim) + body)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=all',
                            str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True, timeout=20)

    def test_authored_fixture_syntax_without_building_image(self):
        cc = Path(llvm_bin()) / 'clang'
        subprocess.run([str(cc), '--target=x86_64-unknown-freebsd', '-ffreestanding',
                        '-std=c11', '-Wall', '-Wextra', '-Werror', '-fsyntax-only',
                        str(ROOT / 'tests/orbis/images/xlate_rfork_mem.c')], check=True)

    def test_transport_objects_use_no_libc_or_dynamic_tls_on_either_host(self):
        llvm = Path(llvm_bin())
        cc = str(llvm / 'clang')
        resource = subprocess.check_output([cc, '-print-resource-dir'], text=True).strip()
        for arch in ('x86_64', 'aarch64'):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as tmp:
                inc = Path(tmp)
                (inc / 'sys').mkdir()
                (inc / 'sys/types.h').write_text('')
                if arch == 'x86_64':
                    context = """
#include <stdint.h>
typedef struct {
 uint64_t mc_rdi,mc_rsi,mc_rdx,mc_rcx,mc_r8,mc_r9,mc_rax,mc_rbx,mc_rbp,mc_r10,mc_r11,mc_r12,mc_r13,mc_r14,mc_r15,unused;
 uint32_t mc_trapno,pad; uint64_t mc_addr,pad1,mc_err,mc_rip,mc_rsp;
} mcontext_t;
"""
                else:
                    context = """
#include <stdint.h>
struct gp { uint64_t gp_x[30],gp_lr,gp_sp,gp_elr; };
struct fp { __uint128_t fp_q[32]; };
typedef struct { struct gp mc_gpregs; struct fp mc_fpregs;
 uint8_t pad[32]; uint64_t mc_spare[2]; } mcontext_t;
"""
                (inc / 'ucontext.h').write_text(context + '\ntypedef struct { uint64_t prefix[2]; mcontext_t uc_mcontext; } ucontext_t;\n')
                obj = inc / 'transport.o'
                subprocess.run([cc, '--target='+arch+'-unknown-freebsd', '-O2', '-Wall', '-Wextra', '-Werror',
                    '-ffreestanding', '-fno-stack-protector', '-mgeneral-regs-only', '-nostdinc',
                    '-isystem', resource+'/include', '-I', str(inc), '-I', str(ROOT/'kernel/sys'),
                    *(['-mno-outline-atomics'] if arch == 'aarch64' else []),
                    '-c', str(ROOT/'runtime/orbis-xlate/xlate/host_signal.c'), '-o', str(obj)], check=True)
                undefined = subprocess.check_output([str(llvm/'llvm-nm'), '-u', str(obj)], text=True)
                symbols = {line.split()[-1] for line in undefined.splitlines()}
                self.assertEqual(symbols - {'_GLOBAL_OFFSET_TABLE_'}, {'orbis_xlate_host_event'})
                subprocess.run([cc, '--target='+arch+'-unknown-freebsd', '-c',
                    str(ROOT/'runtime/orbis-xlate/xlate/host_signal.S'), '-o', str(inc/'trampoline.o')], check=True)
