"""Production XI v3 trap mapping and signal handlers with FreeBSD host doubles."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS
from xi_kernel_headers import prepare_headers
from test_xi_skeleton import function, no_includes, amd64_md

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


class XiTrap(unittest.TestCase):
    def test_compiled_async_report_requires_current_host_token_and_owner(self):
        source = '''#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>
#include <errno.h>
#include <compat/sce/sce_xi.h>
typedef uint64_t syscallarg_t;
struct sce_proc { struct { bool registered; struct xi_start start; } xi; } sp;
struct proc { struct sce_proc *p_emuldata; } proc;
struct thread { struct proc *td_proc; } owner, other;
struct sce_xi_sigstate { bool ready; struct thread *owner; uint64_t token; unsigned host_reason; } state;
static bool have_state=true;
static int locked, probes;
#define PROC_LOCK(p) ((void)(p), assert(!locked), locked=1)
#define PROC_UNLOCK(p) ((void)(p), assert(locked), locked=0)
#define SDT_PROBE4(a,b,c,d,kind,x,y,z) do { assert(locked); assert((kind)==16); \
 assert((x)==0xabc && (y)==0x123 && (z)==71); probes++; } while(0)
static uint64_t sce_thread_xi_ctx(struct thread *td) { (void)td; return 0x1000; }
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
 (void)td; assert(locked); return have_state ? &state : 0;
}
static int copyin(const void *p, void *out, unsigned long n) {
 (void)p; (void)out; (void)n; assert(0); return EFAULT;
}
'''
        source += function((SCE / 'sce_xi.c').read_text(), 'xi_m3_report')
        source += '''int main(void) {
 syscallarg_t args[]={XI_REPORT_M3_EXEC_SITE,0xabc,0x123,71};
 proc.p_emuldata=&sp; owner.td_proc=&proc;
 sp.xi.registered=true; sp.xi.start.xs_flags=XI_START_M3_WITNESS;
 state=(struct sce_xi_sigstate){true,&owner,71,XI_HOST_ASYNC};
 assert(!xi_m3_report(&owner,args) && probes==1);
 state.token=72; assert(xi_m3_report(&owner,args)==EINVAL); state.token=71;
 state.owner=&other; assert(xi_m3_report(&owner,args)==EINVAL); state.owner=&owner;
 state.host_reason=XI_HOST_FAULT; assert(xi_m3_report(&owner,args)==EINVAL); state.host_reason=XI_HOST_ASYNC;
 state.ready=false; assert(xi_m3_report(&owner,args)==EINVAL); state.ready=true;
 have_state=false; assert(xi_m3_report(&owner,args)==EINVAL); have_state=true;
 for(int i=1;i<4;i++) { uint64_t saved=args[i]; args[i]=0;
  assert(xi_m3_report(&owner,args)==EINVAL); args[i]=saved; }
 sp.xi.registered=false; assert(xi_m3_report(&owner,args)==EINVAL); sp.xi.registered=true;
 sp.xi.start.xs_flags=0; assert(xi_m3_report(&owner,args)==EINVAL);
 assert(probes==1 && !locked); return 0;
}'''
        with tempfile.TemporaryDirectory(prefix='xi-async-site-') as tmp:
            src, exe = Path(tmp, 'site.c'), Path(tmp, 'site')
            src.write_text(amd64_md() + source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_syscall_fetch_initializes_exported_scratch_before_any_exit(self):
        # Execute the production personality hook with poisoned stack slots.
        # Argument-fetch errors and the translated fast path must initialize
        # them too, while preserving the real syscall error and guest inputs.
        source = '''#include <assert.h>
#include <stdint.h>
struct trapframe { uint64_t tf_r10, tf_r11, tf_rcx, tf_rflags,
 tf_trapno, tf_addr, tf_err, tf_rip, tf_rax; };
struct sysent { int unused; } nosys_sysent, orbis_nosys_sysent, orbis_sysent[1];
struct thread { struct trapframe *td_frame; void *td_proc;
 struct { struct sysent *callp; } td_sa; };
#define ORBIS_SYS_MAXSYSCALL 1
static int translated, fetch_error, entered;
static int sce_xi_translated(void *p) { (void)p; return translated; }
static void initialized(struct thread *td) {
 assert(td->td_frame->tf_trapno==0 && td->td_frame->tf_addr==0);
 assert(td->td_frame->tf_err==2 && td->td_frame->tf_rip==0x1234);
 assert(td->td_frame->tf_r10==31 && td->td_frame->tf_r11==0x247);
 assert(td->td_frame->tf_rax==417);
}
static void sce_thread_context_syscall_enter(struct thread *td) { initialized(td); entered++; }
static int cpu_fetch_syscall_args(struct thread *td) { initialized(td); return fetch_error; }
static int sce_xi_fetch_syscall_args(struct thread *td, struct sysent *table,
 unsigned count, struct sysent *nosys) {
 initialized(td); assert(table==orbis_sysent && count==1 && nosys==&orbis_nosys_sysent);
 return fetch_error;
}
'''
        source += function((REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text(),
                           'orbis_fetch_syscall_args')
        source += '''int main(void) {
 for(translated=0; translated<2; translated++) for(fetch_error=0; fetch_error<2; fetch_error++) {
  struct trapframe frame={.tf_trapno=0xdeadbeef,.tf_addr=0xfedcba9876543210,
   .tf_err=2,.tf_rcx=31,.tf_rflags=0x247,.tf_rip=0x1234,.tf_rax=417};
  struct thread td={.td_frame=&frame,.td_sa={&nosys_sysent}};
  entered=0;
  assert(orbis_fetch_syscall_args(&td)==fetch_error); initialized(&td);
  assert(entered==!translated);
  assert(td.td_sa.callp==(!translated && !fetch_error ? &orbis_nosys_sysent : &nosys_sysent));
 }
 return 0;
}'''
        with tempfile.TemporaryDirectory(prefix='xi-syscall-scratch-') as tmp:
            src, exe = Path(tmp, 'scratch.c'), Path(tmp, 'scratch')
            src.write_text(amd64_md() + source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_missing_page_error_is_containment_only(self):
        source = '''#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include <errno.h>
#include <compat/sce/sce_xi.h>
'''
        source += function((SCE / 'sce_xi_signal.c').read_text(), 'xi_page_error')
        source += '''int main(void) {
 for (int delivery=0; delivery<2; delivery++) {
  for (int i=0;i<3;i++) {
   unsigned access=(unsigned[]){XI_ACC_READ,XI_ACC_WRITE,XI_ACC_EXEC}[i];
   unsigned error=(unsigned[]){4,6,20}[i];
   assert(xi_page_error(XI_PF_ERROR_UNAVAILABLE,access,delivery)==(delivery?EOPNOTSUPP:0));
   assert(!xi_page_error(error,access,delivery));
   assert(!xi_page_error(error|1,access,delivery));
   assert(xi_page_error(error^4,access,delivery)==EINVAL);
   assert(xi_page_error(error|8,access,delivery)==EINVAL);
   assert(xi_page_error(error^2,access,delivery)==EINVAL);
   assert(xi_page_error(error^16,access,delivery)==EINVAL);
  }
 }
 return 0;
}'''
        with tempfile.TemporaryDirectory(prefix='xi-page-error-') as tmp:
            src, exe = Path(tmp, 'page.c'), Path(tmp, 'page')
            src.write_text(amd64_md() + source)
            subprocess.run([shutil.which('clang'), '-Wall', '-Wextra', '-Werror',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_mapping_preserves_native_guest_rip(self):
        cc = shutil.which('clang')
        if not cc:
            self.skipTest('host clang unavailable')
        # Exercise the pure mapper independently of the signal adapter.
        # XI v3 carries the native fault RIP from R.
        host = (REPO / 'tests/orbis/host/xi_trap.c').read_text()
        text = host[:host.index('#define _SIG_VALID')]
        text += '#define VM_MAXUSER_ADDRESS UINT64_C(0x800000000000)\n'
        text += '#include <compat/sce/sce_xi.h>\n#include <compat/sce/sce_xi_trap.h>\n'
        text += no_includes((SCE / 'sce_xi_trap.c').read_text())
        text += 'static unsigned mapping_checks;\n'
        text += function(host, 'mapped') + function(host, 'test_mapping')
        text += 'int main(void) { test_mapping(); assert(mapping_checks > 100); return 0; }\n'
        with tempfile.TemporaryDirectory(prefix='orbis-xi-mapping-') as tmp:
            src, exe = Path(tmp, 'trap.c'), Path(tmp, 'trap')
            src.write_text(amd64_md() + text)
            subprocess.run([cc, '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                            '-I', str(REPO / 'kernel/sys'),
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                            str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True, timeout=20)

    def test_mapping_and_signal_handlers(self):
        shim, checks = (REPO / 'tests/orbis/host/xi_trap.c').read_text().split(
            '/* HOST TESTS */')
        doubles, checks = checks.split('/* PRODUCTION */')
        text = shim + no_includes((SCE / 'sce_xi.h').read_text())
        header = (SCE / 'sce.h').read_text()
        text += header[header.index('struct sce_xi_event {'):
                       header.index('struct sce_xi_sigstate *sce_thread_xi_signal_locked')]
        text += doubles
        text += 'static bool sce_thread_has_record(struct thread *td) {(void)td;return true;}\n'
        text += '#include <compat/sce/sce_xi_trap.h>\n'
        text += no_includes((SCE / 'sce_xi_trap.c').read_text())
        signal = (SCE / 'sce_xi_signal.c').read_text()
        for name in ('sce_xi_signal_snapshot', 'xi_guest_policy', 'sce_xi_snapshot'):
            text += function(signal, name)
        # Virtual native calls, guest trap admission and coredumper are the
        # boundaries under test. VM registration/host return have their own
        # complete-production transport fixture in test_xi_signal.
        text += signal[signal.index('static int\nxi_sigaction('):]
        text += checks
        with tempfile.TemporaryDirectory(prefix='orbis-xi-trap-') as tmp:
            src, exe = Path(tmp, 'trap.c'), Path(tmp, 'trap')
            src.write_text(amd64_md() + text)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-O1', '-g',
                            '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                            '-I', str(REPO / 'kernel/sys'),
                            str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('xi trap: mapping signals locks coredumper PASS', result.stdout)

    def test_kernel_headers_with_actual_warning_flags(self):
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='xi-trap-kernel-headers-') as tmp:
            includes = prepare_headers(tmp, freebsd)
            flags = [shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                     '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                     *KERNEL_WARNINGS, *includes, '-I', str(freebsd / 'sys'),
                     '-I', str(freebsd / 'include'), '-I', str(REPO / 'kernel/sys'),
                     '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                     '-D__printf__=__freebsd_kprintf__']
            for name in ('sce_xi_trap.c', 'sce_xi_signal.c'):
                with self.subTest(source=name):
                    result = subprocess.run([*flags, str(SCE / name)],
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
