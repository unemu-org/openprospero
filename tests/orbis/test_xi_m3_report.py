"""Production XI witness admission tests. Compiles a portable C double.

Supervisor validation only when builds are allowed; no kernel/image/VM involved.
"""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from test_xi_skeleton import amd64_md

REPO = Path(__file__).resolve().parents[2]


class M3Reports(unittest.TestCase):
    def test_gate_owner_payload_and_borrowed_sdt_snapshot(self):
        if not shutil.which('clang'):
            self.skipTest('clang unavailable')
        owner = (REPO / 'kernel/sys/compat/sce/sce_xi.c').read_text()
        production = owner[owner.index('static int\nxi_m3_report('):owner.index('static int\nxi_report(')]
        fetch = owner[owner.index('int\nsce_xi_fetch_syscall_args('):]
        phase = fetch[fetch.index('witness_report ='):fetch.index('\n\tsa->code =')]
        source = r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <compat/sce/sce_xi.h>
typedef uint64_t syscallarg_t;
struct sce_proc { struct { struct xi_start start; bool registered; } xi; };
struct proc { struct sce_proc *p_emuldata; };
struct thread { struct proc *td_proc; uintptr_t ctx; };
struct sce_xi_sigstate { bool ready; struct thread *owner; uint64_t token; unsigned host_reason; };
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) { (void)td; return NULL; }
#define PROC_LOCK(p) ((void)(p))
#define PROC_UNLOCK(p) ((void)(p))
static uintptr_t sce_thread_xi_ctx(struct thread *td) { return td->ctx; }
static int copy_fail, probes;
static uint64_t observed[4];
static struct xi_ctx snapshot;
static int copyin(void *p, void *out, size_t n) {
    if (copy_fail) return -1;
    memcpy(out, p, n); return 0;
}
static void observe(uint64_t kind, uint64_t x, uint64_t y, uint64_t z) {
    ++probes;
    observed[0]=kind; observed[1]=x; observed[2]=y; observed[3]=z;
    if (kind == XI_REPORT_M3_EXIT || kind == XI_REPORT_M3_RESUME ||
        kind == XI_REPORT_M3_DELIVER || kind == XI_REPORT_M3T2_BOUNDARY)
        snapshot = *(struct xi_ctx *)(uintptr_t)(kind == XI_REPORT_M3_EXIT ? y : x);
}
#define SDT_PROBE4(p,m,f,n,k,x,y,z) observe(k,x,y,z)
''' + production + r'''
static bool dispatcher;
static void sce_xi_signal_enter(struct thread *td, bool value) { (void)td; dispatcher=value; }
static bool call_phase(uint64_t tag, uint64_t code, uint64_t kind) {
    dispatcher=false; /* Observe this entry, not a preceding call's state. */
    struct { uint64_t tf_rax, tf_rdi; } registers = {code,kind}, *tf=&registers;
    struct thread *td=NULL;
    bool witness_report;
''' + phase + r'''
    return dispatcher;
}
int main(void) {
    assert(!call_phase(XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_M3_RECOVERED));
    assert(!call_phase(XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_M3_DELIVER));
    assert(!call_phase(XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_M3_INTERRUPTION));
    assert(!call_phase(XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_A1_HOST_FAULT_BASE));
    assert(!call_phase(XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_A1_HOST_FAULT_LAST));
    /* M3t-4 extends the observational range beyond the A1 fault reports. */
    assert(!call_phase(XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_CHILD_FAILURE));
    assert(call_phase(XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_CHILD_FAILURE + 1));
    assert(!call_phase(XI_TAG_CTL,XI_CTL_HOST_SIGRETURN,0));
    assert(call_phase(XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_EXIT));
    assert(call_phase(XI_TAG_CTL,XI_CTL_RAISE_TRAP,0));
    assert(call_phase(XI_TAG_GUEST,417,0));
    struct xi_ctx ctx = { .xc_size=sizeof(ctx), .xc_flags=XI_CTX_FP,
        .xc_event_seq=7, .xc_rip=0x12345678 };
    struct sce_proc sp = {0};
    struct proc p = { .p_emuldata=&sp };
    struct thread td = { .td_proc=&p, .ctx=(uintptr_t)&ctx };
    syscallarg_t a[4] = { XI_REPORT_M3_RESUME, (uintptr_t)&ctx, sizeof(ctx), 0 };
    assert(xi_m3_report(&td,a) == EINVAL && probes == 0);
    sp.xi.start.xs_flags = XI_START_M3_WITNESS;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 0);
    sp.xi.registered=true;
    td.ctx=0;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 0);
    td.ctx=(uintptr_t)&ctx;
    a[1]++;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 0);
    a[1]--;
    a[2]--;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 0);
    a[2]++;
    copy_fail=1;
    assert(xi_m3_report(&td,a) == EFAULT && probes == 0);
    copy_fail=0;
    ctx.xc_flags=0;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 0);
    ctx.xc_flags=XI_CTX_FP;
    assert(xi_m3_report(&td,a) == 0 && probes == 1);
    assert(observed[1] != (uintptr_t)&ctx && snapshot.xc_rip == ctx.xc_rip);
    a[0]=XI_REPORT_M3_DELIVER; a[3]=8;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 1);
    a[3]=7;
    assert(xi_m3_report(&td,a) == 0 && probes == 2 && observed[3] == 7);
    a[0]=XI_REPORT_M3_EXIT; a[1]=XI_START_M3_WITNESS; a[2]=(uintptr_t)&ctx; a[3]=1;
    assert(xi_m3_report(&td,a) == 0 && probes == 3 && observed[2] != (uintptr_t)&ctx);
    for (unsigned bad=2;bad<=4;bad+=2) {
        a[3]=bad; assert(xi_m3_report(&td,a)==EINVAL && probes==3);
    }
    a[3]=3;
    assert(xi_m3_report(&td,a)==EINVAL && probes==3);
    ctx.xc_state_kind=XI_STATE_TRAP; ctx.xc_trapno=12;
    assert(!xi_m3_report(&td,a) && probes==4 && observed[3]==3);
    --probes; /* Keep subsequent checks' independent probe baseline. */
    for (unsigned provenance=XI_M3_FETCH_ABSENT; provenance<=XI_M3_FETCH_PROTECTION; provenance+=2) {
        a[3]=provenance;
        for (unsigned pf=20; pf<=21; ++pf) {
            if (provenance==XI_M3_FETCH_ABSENT && pf==21) continue;
            ctx.xc_err=pf;
            ctx.xc_fault_addr=0x2000; ctx.xc_rip=0x1fff;
            assert(!xi_m3_report(&td,a) && probes==4 && observed[3]==provenance);
            assert(observed[2]!=(uintptr_t)&ctx && snapshot.xc_fault_addr==0x2000);
            --probes;
            for (unsigned wrong=0; wrong<32; ++wrong) {
                if (wrong==20 || (provenance==XI_M3_FETCH_PROTECTION && wrong==21)) continue;
                uint64_t saved=ctx.xc_err; ctx.xc_err=wrong;
                assert(xi_m3_report(&td,a)==EINVAL && probes==3);
                ctx.xc_err=saved;
            }
            ctx.xc_trapno=9; assert(xi_m3_report(&td,a)==EINVAL && probes==3); ctx.xc_trapno=12;
            ctx.xc_state_kind=XI_STATE_SYSCALL;
            assert(xi_m3_report(&td,a)==EINVAL && probes==3); ctx.xc_state_kind=XI_STATE_TRAP;
        }
    }
    a[3]=1;
    a[1]=0;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 3);
    a[0]=XI_REPORT_M3_RECOVERED; a[1]=0x123; a[2]=0x456; a[3]=1;
    assert(xi_m3_report(&td,a) == 0 && probes == 4);
    assert(observed[1] == 0x123 && observed[2] == 0x456);
    a[3]=2;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 4);
    a[0]=XI_REPORT_M3_INTERRUPTION; a[1]=1; a[2]=6; a[3]=2;
    copy_fail=1; /* Scalars never copy state or alter the operational phase. */
    assert(!xi_m3_report(&td,a) && probes==5);
    for (unsigned kind=0; kind<5; kind++) {
        a[2]=1ULL<<kind;
        assert(!xi_m3_report(&td,a)); --probes;
    }
    a[1]=0; a[2]=a[3]=0;
    assert(!xi_m3_report(&td,a) && probes==6);
    uint64_t bad[][3]={{2,2,1},{0,2,1},{1,0,1},{1,2,0},{1,32,1},{1,2,1ULL<<48}};
    for (unsigned i=0;i<sizeof bad/sizeof bad[0];i++) {
        memcpy(a+1,bad[i],sizeof bad[i]);
        assert(xi_m3_report(&td,a)==EINVAL && probes==6);
    }
    for (unsigned kind=XI_REPORT_M3_INTERRUPTED_SITE; kind<=XI_REPORT_M3_COMPILED_UNIT; kind++) {
        assert(!call_phase(XI_TAG_CTL,XI_CTL_REPORT,kind));
        a[0]=kind; a[1]=kind==XI_REPORT_M3_INTERRUPTED_BOUNDARY ? 1 : 3;
        a[2]=0x70001000; a[3]=kind==XI_REPORT_M3_INTERRUPTED_BOUNDARY ? 0 : 4096;
        assert(!xi_m3_report(&td,a));
    }
    a[0]=XI_REPORT_M3_INTERRUPTED_PATH; a[1]=5;
    assert(xi_m3_report(&td,a)==EINVAL);
    a[0]=XI_REPORT_M3_INTERRUPTED_BOUNDARY; a[1]=2; a[3]=0;
    assert(xi_m3_report(&td,a)==EINVAL);
    a[0]=XI_REPORT_M3_COMPILED_UNIT; a[1]=0x1000; a[2]=UINT64_MAX; a[3]=2;
    assert(xi_m3_report(&td,a)==EINVAL);
    probes=4;
    sp.xi.start.xs_flags=0;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 4);
    p.p_emuldata=NULL;
    assert(xi_m3_report(&td,a) == EINVAL && probes == 4);
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='xi-m3-report-') as tmp:
            src, exe = Path(tmp) / 'report.c', Path(tmp) / 'report'
            src.write_text(amd64_md() + source)
            subprocess.run(['clang', '-std=c11', '-Wall', '-Wextra', '-Werror',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)


if __name__ == '__main__':
    unittest.main()
