"""Exercise the production XI v5 decoder and owner-call boundaries on the host."""
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
from test_xi_skeleton import amd64_md

SCE = REPO / 'kernel/sys/compat/sce'


PREAMBLE = '''#include <sys/types.h>
#include <stdint.h>
#include <stdbool.h>
#include <assert.h>
#include <stdio.h>
#include <string.h>
#define PAGE_MASK 4095UL
#define trunc_page(x) ((x) & ~PAGE_MASK)
#define round_page(x) (((x) + PAGE_MASK) & ~PAGE_MASK)
#define MAP_FIXED 0x10
#define F_DUPFD 0
#define F_DUP2FD 10
#define F_DUPFD_CLOEXEC 17
#define F_DUP2FD_CLOEXEC 18
#define F_DUPFD_CLOFORK 23
#define F_DUP3FD 24
#define ENOMEM 12
#define EPERM 1
#define SYS_syscall 0
#define SYS___syscall 198
#define SYS_mmap 477
#define SYS_munmap 73
#define SYS_mprotect 74
#define SYS_madvise 75
#define SYS_minherit 250
#define SYS_msync 65
#define SYS_mlock 203
#define SYS_munlock 204
#define SYS_break 17
#define SYS_shmat 228
#define SYS_mlockall 324
#define SYS_fcntl 92
#define SYS_open 5
#define SYS_openat 499
#define SYS_socket 97
#define SYS_socketpair 135
#define SYS_pipe2 542
#define SYS_kqueue 362
#define SYS_kqueuex 583
#define SYS_dup 41
#define SYS_dup2 90
#define SYS_accept 30
#define SYS_accept4 541
#define SYS_shm_open2 571
#define SYS_fhopen 298
#define SYS_posix_openpt 504
#define SYS___specialfd 577
#define SYS_timerfd_create 585
#define SYS_kmq_open 457
#define SYS_pdopenpid 603
#define SYS_pddupfd 604
#define SYS_sctp_peeloff 471
#define SYS_jail_get 506
#define SYS_jail_set 507
#define SYS_close 6
#define SYS_close_range 575
#define SYS_freebsd10_pipe 42
#define SYS_freebsd12_shm_open 482
#define SYS_freebsd12_closefrom 509
#define SYS_recvmsg 27
#define SYS_ksem_close 400
#define SYS_ksem_init 404
#define SYS_ksem_open 405
#define SYS_ksem_destroy 408
#define SYS_fork 2
#define SYS_vfork 66
#define SYS_rfork 251
#define SYS_pdfork 518
#define SYS_pdrfork 600
#define SYS_execve 59
#define SYS_fexecve 492
#define SYS_thr_new 455
#define SYS_thr_create 430
#define SYS_sigaction 416
#define SYS_sigprocmask 340
#define SYS_sigaltstack 53
#define SYS_sigfastblock 573
#define SYS_sigreturn 417
#define SYS_setcontext 422
#define SYS_swapcontext 423
#define EINVAL 22
#define ENOSYS 78
#define EPROTO 92
'''


def no_includes(source):
    return re.sub(r'^#include[^\n]*\n', '', source, flags=re.M)


def function(source, name):
    start = source.rfind('\n', 0, source.index('\n' + name + '(')) + 1
    end = source.index('\n}', start) + 2
    return source[start:end] + '\n'


