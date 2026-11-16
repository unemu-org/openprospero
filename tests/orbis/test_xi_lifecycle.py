"""Packet K production lifecycle adapters; kernel scheduling/VM are doubles."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


class XiLifecycle(unittest.TestCase):
    def test_fork_kernel_headers(self):
        from test_metadbg import KERNEL_WARNINGS
        from xi_kernel_headers import prepare_headers
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='xi-fork-headers-') as tmp:
            includes = prepare_headers(tmp, freebsd)
            result = subprocess.run([
                shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                *KERNEL_WARNINGS, *includes, '-I', str(freebsd / 'sys'),
                '-I', str(freebsd / 'include'), '-I', str(REPO / 'kernel/sys'),
                '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                '-D__printf__=__freebsd_kprintf__', str(SCE / 'sce_fork.c')],
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_child_guest_inheritance_without_host_state(self):
        from test_xi_skeleton import function
        owner = (SCE / 'sce_thread.c').read_text()
        record = owner[owner.index('struct sce_thread {'):owner.index('static u_int sce_thread_slot;') + len('static u_int sce_thread_slot;')]
        source = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <signal.h>
#include <stdio.h>
typedef unsigned u_int;
#include "compat/sce/sce_xi.h"
#define SCE_HOST_AMD64 1
#define MAXCOMLEN 19
#define RTP_PRIO_NORMAL 3
#define RTP_PRIO_FIFO 10
#define RTP_PRIO_REALTIME 2
#define M_SCE_THREAD 0
#define M_WAITOK 1
#define M_ZERO 2
struct rtprio { unsigned short type, prio; };
struct proc { bool locked; };
struct thread { struct proc *td_proc; void *osd; uint64_t td_sigmask; uint64_t host_frame[32]; };
#define PROC_LOCK(p) do {assert(!(p)->locked);(p)->locked=true;} while(0)
#define PROC_UNLOCK(p) do {assert((p)->locked);(p)->locked=false;} while(0)
#define SIG_CANTMASK(m) ((m) &= ~0x10100ULL)
static void *allocate(size_t n,int t,int f) {(void)t;(void)f;return calloc(1,n);}
#define malloc allocate
static void **osd_reserve(unsigned slot) {(void)slot;return calloc(1,sizeof(void *));}
static void *osd_thread_get(struct thread *t,unsigned slot) {(void)slot;return t->osd;}
static int osd_thread_set_reserved(struct thread *t,unsigned slot,void **r,void *p) {
 (void)slot;assert(!t->osd);free(r);t->osd=p;return 0;
}
static void pri_to_rtp(struct thread *t,struct rtprio *r) {assert(t->td_proc->locked);*r=(struct rtprio){3,0};}
static bool sce_xi_translated(struct proc *p) {(void)p;return true;}
''' + record
        source += function(owner, 'sce_thread_sony_prio')
        source += function(owner, 'sce_thread_matches')
        source += function(owner, 'sce_thread_fork')
        source += r'''
int main(void) {
 struct proc p={0},cp={0};
 struct sce_thread st={.requested={RTP_PRIO_FIFO,700},.xi_ctx=17,
 .xi_signal=(void *)1,.xi_call_active=true,.xi_altstack_set=true,
 .xi_altstack={.ss_sp=(void *)0x100000,.ss_size=4096},
 .xi_tlsbase=0x200000,.xi_has_tlsbase=true,
 .xi_dynlib={.sequence=8,.generation=99},.xi_dynlib_sequence=8};
 struct thread t={.td_proc=&p,.osd=&st,.td_sigmask=0x12345},c={.td_proc=&cp};
 memset(c.host_frame,0xa5,sizeof(c.host_frame));
 uint64_t before[32];memcpy(before,c.host_frame,sizeof(before));
 sce_thread_fork(&t,&c);struct sce_thread *n=c.osd;
 assert(n && n->requested.prio==700 && n->xi_altstack_set && n->xi_has_tlsbase);
 assert(n->xi_altstack.ss_sp==st.xi_altstack.ss_sp && n->xi_altstack.ss_size==4096);
 assert(c.td_sigmask==(t.td_sigmask & ~0x10100ULL));
 assert(n->xi_tlsbase==st.xi_tlsbase && !n->xi_ctx && !n->xi_signal && !n->xi_call_active);
 assert(!n->xi_dynlib.sequence && !n->xi_dynlib_sequence && st.xi_dynlib.sequence==8);
 assert(!memcmp(before,c.host_frame,sizeof(before)));free(n);
 puts("child guest inheritance with host frame intact PASS");
}
'''
        from test_xi_decode import XiDecode
        XiDecode.compile_run(self, source, 'child guest inheritance with host frame intact PASS')

    def test_production_control_and_native_adapters(self):
        shim, checks = (REPO / 'tests/orbis/host/xi_lifecycle.c').read_text().split('/* PRODUCTION */')
        signal = (SCE / 'sce_signal_context.h').read_text()
        complete = signal[signal.index('static inline void\nsce_signal_xi_complete('):
                          signal.index('#endif /* SCE_SIGNAL_XI_ADAPTER */')]
        from test_xi_skeleton import function
        notification = (SCE / 'sce_xi_signal.c').read_text()
        signal_adapters = ''.join(function(notification, 'sce_xi_signal_lifecycle_' + name + '_locked')
                                  for name in ('begin', 'ack', 'freeze', 'release'))
        impl = (SCE / 'sce_xi_lifecycle.c').read_text()
        with tempfile.TemporaryDirectory(prefix='xi-lifecycle-') as tmp:
            src, exe = Path(tmp, 'adapter.c'), Path(tmp, 'adapter')
            src.write_text(shim + complete + signal_adapters + impl + checks)
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=gnu17',
                            '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('production admission ticket bootstrap abort faults and results PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