class XiDecode(unittest.TestCase):
    def compile_run(self, text, success, *, native_xi=False):
        with tempfile.TemporaryDirectory(prefix='orbis-xi-decode-') as tmp:
            src, exe = Path(tmp, 'decode.c'), Path(tmp, 'decode')
            src.write_text((amd64_md() if native_xi else "") + text)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-O1', '-g',
                            '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                            '-I', str(REPO / 'kernel/sys'),
                            str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn(success, result.stdout)

    def test_gate_classification(self):
        text = PREAMBLE
        for name in ('sce_xi.h', 'sce_xi_decode.h', 'sce_xi_decode.c'):
            text += no_includes((SCE / name).read_text())
        text += (REPO / 'tests/orbis/host/xi_decode.c').read_text()
        self.compile_run(text, 'xi decode: all XI v5 rows PASS')

    def test_kernel_context_gate_and_retval(self):
        text = PREAMBLE + r'''
#include <stddef.h>
#include <signal.h>
#define _KERNEL
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define EINTR 4
#define LOG_WARNING 4
#define MA_OWNED 1
#define PROC_LOCK_ASSERT(p, s) assert((p)->locked)
#define EFAULT 14
#define EBUSY 16
#define ESTALE 70
#define ERESTART (-1)
#define EJUSTRETURN (-2)
#define TDP2_UEXTERR 0x20
#define SCE_SYSARCH_GET_FSBASE 128
#define SCE_SYSARCH_SET_FSBASE 129
#define AMD64_GET_FSBASE 128
#define AMD64_SET_FSBASE 129
#define SYS_MAXSYSCALL 700
#define NARGREGS 6
#define SY_THR_STATIC 1
#define AUE_NULL 0
#define AUE_EXECVE 23
#define nitems(x) (sizeof(x) / sizeof((x)[0]))
#define KASSERT(test, message) assert(test)
#define bzero(p, n) memset(p, 0, n)
#define RLIMIT_DATA 2
#define PROC_LOCKED(p) ((p)->locked)
#define PROC_LOCK(p) do { assert(!(p)->locked); (p)->locked = true; lock_calls++; } while (0)
#define PROC_UNLOCK(p) do { assert((p)->locked); (p)->locked = false; } while (0)
#define SYSCTL_HANDLER_ARGS void *oidp, struct sysctl_req *req
#define SDT_PROBE1(p, m, f, n, version) do { assert((version) == XI_VERSION); registered_probes++; } while (0)
#define SDT_PROBE4(p, m, f, n, tag, code, error, reason) \
    do { probe_tag = (tag); probe_code = (code); probe_error = (error); probe_reason = (reason); probes++; } while (0)
typedef uint64_t syscallarg_t;
typedef uint64_t vm_offset_t;
struct thread;
struct sysent {
    uint8_t sy_narg;
    int (*sy_call)(struct thread *, void *);
    int sy_auevent, sy_thrcnt;
};
struct syscall_args {
    u_int code, original_code;
    struct sysent *callp;
    register_t args[8];
};
struct trapframe {
    register_t tf_rdi, tf_rsi, tf_rdx, tf_rcx, tf_r8, tf_r9, tf_rax;
    register_t tf_rip, tf_rsp, tf_rflags;
};
struct sysentvec { uint64_t sv_maxuser; };
struct vm_map { uint64_t min, max; };
typedef struct vm_map *vm_map_t;
struct vmspace { struct vm_map vm_map; void *vm_daddr; };
struct proc { int p_pid; bool locked; void *p_emuldata; struct sysentvec *p_sysent; struct vmspace *p_vmspace; };
struct thread { struct proc *td_proc; struct trapframe *td_frame; struct syscall_args td_sa; register_t td_retval[2]; int td_errno, td_tid, td_pflags2; void *osd; };
struct sce_thread;
struct sysctl_req { void *newptr; int value, error; };
static int xi_child_create(struct thread *td, void *args) { (void)td; (void)args; return EINVAL; }
static int xi_child_poll(struct thread *td, void *args) { (void)td; (void)args; return EINVAL; }
static int xi_child_map(struct thread *td, void *args) { (void)td; (void)args; return EINVAL; }
static int xi_query_fetch(struct thread *td, void *args) { (void)td; (void)args; return 0; }
static int xi_thr_prepare(struct thread *td, void *args) { (void)td; (void)args; return ENOSYS; }
static unsigned lock_calls, ctx_lookups, probes, registered_probes, signal_calls, retval_calls;
static uint32_t probe_tag, probe_code, probe_reason;
static int probe_error, retval_error, xi_lock, xi_start_flags;
static bool user_fault, out_fault, missing_signal;
static u_int sce_thread_slot;
static struct sysent sysent[SYS_MAXSYSCALL], nosys_sysent, signal_sysent;
static struct thread *curthread;
static void sx_slock(int *lock) { assert(*lock == 0); *lock = 1; }
static void sx_sunlock(int *lock) { assert(*lock == 1); *lock = 0; }
static void sx_xlock(int *lock) { sx_slock(lock); }
static void sx_xunlock(int *lock) { sx_sunlock(lock); }
static void *osd_thread_get(struct thread *td, u_int slot) {
    (void)slot; assert(td->td_proc->locked); ctx_lookups++; return td->osd;
}
static int sysctl_handle_int(void *oidp, int *value, int unused, struct sysctl_req *req) {
    (void)oidp; (void)unused; if (req->newptr) *value = req->value; return req->error;
}
static uint64_t lim_max(struct thread *td, int which) { (void)td; assert(which == RLIMIT_DATA); return 0x800000000UL; }
#define vm_map_min(map) ((map)->min)
#define vm_map_max(map) ((map)->max)
'''
        for name in ('sce_xi.h', 'sce_xi_decode.h', 'sce_xi_decode.c'):
            text += no_includes((SCE / name).read_text())
        text += r'''
struct sce_proc { struct sce_xi_proc xi; int lock; uint64_t xi_image_epoch; };
/* Signal transport is a boundary double; owner-call staging below is real. */
struct sce_xi_sigstate { struct xi_registration reg; bool ready, dispatcher, reserved; };
struct sce_thread { struct xi_dynlib_record xi_dynlib; uint64_t xi_dynlib_sequence, xi_ctx; struct sce_xi_sigstate *xi_signal;
    struct xi_ctx xi_entry; bool xi_call_active, xi_context_ready; };
static struct sce_thread record_mem;
static struct sce_xi_sigstate registration;
static struct xi_registration descriptor;
static uint64_t descriptor_addr = XI_AMD64_BAND_LO + 0x3000;
static unsigned reserve_calls, release_calls, returns;
static bool exec_replaced;
static bool sce_xi_exec_replaced(struct thread *td, int error) {
    (void)td; (void)error; bool replaced=exec_replaced; exec_replaced=false; return replaced;
}
static void sce_xi_exec_failed(struct thread *td, int error) { (void)td; (void)error; }
static int sce_xi_execve(struct thread *td, void *args) { (void)td; (void)args; return EPROTO; }

static struct xi_ctx ctx_mem, ctx2_mem;
static uint64_t user_ctx = XI_AMD64_BAND_LO + 64;
static void *user_pointer(const volatile void *ptr, size_t size) {
    assert(!curthread->td_proc->locked);
    if (user_fault || ptr == NULL) return NULL;
    uintptr_t addr = (uintptr_t)ptr;
    if (addr >= user_ctx && size <= sizeof(ctx_mem) && addr - user_ctx <= sizeof(ctx_mem) - size)
        return (char *)&ctx_mem + (addr - user_ctx);
    if (addr >= user_ctx + 4096 && size <= sizeof(ctx2_mem) && addr - user_ctx - 4096 <= sizeof(ctx2_mem) - size)
        return (char *)&ctx2_mem + (addr - user_ctx - 4096);
    if (addr == descriptor_addr && size == sizeof(descriptor)) return &descriptor;
    if (addr >= XI_AMD64_BAND_LO && addr < XI_AMD64_BAND_HI) return NULL;
    return (void *)ptr;
}
static int copyin(const void *from, void *to, size_t size) {
    void *p = user_pointer(from, size); if (!p) return EFAULT; memcpy(to, p, size); return 0;
}
static int copyout(const void *from, void *to, size_t size) {
    void *p = user_pointer(to, size); if (!p || out_fault) return EFAULT; memcpy(p, from, size); return 0;
}
static int fueword32(const volatile void *from, int32_t *to) { return copyin((const void *)from, to, 4) ? -1 : 0; }
static int fueword64(const volatile void *from, int64_t *to) { return copyin((const void *)from, to, 8) ? -1 : 0; }
static int suword64(volatile void *to, uint64_t value) { return copyout(&value, (void *)to, 8) ? -1 : 0; }
static int suword32(volatile void *to, int32_t value) { return copyout(&value, (void *)to, 4) ? -1 : 0; }
static uint64_t unmapped_start, unmapped_len;
static int kern_munmap(struct thread *td, uintptr_t addr, size_t size) {
    assert(!td->td_proc->locked); unmapped_start = addr; unmapped_len = size; return 0;
}
static void cpu_set_syscall_retval(struct thread *td, int error) {
    (void)td; retval_calls++; retval_error = error;
}
static unsigned exterr_sets, exterr_copies;
static int kernel_exterr, user_exterr;
static int test_exterr(int error, const char *msg) {
    assert(!curthread->td_proc->locked && !strcmp(msg, "translator mmap outside band"));
    exterr_sets++;
    if (curthread->td_pflags2 & TDP2_UEXTERR) kernel_exterr = error;
    return error;
}
#define EXTERROR(error, msg) test_exterr(error, msg)
static void exterr_copyout(struct thread *td) {
    assert(!td->td_proc->locked && (td->td_pflags2 & TDP2_UEXTERR));
    assert(td->td_errno == ENOMEM); user_exterr = kernel_exterr; exterr_copies++;
}
struct sysent *sce_xi_native_signal(struct thread *td, u_int code) {
    (void)td; assert(code == 416 || code == 423); signal_calls++; return missing_signal ? NULL : &signal_sysent;
}

static int sce_xi_signal_reserve(struct thread *td, uint64_t address,
    uint64_t start_out, struct sce_xi_sigstate **result) {
    assert(!td->td_proc->locked && start_out); reserve_calls++;
    *result = NULL;
    if (address != descriptor_addr) return EINVAL;
    struct xi_registration r;
    int error = copyin((void *)address,&r,sizeof(r));
    if (error) return error;
    if (r.xr_version != XI_VERSION || r.xr_size != sizeof(r) ||
        r.xr_ctx < XI_AMD64_BAND_LO || r.xr_ctx > XI_AMD64_BAND_HI-sizeof(struct xi_ctx) ||
        (r.xr_ctx & (XI_CTX_ALIGN-1))) return EINVAL;
    uint32_t size;
    if (copyin((void *)r.xr_ctx,&size,sizeof(size))) return EFAULT;
    if (size != sizeof(struct xi_ctx)) return EINVAL;
    assert(!registration.reserved);
    registration=(struct sce_xi_sigstate){.reg=r,.reserved=true};
    *result=&registration; return 0;
}
static void sce_xi_signal_release_locked(struct sce_xi_sigstate *ss) {
    assert(curthread->td_proc->locked && ss->reserved);
    ss->reserved=ss->ready=ss->dispatcher=false; release_calls++;
}
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
    assert(td->td_proc->locked);
    struct sce_thread *st=td->osd; return st ? st->xi_signal : NULL;
}
static bool dispatcher_entry;
static void sce_xi_signal_enter(struct thread *td, bool dispatcher) {
    assert(!td->td_proc->locked); dispatcher_entry=dispatcher;
}
static void sce_xi_signal_return(struct thread *td) { assert(!td->td_proc->locked); returns++; }
static int host_log(int level, const char *fmt, ...) { (void)level; (void)fmt; return 0; }
#define log host_log
static void sigexit(struct thread *td, int sig) {
    (void)td; (void)sig; assert(!"unexpected fatal completion");
}
int sce_xi_host_sigreturn(struct thread *td, void *args) { (void)td; (void)args; return 0; }
int sce_xi_sig_deliver(struct thread *td, void *args) { (void)td; (void)args; return 0; }
int sce_xi_sigreturn(struct thread *td, void *args) { (void)td; (void)args; return 0; }
int sce_xi_sigaltstack(struct thread *td, void *args) { (void)td; (void)args; return 0; }
int sce_xi_raise_trap(struct thread *td, void *args) { (void)td; (void)args; return 0; }
int sce_thread_context_checkpoint(struct thread *td, void *args) { (void)td; (void)args; return 0; }
/* K's request lifetime has its own production adapter tests. These boundaries
 * keep this gate/retval fixture usable before and after K/N integration. */
static void sce_thread_context_prepare(struct thread *td) { assert(!td->td_proc->locked); }
static int sce_thread_context_xi_enter_locked(struct thread *td, const struct xi_ctx *ctx) {
    assert(td->td_proc->locked && ctx); return 0;
}
static void sce_thread_context_xi_leave_locked(struct thread *td) { assert(td->td_proc->locked); }
static void sce_thread_context_exit(struct thread *td) { assert(td->td_proc->locked); }
static int xi_report(struct thread *td, void *args) { (void)td; (void)args; return 0; }
'''
        threads = (SCE / 'sce_thread.c').read_text()
        for name in ('sce_thread_xi_dynlib_begin', 'sce_thread_xi_dynlib_seal',
                     'sce_thread_xi_dynlib_take', 'sce_thread_has_record', 'sce_thread_xi_ctx', 'sce_thread_xi_set_ctx',
                     'sce_thread_xi_signal_set_locked', 'sce_thread_xi_enter',
                     'sce_thread_xi_peek', 'sce_thread_xi_stage', 'sce_thread_xi_leave'):
            text += function(threads, name)
        text += r'''
#undef _KERNEL
#define SCE_SIGNAL_XI_ADAPTER 1
#include "compat/sce/sce_signal_context.h"
#define PSL_USER 0x202
#define PSL_USERCHANGE 0x254dd5
#define _ucodesel 0x43
#define _udatasel 0x3b
#define _ufssel 0x13
#define _ugssel 0x1b
static const uint32_t cpu_mxcsr_mask=0xffbf;
'''
        signal = (SCE / 'sce_xi_signal.c').read_text()
        for name in ('sce_xi_signal_snapshot', 'xi_guest_policy', 'sce_xi_snapshot', 'sce_xi_publish'):
            text += function(signal, name)
        # Lifecycle adapters have their own production fault/phase harness.
        # Keep this test at the existing fetch/retval boundary.
        text += r'''
static bool xi_lifecycle_gate(struct thread *td) { (void)td; return false; }
static uint64_t xi_lc_image(void) { return 1; }
static int xi_lifecycle_ctl(struct thread *td, void *args) {
    (void)td; syscallarg_t *a=args;
    assert(a[0] != XI_VERSION); return EINVAL;
}
static int xi_lifecycle_native_fork(struct thread *td, void *args) {
    (void)td; (void)args; return ENOSYS;
}
static int xi_lifecycle_native_thr_new(struct thread *td, void *args) {
    (void)td; (void)args; return ENOSYS;
}
'''
        xi = (SCE / 'sce_xi.c').read_text()
        for name in ('xi_sysctl_start_flags', 'sce_xi_translated', 'sce_xi_set_syscall_retval',
                     'sce_xi_guest_rip', 'sce_xi_guest_va', 'sce_xi_sysarch_fsbase',
                     'sce_xi_refused', 'sce_xi_setregs', 'xi_register_process'):
            text += function(xi, name)
        text += no_includes(xi[xi.index('/* Static refusal entries'):])
        text += r'''
static void fetch(struct thread *td, uint32_t tag, uint32_t code, struct sysent *table) {
    if (tag == XI_TAG_GUEST && td->osd && ((struct sce_thread *)td->osd)->xi_ctx) {
        struct sce_thread *st=td->osd;
        struct xi_ctx *c=user_pointer((void *)st->xi_ctx,sizeof(*c)); assert(c);
        /* The previous synthetic call ends before a new owner call begins. */
        struct xi_ctx old; bool complete;
        (void)sce_thread_xi_leave(td,&old,&complete);
        c->xc_ret=0;c->xc_aux[0]=c->xc_aux[1]=0;c->xc_state_kind=XI_STATE_SYSCALL;c->xc_gpr[0]=code;
        c->xc_gpr[1]=c->xc_gpr[10];c->xc_gpr[11]=c->xc_rflags;
    }
    td->td_frame->tf_rax = ((uint64_t)tag << XI_TAG_SHIFT) | code;
    uint64_t before = td->td_frame->tf_rax;
    int error=sce_xi_fetch_syscall_args(td, table, 700, &nosys_sysent);
    if (error) fprintf(stderr,"fetch tag %x code %u error %d\n",tag,code,error);
    assert(error == 0);
    assert((uint64_t)td->td_frame->tf_rax == before);
}
static void refusal(struct thread *td, int error, uint32_t reason) {
    unsigned before = probes;
    assert(td->td_sa.callp->sy_thrcnt == SY_THR_STATIC);
    assert(td->td_sa.callp->sy_call(td, td->td_sa.args) == error);
    assert(probes == before + 1 && probe_error == error && probe_reason == reason);
    assert(probe_code == td->td_sa.code);
}
int main(void) {
    struct sce_proc sp = {0};
    struct sysentvec sv = {.sv_maxuser = 1UL << 47};
    struct vmspace vm = {.vm_map = {.min = 0x10000, .max = 1UL << 47}, .vm_daddr = (void *)0x10000001};
    struct proc p = {.p_emuldata = &sp, .p_sysent = &sv, .p_vmspace = &vm};
    struct trapframe tf = {.tf_rip = 0x400000, .tf_rsp = 0x800000000000 - 0x4000, .tf_rdi = 123, .tf_rflags = 0x202};
    struct thread td = {.td_proc = &p, .td_frame = &tf, .td_tid = 1234, .osd = &record_mem};
    static struct sysent guest[700];
    curthread = &td;
    struct sysctl_req req = {.newptr = &req};
    for (int i = -1; i < 16; i++) {
        req.value = i;
        assert(xi_sysctl_start_flags(NULL, &req) == ((i & ~XI_START_KNOB_MASK) || !xi_start_flags_valid((uint32_t)i) ? EINVAL : 0));
    }
    for (unsigned k = 0; k < 16; k++) {
        unsigned field = k << XI_START_TIER_LOG2_SHIFT;
        unsigned flags = XI_START_TIER_BG | field;
        req.value = flags;
        assert(xi_sysctl_start_flags(NULL, &req) == 0);
        assert(xi_start_flags_valid(flags | XI_START_PUBLISH_FP));
        assert(xi_start_flags_valid(flags | XI_START_TIME_ACCOUNTING));
        assert(xi_start_flags_valid(field) == (k == 0));
        for (unsigned bit = 0; bit < 32; bit++) {
            unsigned extra = 1U << bit;
            if (extra & (XI_START_C1_MASK | XI_START_M3_MASK | XI_START_SELFTEST |
                XI_START_RET_IRET | XI_START_SERVICE_WORD | ~XI_START_KNOB_MASK)) {
                req.value = flags | extra;
                assert(xi_sysctl_start_flags(NULL, &req) == EINVAL);
            }
        }
    }
    req.value = XI_START_SELFTEST | XI_START_PUBLISH_FP;
    assert(xi_sysctl_start_flags(NULL, &req) == 0);
    req.error = 19; assert(xi_sysctl_start_flags(NULL, &req) == 19); req.error = 0;
    assert(sce_xi_guest_rip(&td) == 0x400000 && ctx_lookups == 0);
    assert(sce_xi_guest_va(&td, XI_AMD64_HOLE_LO, XI_AMD64_HOLE_HI) == 0);
    sp.xi.translated = true; sp.xi.host_entry = 0x70001000; sp.xi.host_ap = 0x7f7fff00;
    sp.xi.start.xs_flags = xi_start_flags; /* loader's precommit snapshot */
    xi_start_flags = 0; /* a later configuration change cannot affect entry */
    sce_xi_setregs(&td, 0x9fc0, 0x37f);
    assert(sp.xi.start.xs_flags == (XI_START_RET_IRET | XI_START_SELFTEST | XI_START_PUBLISH_FP | XI_START_SERVICE_WORD));
    assert(sp.xi.start.xs_rip == 0x400000 && sp.xi.start.xs_rsp == sv.sv_maxuser - 0x4000);
    assert(sp.xi.start.xs_rdi == 123 && sp.xi.start.xs_rflags == 0x202);
    assert(sp.xi.start.xs_size == 120 && sp.xi.start.xs_version == XI_VERSION);
    assert(sp.xi.start.xs_band_lo == XI_AMD64_BAND_LO && sp.xi.start.xs_band_hi == XI_AMD64_BAND_HI);
    assert(sp.xi.start.xs_anon_base == 0x810001000 && sp.xi.start.xs_tid == 1234);
    assert((uint64_t)tf.tf_rip == sp.xi.host_entry && (uint64_t)tf.tf_rdi == sp.xi.host_ap);
    assert(sce_xi_guest_rip(&td) == sp.xi.host_entry);
    struct xi_start start;
    syscallarg_t args[] = {XI_VERSION, (uintptr_t)&start, 120, descriptor_addr};
    descriptor=(struct xi_registration){.xr_size=sizeof(descriptor),.xr_version=XI_VERSION,.xr_ctx=user_ctx};
    assert(xi_ctl_sysent[1].sy_narg == 4 && xi_ctl_sysent[3].sy_call == sce_xi_raise_trap);
    assert(xi_ctl_sysent[XI_CTL_CHECKPOINT].sy_narg == 0 &&
        xi_ctl_sysent[XI_CTL_CHECKPOINT].sy_call == sce_thread_context_checkpoint);
    for (unsigned op = XI_CTL_LIFECYCLE_BEGIN; op <= XI_CTL_LIFECYCLE_ABORT; op++) {
        assert(xi_ctl_sysent[op].sy_narg == 3 && xi_ctl_sysent[op].sy_call == xi_lifecycle_ctl);
        tf.tf_rdi = 4; tf.tf_rsi = UINT64_MAX; tf.tf_rdx = 256;
        fetch(&td, XI_TAG_CTL, op, guest);
        assert(td.td_sa.callp == &xi_ctl_sysent[op]);
        assert(td.td_sa.callp->sy_call(&td, td.td_sa.args) == EINVAL);
    }
    ctx_mem.xc_size = sizeof(ctx_mem);
    /* v4 must fail before touching an invalid descriptor or reserving resources. */
    args[0] = 4; args[3] = UINT64_MAX;
    unsigned before_v4 = reserve_calls;
    assert(xi_register_process(&td, args) == EINVAL && reserve_calls == before_v4);
    args[3] = descriptor_addr;
    for (unsigned i = 0; i <= XI_VERSION; i++) {
        unsigned before=reserve_calls;
        args[0] = i; assert(xi_register_process(&td, args) == (i == XI_VERSION ? 0 : EINVAL));
        if (i == XI_VERSION) {
            PROC_LOCK(&p);sce_xi_signal_release_locked(&registration);PROC_UNLOCK(&p);
            sp.xi.registered = false; record_mem.xi_ctx = 0; record_mem.xi_signal=NULL;
        } else assert(reserve_calls == before); /* Other versions, including v4, never read arg4. */
    }
    args[0] = (1UL << 32) | XI_VERSION; assert(xi_register_process(&td, args) == EINVAL); args[0] = XI_VERSION;
    args[2] = 121; assert(xi_register_process(&td, args) == EINVAL); args[2] = 120;
    td.osd = NULL; assert(xi_register_process(&td, args) == EINVAL); td.osd = &record_mem;
    const uint64_t invalid[] = {0, XI_AMD64_HOLE_LO, XI_AMD64_BAND_LO - 64,
        user_ctx + 1, XI_AMD64_BAND_HI - sizeof(ctx_mem) + 64, XI_AMD64_BAND_HI, UINT64_MAX - 63};
    for (unsigned i = 0; i < nitems(invalid); i++) { descriptor.xr_ctx = invalid[i]; assert(xi_register_process(&td, args) == EINVAL); }
    descriptor.xr_ctx = user_ctx; ctx_mem.xc_size = 960; assert(xi_register_process(&td, args) == EINVAL);
    ctx_mem.xc_size = sizeof(ctx_mem); user_fault = true; assert(xi_register_process(&td, args) == EFAULT); user_fault = false;
    out_fault = true; assert(xi_register_process(&td, args) == EFAULT); out_fault = false;
    assert(!sp.xi.registered && record_mem.xi_ctx == 0);
    assert(xi_register_process(&td, args) == 0 && sp.xi.registered);
    assert(record_mem.xi_ctx == user_ctx && start.xs_tid == 1234);
    assert(xi_register_process(&td, args) == EBUSY);
    ctx_mem.xc_rip = 0xabcdef; assert(sce_xi_guest_rip(&td) == 0xabcdef);
    user_fault = true; assert(sce_xi_guest_rip(&td) == UINT64_MAX); user_fault = false;
    uint64_t fs = 0;
    ctx_mem.xc_fsbase = 0x12345;
    ctx_mem.xc_flags=XI_CTX_FP;ctx_mem.xc_rflags=0x202;ctx_mem.xc_cs=0x43;ctx_mem.xc_ss=0x3b;
    ctx_mem.xc_state_kind=XI_STATE_SYSCALL;ctx_mem.xc_gpr[4]=0x200000;
    assert(!sce_thread_xi_enter(&td,&ctx_mem));
    assert(sce_xi_sysarch_fsbase(&td, AMD64_GET_FSBASE, &fs) == 0 && fs == 0x12345);
    fs = sv.sv_maxuser; assert(sce_xi_sysarch_fsbase(&td, AMD64_SET_FSBASE, &fs) == EINVAL);
    fs--; assert(sce_xi_sysarch_fsbase(&td, AMD64_SET_FSBASE, &fs) == 0);
    assert(ctx_mem.xc_fsbase == 0x12345 && ctx_mem.xc_ret == 0);
    struct xi_ctx staged;
    assert(!sce_thread_xi_peek(&td,&staged) && staged.xc_fsbase == fs);
    sce_xi_set_syscall_retval(&td,0);
    assert(ctx_mem.xc_fsbase == fs && ctx_mem.xc_ret == XI_RET_CONTEXT);
    ctx_mem.xc_ret=0;
    assert(!sce_thread_xi_enter(&td,&ctx_mem));
    user_fault = true;
    assert(sce_xi_sysarch_fsbase(&td, AMD64_GET_FSBASE, &fs) == EFAULT);
    assert(sce_xi_sysarch_fsbase(&td, AMD64_SET_FSBASE, &fs) == EFAULT); user_fault = false;
    td.osd = NULL;
    assert(sce_xi_sysarch_fsbase(&td, AMD64_GET_FSBASE, &fs) == EPROTO);
    fetch(&td, XI_TAG_GUEST, 20, guest); refusal(&td, EPROTO, XI_REFUSE_NO_CTX);
    fetch(&td, XI_TAG_CTL, 3, guest); refusal(&td, EPROTO, XI_REFUSE_NO_CTX);
    fetch(&td, XI_TAG_CTL, XI_CTL_CHECKPOINT, guest); refusal(&td, EPROTO, XI_REFUSE_NO_CTX);
    fetch(&td, XI_TAG_CTL, 2, guest); assert(td.td_sa.callp == &xi_ctl_sysent[2]);
    td.osd = &record_mem;
    /* A sibling must never borrow the registered thread's user block. */
    struct trapframe tf2 = {.tf_rip = 0x7654321};
    struct sce_thread sibling_record = {0};
    struct thread sibling = {.td_proc = &p, .td_frame = &tf2, .osd = &sibling_record};
    curthread = &sibling;
    assert(sce_xi_guest_rip(&sibling) == 0x7654321);
    fetch(&sibling, XI_TAG_GUEST, 20, guest); refusal(&sibling, EPROTO, XI_REFUSE_NO_CTX);
    fetch(&sibling, XI_TAG_CTL, 3, guest); refusal(&sibling, EPROTO, XI_REFUSE_NO_CTX);
    fetch(&sibling, XI_TAG_CTL, XI_CTL_CHECKPOINT, guest); refusal(&sibling, EPROTO, XI_REFUSE_NO_CTX);
    struct sce_xi_sigstate sibling_signal={.reg={.xr_ctx=user_ctx+4096},.ready=true};
    PROC_LOCK(&p);
    assert(!sce_thread_xi_signal_set_locked(&sibling,&sibling_signal));
    PROC_UNLOCK(&p);
    ctx2_mem=ctx_mem;ctx2_mem.xc_ret=0;ctx2_mem.xc_rip = 0x987654; ctx2_mem.xc_fsbase = 0x54321;
    assert(sce_xi_guest_rip(&sibling) == 0x987654);
    assert(!sce_thread_xi_enter(&sibling,&ctx2_mem));
    assert(sce_xi_sysarch_fsbase(&sibling, AMD64_GET_FSBASE, &fs) == 0 && fs == 0x54321);
    fetch(&sibling, XI_TAG_GUEST, 20, guest); assert(sibling.td_sa.callp == &guest[20]);
    assert(record_mem.xi_ctx == user_ctx && ctx_mem.xc_fsbase == sv.sv_maxuser - 1);
    curthread = &td;
    assert(sce_xi_guest_rip(&td) == 0xabcdef);
    fetch(&td, XI_TAG_CTL, 3, guest); assert(td.td_sa.callp == &xi_ctl_sysent[3]);
    fetch(&td, XI_TAG_CTL, 4, guest); assert(td.td_sa.callp == &xi_ctl_sysent[4]);
    fetch(&td, XI_TAG_CTL, XI_CTL_QUERY_FETCH, guest);
    assert(td.td_sa.callp == &xi_ctl_sysent[7] && td.td_sa.callp->sy_narg == 1);
    assert(!dispatcher_entry); /* compiler callback does not acknowledge a queue */
    /* Complete an earlier synthetic call before this host control operation. */
    struct xi_ctx prior; bool prior_complete;
    (void)sce_thread_xi_leave(&td,&prior,&prior_complete);
    unsigned lookups=ctx_lookups;
    fetch(&td, XI_TAG_CTL, XI_CTL_CHECKPOINT, guest);
    assert(ctx_lookups>lookups && td.td_sa.callp==&xi_ctl_sysent[XI_CTL_CHECKPOINT]);
    assert(dispatcher_entry && td.td_sa.callp->sy_narg==0 && !record_mem.xi_call_active);
    /* Unused register arguments are ignored, not an invented public ABI. */
    assert(td.td_sa.callp->sy_call(&td,td.td_sa.args)==0);
    unsigned before_retvals=retval_calls;
    /* K returns explicit EINTR, never host ERESTART, on checkpoint retry. */
    sce_xi_set_syscall_retval(&td,EINTR);
    assert(retval_error==EINTR && retval_calls==before_retvals+1);
    assert(!record_mem.xi_call_active); /* no guest completion/FP replacement */
    guest[4].sy_narg = 7;
    fetch(&td, XI_TAG_GUEST, 4, guest); refusal(&td, ENOSYS, XI_REFUSE_NARG);
    guest[4].sy_narg = 6; fetch(&td, XI_TAG_GUEST, 4, guest); assert(td.td_sa.callp == &guest[4]);
    tf.tf_rdi = XI_AMD64_HOLE_LO; tf.tf_rsi = 4096;
    fetch(&td, XI_TAG_GUEST, 75, guest); refusal(&td, ENOMEM, XI_REFUSE_GUEST_VA);
    assert(probe_tag == XI_TAG_GUEST);
    tf.tf_rdi = 0x10000;
    fetch(&td, XI_TAG_GUEST, 75, guest); assert(td.td_sa.callp == &guest[75]);
    tf.tf_rdi = UINT64_MAX - 4095;
    fetch(&td, XI_TAG_GUEST, 75, guest); refusal(&td, ENOMEM, XI_REFUSE_GUEST_VA);
    /* Finish the preceding synthetic guest refusal before native calls. */
    struct xi_ctx previous; bool previous_complete;
    assert(sce_thread_xi_leave(&td,&previous,&previous_complete));
    assert(!record_mem.xi_call_active);
    unsigned locks = lock_calls;
    fetch(&td, XI_TAG_NATIVE, 477, guest);
    assert(td.td_sa.callp == &sysent[477] && td.td_sa.args[0] == XI_AMD64_BAND_LO);
    assert(lock_calls == locks);
    tf.tf_rdi = 0x10000; tf.tf_rsi = 4096; tf.tf_rcx = MAP_FIXED;
    fetch(&td, XI_TAG_NATIVE, 477, guest); refusal(&td, ENOMEM, XI_REFUSE_NATIVE_VA);
    fetch(&td, XI_TAG_NATIVE, 416, guest); assert(td.td_sa.callp == &signal_sysent);
    fetch(&td, XI_TAG_NATIVE, 423, guest); assert(td.td_sa.callp == &signal_sysent && signal_calls == 2);
    missing_signal = true;
    fetch(&td, XI_TAG_NATIVE, 416, guest); refusal(&td, ENOSYS, XI_REFUSE_NATIVE_SIG);
    missing_signal = false;
    /* Indirection: five registers and the sixth argument on the host stack. */
    sysent[477].sy_narg = 6;
    sysent[197].sy_narg = 7;
    uint64_t stack_args[] = {0, 0x98765432, 0x12345678};
    tf.tf_rsp = (uintptr_t)stack_args;
    tf.tf_rdi = 477; tf.tf_rsi = 0; tf.tf_rdx = 4097; tf.tf_rcx = 3; tf.tf_r8 = 0; tf.tf_r9 = -1;
    fetch(&td, XI_TAG_NATIVE, 0, guest);
    assert(td.td_sa.code == 477 && td.td_sa.original_code == 0 && td.td_sa.args[0] == XI_AMD64_BAND_LO);
    assert(td.td_sa.args[5] == 0x98765432 && td.td_sa.args[3] == 0);
    assert(lock_calls == locks);
    /* Both native indirect entry numbers must apply the resolved policy. */
    const uint32_t indirect[] = {0, 198};
    const uint32_t denied[] = {197, 42, 482, 509, 27, 404, 405, 400, 408, 65};
    for (unsigned i = 0; i < nitems(indirect); i++) {
        for (unsigned j = 0; j < nitems(denied); j++) {
            tf.tf_rdi = denied[j]; tf.tf_rsi = 0x10000; tf.tf_rdx = 0;
            fetch(&td, XI_TAG_NATIVE, indirect[i], guest);
            assert(td.td_sa.code == denied[j] && td.td_sa.original_code == indirect[i]);
            if (denied[j] == 197)
                assert(td.td_sa.args[5] == 0x98765432 && td.td_sa.args[6] == 0x12345678);
            bool va = denied[j] == 197 || denied[j] == 65;
            refusal(&td, va ? ENOMEM : EPERM, va ? XI_REFUSE_NATIVE_VA : XI_REFUSE_NATIVE_FD);
        }
        tf.tf_rdi = 477; tf.tf_rsi = 0; tf.tf_rdx = 4097; tf.tf_rcx = 3; tf.tf_r8 = 0; tf.tf_r9 = -1;
        fetch(&td, XI_TAG_NATIVE, indirect[i], guest);
        assert(td.td_sa.callp == &sysent[477] && td.td_sa.args[5] == 0x98765432);
    }
    assert(lock_calls == locks);
    td.td_retval[0] = XI_AMD64_BAND_LO; sce_xi_set_syscall_retval(&td, 0);
    assert(retval_error == 0 && unmapped_len == 0);
    td.td_retval[0] = 0x100000; sce_xi_set_syscall_retval(&td, 0);
    assert(retval_error == ENOMEM && td.td_errno == ENOMEM);
    assert(probe_reason == XI_REFUSE_BAND_FULL && probe_code == 477 && probe_tag == 0);
    assert(unmapped_start == 0x100000 && unmapped_len == 8192);
    unmapped_len = 0; p.locked = true; sce_xi_set_syscall_retval(&td, 0); p.locked = false;
    assert(retval_error == 0 && unmapped_len == 0);
    sce_xi_set_syscall_retval(&td, ERESTART); assert(retval_error == ERESTART && unmapped_len == 0);
    uint64_t tagged_rax = tf.tf_rax;
    sce_xi_set_syscall_retval(&td, EJUSTRETURN);
    assert(retval_error == EJUSTRETURN && unmapped_len == 0 && (uint64_t)tf.tf_rax == tagged_rax);
    td.td_sa.args[3] = MAP_FIXED; sce_xi_set_syscall_retval(&td, 0); assert(unmapped_len == 0);
    assert(retval_calls == 8 && registered_probes == 2);
    td.td_sa.args[3] = 0;
    const struct { uint64_t ret, len, base, size; bool allowed; } mappings[] = {
        {XI_AMD64_BAND_HI - 4096 + 1, 1, 0, 0, true},
        {XI_AMD64_BAND_HI - 1, 1, 0, 0, true},
        {XI_AMD64_BAND_HI - 4096 + 1, 4095, 0, 0, true},
        {XI_AMD64_BAND_HI - 4096 + 1, 4096, XI_AMD64_BAND_HI - 4096, 8192, false},
        {0x100001, 1, 0x100000, 4096, false},
        {0x100001, 4096, 0x100000, 8192, false},
        {XI_AMD64_BAND_LO + 1, 4096, 0, 0, true},
        /* Synthetic successes that kern_mmap cannot produce: never undo a wrapped interval. */
        {0x100001, UINT64_MAX, 0, 0, false},
        {0x100000, UINT64_MAX, 0, 0, false},
        {UINT64_MAX - 4095, 4096, 0, 0, false}
    };
    for (unsigned enabled = 0; enabled < 2; enabled++) {
        td.td_pflags2 = enabled ? TDP2_UEXTERR : 0;
        for (unsigned i = 0; i < nitems(mappings); i++) {
            td.td_retval[0] = mappings[i].ret; td.td_sa.args[1] = mappings[i].len;
            unmapped_start = unmapped_len = 0;
            kernel_exterr = 19; user_exterr = 17; td.td_errno = 0;
            unsigned before_sets = exterr_sets, before_copies = exterr_copies, before_probes = probes;
            sce_xi_set_syscall_retval(&td, 0);
            assert(retval_error == (mappings[i].allowed ? 0 : ENOMEM));
            assert(unmapped_start == mappings[i].base && unmapped_len == mappings[i].size);
            bool refused = !mappings[i].allowed;
            assert(probes == before_probes + refused);
            assert(exterr_sets == before_sets + refused);
            assert(exterr_copies == before_copies + (enabled && refused));
            assert(user_exterr == (enabled && refused ? ENOMEM : 17));
            assert(kernel_exterr == (enabled && refused ? ENOMEM : 19));
            if (refused) assert(td.td_errno == ENOMEM && probe_reason == XI_REFUSE_BAND_FULL);
        }
    }
    /* Existing native errors remain the caller's responsibility for exterr. */
    unsigned before_copies = exterr_copies;
    sce_xi_set_syscall_retval(&td, EFAULT);
    assert(retval_error == EFAULT && exterr_copies == before_copies);
    fetch(&td, XI_TAG_GUEST, 20, guest);
    tagged_rax = tf.tf_rax;
    assert(tagged_rax >> XI_TAG_SHIFT == XI_TAG_GUEST);
    sce_xi_set_syscall_retval(&td, ERESTART);
    assert(retval_error == 0 && ctx_mem.xc_ret == (XI_RET_CONTEXT | XI_RET_RESTART));
    assert(ctx_mem.xc_rip == 0xabcdef-2 && ctx_mem.xc_gpr[0] == 20);
    assert((uint64_t)tf.tf_rax == tagged_rax);
    /* No active guest call now: the native hook retains EJUSTRETURN. */
    sce_xi_set_syscall_retval(&td, EJUSTRETURN);
    assert(retval_error == EJUSTRETURN && (uint64_t)tf.tf_rax == tagged_rax);
    assert(release_calls == 2 && returns > 0);
    /* Observations inside a callback must preserve the ORIGINAL active guest
     * entry and dispatcher phase, even when the report is rejected. */
    fetch(&td, XI_TAG_GUEST, 20, guest);
    struct xi_ctx active_entry=record_mem.xi_entry, before_report=ctx_mem;
    unsigned report_returns=returns;
    for (unsigned kind=XI_REPORT_M3_RECOVERED;kind<=XI_REPORT_M3T3_LAST;kind++) {
        tf.tf_rdi=kind; dispatcher_entry=true;
        fetch(&td, XI_TAG_CTL, XI_CTL_REPORT, guest);
        assert(dispatcher_entry && record_mem.xi_call_active);
        sce_xi_set_syscall_retval(&td,EINVAL);
        assert(record_mem.xi_call_active && returns==report_returns);
        assert(!memcmp(&active_entry,&record_mem.xi_entry,sizeof(active_entry)));
        assert(!memcmp(&before_report,&ctx_mem,sizeof(ctx_mem)));
    }
    struct xi_ctx ignored; bool ignored_complete;
    assert(sce_thread_xi_leave(&td,&ignored,&ignored_complete));
    /* Loader records seal on success, partial error and guest restart. The
     * sequence survives actual publication and completion CHECKPOINT. */
    int loader_errors[]={0,EFAULT,ERESTART};
    for(unsigned i=0;i<3;i++) {
        fetch(&td,XI_TAG_GUEST,594,guest);
        uint64_t sequence=record_mem.xi_dynlib.sequence;
        assert(sequence && record_mem.xi_dynlib.generation==sp.xi_image_epoch);
        sce_xi_set_syscall_retval(&td,loader_errors[i]);
        assert(ctx_mem.xc_aux[0]==sequence && !ctx_mem.xc_aux[1]);
        assert(record_mem.xi_dynlib.flags & XI_DYNLIB_SEALED);
        struct xi_dynlib_record effects;
        assert(!sce_thread_xi_dynlib_take(&td,sp.xi_image_epoch,sequence,&effects));
        assert(sce_thread_xi_dynlib_take(&td,sp.xi_image_epoch,sequence,&effects)==ESTALE);
    }
    /* Replacement skips all old context/OSD accesses, publication and signal return. */
    td.osd = (void *)1; user_fault = true; exec_replaced = true;
    struct xi_ctx before_exec = ctx_mem;
    unsigned before_returns = returns, before_lookups = ctx_lookups;
    sce_xi_set_syscall_retval(&td, EJUSTRETURN);
    assert(!exec_replaced && retval_error == EJUSTRETURN);
    assert(returns == before_returns && ctx_lookups == before_lookups);
    assert(!memcmp(&ctx_mem, &before_exec, sizeof(ctx_mem)));
    puts("xi kernel: context gate placement and locks PASS");
}
'''
        self.compile_run(text, 'xi kernel: context gate placement and locks PASS', native_xi=True)

    def test_thread_keyed_context_lifetime(self):
        # Execute the complete production OSD owner with the existing per-thread
        # double, including its destructor, allocation accounting and callbacks.
        import test_thr_prio as threads
        text = threads.SHIM + no_includes((SCE / 'sce_thread.c').read_text())
        text += r'''
int main(void) {
    init_hook(NULL);
    sce_thread_start(&creator);
    assert(sce_thread_xi_ctx(&creator) == 0);
    assert(sce_thread_xi_set_ctx(&creator, 0x7e0000000040) == 0);
    struct thr_param param = {.stack_size = 32768};
    struct orbis_thr_new_args args = {&param, sizeof(param)};
    allow(&param, sizeof(param), 1);
    assert(sys_orbis_thr_new(&creator, &args) == 0 && before_run);
    assert(sce_thread_has_record(&created) && sce_thread_xi_ctx(&created) == 0);
    assert(sce_thread_xi_set_ctx(&created, 0x7e0000001040) == 0);
    assert(sce_thread_xi_ctx(&creator) == 0x7e0000000040);
    assert(sce_thread_xi_ctx(&created) == 0x7e0000001040);
    struct sce_thread *parent_record=osd_thread_get(&creator,sce_thread_slot);
    parent_record->xi_call_active=true;
    sce_thread_xi_dynlib_begin(&creator,99,594);
    sce_xi_dynlib_range(&creator,0x1000,8,0);
    parent_record->xi_call_active=false;
    assert(sce_thread_xi_dynlib_seal(&creator)==1);
    sce_thread_fork(&creator, &foreign);
    struct sce_thread *child_record=osd_thread_get(&foreign,sce_thread_slot);
    assert(!child_record->xi_dynlib.sequence && !child_record->xi_dynlib_sequence);
    assert(parent_record->xi_dynlib.sequence==1);
    assert(sce_thread_has_record(&foreign) && sce_thread_xi_ctx(&foreign) == 0);
    assert(sce_thread_xi_ctx(&creator) == 0x7e0000000040);
    assert(sce_thread_xi_set_ctx(&foreign, 0x7e0000002040) == 0);
    sce_thread_exec(&creator);
    assert(!sce_thread_has_record(&creator) && sce_thread_xi_ctx(&creator) == 0);
    assert(sce_thread_xi_set_ctx(&creator, 0x7e0000003040) == EINVAL);
    assert(sce_thread_xi_ctx(&created) == 0x7e0000001040);
    assert(sce_thread_xi_ctx(&foreign) == 0x7e0000002040);
    sce_thread_start(&creator);
    assert(sce_thread_has_record(&creator) && sce_thread_xi_ctx(&creator) == 0);
    assert(sce_thread_xi_set_ctx(&creator, 0x7e0000003040) == 0);
    struct sce_thread *new_record=osd_thread_get(&creator,sce_thread_slot);
    assert(!new_record->xi_dynlib.sequence && !new_record->xi_dynlib_sequence);
    /* Repeated start must also clear an already populated record. */
    sce_thread_start(&creator); assert(sce_thread_xi_ctx(&creator) == 0);
    fini_hook(NULL);
    assert(allocations == 0 && native_sets > 0 && delegated == 0);
    assert(!sce_thread_has_record(&creator) && !sce_thread_has_record(&created));
    assert(!sce_thread_has_record(&foreign) && sce_thread_xi_ctx(&foreign) == 0);
    puts("xi contexts: thread isolation fork exec start and teardown PASS");
}
'''
        self.compile_run(text, 'xi contexts: thread isolation fork exec start and teardown PASS')

    def test_hole_guards_and_page_range(self):
        text = PREAMBLE + r'''
#include <stddef.h>
#define KERN_SUCCESS 0
#define VM_PROT_NONE 0
#define MAP_CREATE_GUARD 0x10000
#define MAP_CHECK_EXCL 0x40000
#define SCE_PAGE_SIZE 16384UL
#define rounddown2(x, y) ((x) & ~((y) - 1))
#define roundup2(x, y) (((x) + (y) - 1) & ~((y) - 1))
typedef uint64_t vm_offset_t;
typedef uint64_t vm_size_t;
typedef int *vm_map_t;
struct thread { int unused; };
static struct thread td, *curthread = &td;
static uint64_t guard_lo[20], guard_hi[20];
static unsigned guards;
static int map_error, guest_error;
static unsigned guest_checks;
static int vm_mmap_to_errno(int error) { return error; }
static int vm_map_fixed(vm_map_t map, void *object, uint64_t offset,
    vm_offset_t start, vm_size_t len, int prot, int maxprot, int flags) {
    (void)map;
    assert(!object && !offset && prot == 0 && maxprot == 0);
    assert(flags == (MAP_CREATE_GUARD | MAP_CHECK_EXCL));
    assert(start >= 0x70000000 && start + len <= 0x80000000);
    assert(len && !(start & PAGE_MASK) && !(len & PAGE_MASK));
    assert(guards < 20);
    guard_lo[guards] = start; guard_hi[guards++] = start + len;
    return map_error;
}
static int sce_xi_guest_va(struct thread *thread, uint64_t start, uint64_t end) {
    assert(thread == curthread && end >= start); guest_checks++; return guest_error;
}
'''
        text += no_includes((SCE / 'sce_xi.h').read_text())
        text += function((SCE / 'sce_xi.c').read_text(), 'xi_map_guards')
        text += function((SCE / 'sce_vm.c').read_text(), 'sce_page_range')
        text += r'''
int main(void) {
    /* Synthetic unsorted, disjoint load pages: preserve all gaps exactly. */
    const vm_offset_t lo[] = {0x70200000, 0, 0x70000000, 0x70600000};
    const vm_offset_t hi[] = {0x70400000, 0, 0x70100000, 0x70700000};
    assert(xi_map_guards(NULL, lo, hi, 4) == 0 && guards == 4);
    assert(guard_lo[0] == 0x70100000 && guard_hi[0] == 0x70200000);
    assert(guard_lo[1] == 0x70400000 && guard_hi[1] == 0x70600000);
    assert(guard_lo[2] == 0x70700000 && guard_hi[2] == 0x7f000000);
    assert(guard_lo[3] == 0x7f800000 && guard_hi[3] == 0x80000000);
    guards = 0;
    assert(xi_map_guards(NULL, NULL, NULL, 0) == 0 && guards == 2);
    assert(guard_lo[0] == XI_AMD64_HOLE_LO && guard_hi[0] == 0x7f000000);
    guards = 0;
    const vm_offset_t full_lo[] = {XI_AMD64_HOLE_LO}, full_hi[] = {XI_AMD64_IMAGE_HI};
    assert(xi_map_guards(NULL, full_lo, full_hi, 1) == 0 && guards == 2);
    assert(guard_lo[0] == XI_AMD64_IMAGE_HI && guard_hi[0] == 0x7f000000);
    guards = 0; map_error = 12;
    assert(xi_map_guards(NULL, lo, hi, 4) == 12 && guards == 1);
    /* MEASURED: /private/tmp/s32-w2-orbis-xlate.elf PT_LOAD pages, 2026-11-05.
     * This four-segment shape includes a single free page inside the image. */
    guards = 0; map_error = 0;
    const vm_offset_t actual_lo[] = {0x70000000, 0x70157000, 0x70639000, 0x7068e000};
    const vm_offset_t actual_hi[] = {0x70157000, 0x70638000, 0x7068e000, 0x707b6000};
    assert(xi_map_guards(NULL, actual_lo, actual_hi, 4) == 0 && guards == 3);
    assert(guard_lo[0] == 0x70638000 && guard_hi[0] == 0x70639000);
    assert(guard_lo[1] == 0x707b6000 && guard_hi[1] == 0x7f000000);
    assert(guard_lo[2] == 0x7f800000 && guard_hi[2] == 0x80000000);
    uintptr_t addr = 77; size_t size = 88;
    assert(sce_page_range(0x10001, 1, &addr, &size) == 0);
    assert(addr == 0x10000 && size == 16384 && guest_checks == 1);
    guest_error = ENOMEM;
    assert(sce_page_range(XI_AMD64_HOLE_LO, 1, &addr, &size) == ENOMEM);
    assert(addr == 0x10000 && size == 16384 && guest_checks == 2);
    /* Existing overflow errors precede XI refusal; do not publish outputs. */
    assert(sce_page_range(UINT64_MAX, 2, &addr, &size) == EINVAL);
    assert(sce_page_range(UINT64_MAX - 16383, 16384, &addr, &size) == EINVAL);
    assert(guest_checks == 2);
    guest_error = 0;
    assert(sce_page_range(XI_AMD64_HOLE_LO, 0, &addr, &size) == 0 && size == 0);
    puts("xi guards: exact free pages exclusive guards and range errors PASS");
}
'''
        self.compile_run(text, 'xi guards: exact free pages exclusive guards and range errors PASS')

    def test_orbis_vm_refusals_and_hint(self):
        # Reuse the existing VM doubles; execute the production XI range check.
        import test_mmap_bits as vm
        header = (SCE / 'sce_dynlib.h').read_text()
        attr = header[header.index('struct sce_mmap_attr {'):header.index('/*\n * Sony state lifetime')]
        shim = vm.SHIM + attr + vm.AFTER_ATTR
        # The untranslated fixtures may have their own XI no-op mocks.
        for name in ('sce_xi_translated', 'sce_xi_guest_va'):
            if '\n' + name + '(' in shim:
                shim = shim.replace(function(shim, name), '')
            shim = re.sub(r'static (?:bool|int) ' + name + r'\([^}]+\}\n', '', shim)
        if 'curthread' not in shim:
            shim += '\nstatic struct thread *curthread = &td;\n'
        text = shim + '#include <assert.h>\n#include <stdio.h>\n'
        text += no_includes((SCE / 'sce_xi.h').read_text())
        text += r'''
static bool translated;
static unsigned refusals;
static bool sce_xi_translated(struct proc *p) { (void)p; return translated; }
static int sce_xi_refused(struct thread *t, int error, uint32_t reason) {
    (void)t; assert(!state.aspace->lock.locked);
    assert(error == ENOMEM && reason == XI_REFUSE_GUEST_VA); refusals++; return error;
}
'''
        text += function((SCE / 'sce_xi_decode.c').read_text(), 'sce_xi_va_conflict')
        text += function((SCE / 'sce_xi.c').read_text(), 'sce_xi_guest_va')
        text += no_includes((SCE / 'sce_vm.c').read_text()) + vm.API
        text += r'''
int sce_dmem_mmap_check(struct file *fp, int p, int m, int f) {
    (void)fp; (void)p; (void)m; (void)f; return EINVAL;
}
int sce_dmem_mmap(struct thread *t, const struct mmap_req *r) { (void)t; (void)r; return EINVAL; }
int main(void) {
    reset();
    /* Untranslated calls retain their original fixed mapping and hint. */
    assert(probe(XI_AMD64_HOLE_LO, 0x4000, 3, 0x1012, -1, 0, XI_AMD64_HOLE_LO, 0) == 0);
    reset();
    assert(probe(XI_AMD64_BAND_LO + 0x4000, 0x4000, 3, 0x1002, -1, 0, XI_AMD64_BAND_LO + 0x4000, 0) == 0);
    assert(seen.mr_hint == XI_AMD64_BAND_LO + 0x4000 && refusals == 0);
    translated = true;
    const uintptr_t denied[] = {XI_AMD64_HOLE_LO, XI_AMD64_HOLE_HI - 0x4000,
        XI_AMD64_BAND_LO, XI_AMD64_BAND_HI - 0x4000};
    for (unsigned i = 0; i < nitems(denied); i++) {
        reset();
        assert(probe(denied[i], 0x4000, 3, 0x1012, -1, 0, denied[i], 0) == ENOMEM);
        assert(count_calls() == 0);
        assert(unmap_probe(denied[i], 1, 0) == ENOMEM);
        assert(protect_probe(denied[i], 1, 3, 0) == ENOMEM);
        assert(mtype_probe(denied[i], 1, 0, 3, 0) == ENOMEM);
        assert(name_probe(denied[i], 1, "test") == ENOMEM);
        assert(count_calls() == 0);
    }
    assert(refusals == 20);
    /* Existing argument errors run before the XI page-range refusal. */
    assert(unmap_probe(XI_AMD64_HOLE_LO, 0, 0) == EINVAL);
    assert(name_probe(XI_AMD64_HOLE_LO, 0, "test") == EINVAL);
    assert(mtype_probe(XI_AMD64_HOLE_LO, 1, 99, 3, 0) == EINVAL);
    assert(mtype_probe(XI_AMD64_HOLE_LO, 1, 0, 0x100, 0) == EINVAL);
    assert(probe(XI_AMD64_HOLE_LO + 1, 0x4000, 3, 0x1012, -1, 0, 0, 0) == EINVAL);
    assert(refusals == 20);
    reset();
    assert(probe(XI_AMD64_BAND_LO + 1, 0x4000, 3, 0x1002, -1, 0, XI_AMD64_BAND_HI, 0) == 0);
    assert(seen.mr_hint == XI_AMD64_BAND_HI);
    reset();
    assert(probe(XI_AMD64_HOLE_HI, 0x4000, 3, 0x1012, -1, 0, XI_AMD64_HOLE_HI, 0) == 0);
    reset();
    puts("xi vm: untranslated behaviour refusals caller errors and band hints PASS");
}
'''
        self.compile_run(text, 'xi vm: untranslated behaviour refusals caller errors and band hints PASS')


if __name__ == '__main__':
    unittest.main()
