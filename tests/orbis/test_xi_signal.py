"""XI v5 production transport with controlled VM/copy/lock/FP boundaries.

The host executable uses authored native-state doubles. Separate syntax probes
use the pinned FreeBSD headers, with the hook patch applied ONLY in scratch.
Neither check establishes FreeBSD runtime recovery or S/R integration.
"""
from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS
from test_xi_skeleton import no_includes, function, amd64_md

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'
PATCH = REPO / 'tools/build/patches/sysentvec-signal-hooks.patch'
SCRATCH = Path(tempfile.gettempdir()) / 'm3t1' / 'K'
PIN = '03d26200a599dfab5dfe4a1b5f1d2356d6210ef7'


class XiSignal(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        SCRATCH.mkdir(parents=True, exist_ok=True)
        cls.temp = tempfile.TemporaryDirectory(prefix='unittest-', dir=SCRATCH)
        cls.scratch = Path(cls.temp.name)
        # Read the pinned PUBLIC FreeBSD source, never its working tree/index.
        for name in ('sys/kern/kern_sig.c', 'sys/sys/sysent.h'):
            text = subprocess.check_output(['git', '-C', str(cls.freebsd), 'show', f'{PIN}:{name}'])
            out = cls.scratch / name
            out.parent.mkdir(parents=True, exist_ok=True)
            out.write_bytes(text)
        subprocess.run(['git', 'apply', '--check', str(PATCH)], cwd=cls.scratch, check=True)
        subprocess.run(['git', 'apply', str(PATCH)], cwd=cls.scratch, check=True)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def test_patch_boundaries_and_registration(self):
        source = (self.scratch / 'sys/kern/kern_sig.c').read_text()
        self.assertEqual(source.count('p->p_sysent->sv_sigpost(td);'), 2)
        sites = re.findall(r'postsig_done\(sig, td, ps\);\s*'
                           r'if \(p->p_sysent->sv_sigpost != NULL\)\s*'
                           r'p->p_sysent->sv_sigpost\(td\);', source)
        self.assertEqual(len(sites), 2)
        trap = source[source.index('void\ntrapsignal('):source.index('static struct thread *\nsigtd(')]
        self.assertLess(trap.index('sv_trapsignal(td, ksi)'), trap.index('sigfastblock_fetch(td)'))
        self.assertNotRegex(PATCH.read_text().lower(), r'orbis|prospero|sce_')
        pins = (REPO / 'tools/pins').read_text()
        self.assertRegex(pins, r'FREEBSD_PATCHES="[^"\n]*sysentvec-signal-hooks')
        # Existing ABIs use designated initialization, so appended callbacks
        # remain C zero-initialized. Inspect every actual initializer at pin.
        names = subprocess.check_output(['git', '-C', str(self.freebsd), 'grep', '-l',
                                         'struct sysentvec', PIN, '--', '*.c'], text=True).splitlines()
        initializers = 0
        for name in names:
            path = name.split(':', 1)[1]
            text = subprocess.check_output(['git', '-C', str(self.freebsd), 'show', f'{PIN}:{path}'], text=True)
            for body in re.findall(r'struct sysentvec\s+\w+\s*=\s*\{(.*?)\n\};', text, re.S):
                self.assertRegex(body, r'\.sv_\w+\s*=')
                initializers += 1
        self.assertGreater(initializers, 10)
        subprocess.run(['git', 'apply', '--check', '-R', str(PATCH)], cwd=self.scratch, check=True)

    def test_production_transport(self):
        host = (REPO / 'tests/orbis/host/xi_signal.c').read_text()
        prefix, rest = host.split('/* PRIVATE TYPES */')
        _, rest = rest.split('/* GLUE */')
        glue, rest = rest.split('/* NATIVE DOUBLES */')
        native, checks = rest.split('/* PRODUCTION */')
        header = (SCE / 'sce.h').read_text()
        private = header[header.index('struct sce_xi_event {'):header.index('\n#endif', header.index('struct sce_xi_event {'))]
        signal = (SCE / 'sce_xi_signal.c').read_text()
        state = signal[signal.index('static u_long xi_admission_overflows'):
                       signal.index('static struct sce_signal_xi_policy\nxi_guest_policy(')]
        state = re.sub(r'^SYSCTL_ULONG\(.*?\);\n', '', state, flags=re.M | re.S)
        state = state.replace('static u_long xi_admission_overflows, xi_signal_faults;',
                              'static int xi_guest_signals;\nstatic u_long xi_admission_overflows, xi_signal_faults;')
        virtual = signal[signal.index('static int\nxi_sigaction('):signal.index('static int\nxi_signal_refused(')]
        admission = signal[signal.index('bool\nsce_xi_sendsig_contain('):signal.index('static int\nxi_coredump_probe(')]
        owner = (SCE / 'sce_xi.c').read_text()
        register = function(owner, 'xi_register_process')
        lifecycle = owner[owner.index('struct xi_prepared {'):owner.index('int\nsce_xi_thr_exit(')]
        thread = (SCE / 'sce_thread.c').read_text()
        teardown = thread[thread.index('void\nsce_thread_exec('):thread.index('/* ASSUMED Sony initial-thread')]
        exit_thread = thread[thread.index('void\nsce_thread_exit('):thread.index('bool\nsce_thread_xi_last(')]
        sysvec = (REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text()
        # The slice ends after the exec stack layout #include, which orbis_onexec_old does not use.
        exec_old = no_includes(sysvec[sysvec.index('static void\norbis_onexec_old('):sysvec.index('/*\n * The native ELF auxv writer')])
        native_source = (self.scratch / 'sys/kern/kern_sig.c').read_text()
        bookkeeping = function(native_source, 'sigadmit') + native_source[native_source.index('static void\npostsig_done('):native_source.index('static struct thread *\nsigtd(')]
        source = (amd64_md() + prefix + no_includes((SCE / 'sce_xi.h').read_text()) + private + no_includes((SCE / 'sce_xi_signal_lifecycle.h').read_text()) + glue + native +
                  state + no_includes((SCE / 'sce_xi_host_signal.c').read_text()) +
                  virtual + admission + register + lifecycle + bookkeeping +
                  '#define SCE_HOST_AMD64 1\n' + teardown + exit_thread + exec_old + checks)
        src, exe = self.scratch / 'signal.c', self.scratch / 'signal'
        src.write_text(source)
        result = subprocess.run([shutil.which('clang'), '-std=gnu17', '-O1', '-g',
                                 '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                                 '-fno-sanitize-recover=undefined', str(src), '-o', str(exe)],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        for case in ('transport', 'exec', 'reservations', 'tls', 'mode', 'suspend', 'lifecycle', 'service'):
            with self.subTest(case=case):
                result = subprocess.run([str(exe), case], capture_output=True, text=True, timeout=20)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('xi signal production transport PASS', result.stdout)

    def test_native_pending_selection_and_dequeue(self):
        shim, checks = (REPO / 'tests/orbis/host/xi_signal_pending.c').read_text().split('/* PRODUCTION */')
        native = (self.scratch / 'sys/kern/kern_sig.c').read_text()
        source = shim + ''.join(function(native, name) for name in ('sigadmit', 'issignal', 'postsig')) + checks
        src, exe = self.scratch / 'pending.c', self.scratch / 'pending'
        src.write_text(source)
        subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                        '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                        str(src), '-o', str(exe)], check=True)
        result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('native pending selection dequeue gate PASS', result.stdout)

    def test_native_header_syntax(self):
        obj = Path(os.environ.get('MAKEOBJDIRPREFIX', '~/src/orbkit-dev/obj')).expanduser()
        obj = obj / str(self.freebsd).lstrip('/') / 'amd64.amd64/sys/OPENPROSPERO'
        if not (obj / 'vnode_if.h').exists():
            self.skipTest('Generated FreeBSD vnode_if.h unavailable; supervisor must syntax-check')
        inc = self.scratch / 'includes'
        inc.mkdir()
        (inc / 'machine').symlink_to(self.freebsd / 'sys/amd64/include')
        (inc / 'x86').symlink_to(self.freebsd / 'sys/x86/include')
        flags = [shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                 '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                 *KERNEL_WARNINGS, '-I', str(inc), '-I', str(self.scratch / 'sys'),
                 '-I', str(obj), '-I', str(self.freebsd / 'sys'),
                 '-I', str(self.freebsd / 'include'), '-I', str(REPO / 'kernel/sys'),
                 '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                 '-D__printf__=__freebsd_kprintf__']
        probe = self.scratch / 'native-layout.c'
        probe.write_text("""
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/ucontext.h>
#include <machine/frame.h>
#include <machine/sigframe.h>
#define SIZE(t,n) _Static_assert(sizeof(t) == (n), #t)
#define OFFSET(t,f,n) _Static_assert(__offsetof(t,f) == (n), #t "." #f)
SIZE(mcontext_t, 800); SIZE(ucontext_t, 880); SIZE(struct sigframe, 976);
SIZE(struct trapframe, 192);
OFFSET(struct sigframe, sf_uc, 16); OFFSET(struct sigframe, sf_si, 896);
OFFSET(ucontext_t, uc_mcontext, 16);
OFFSET(mcontext_t, mc_rdi, 8); OFFSET(mcontext_t, mc_r11, 88);
OFFSET(mcontext_t, mc_rip, 160); OFFSET(mcontext_t, mc_rsp, 184);
OFFSET(mcontext_t, mc_fpstate, 224); OFFSET(mcontext_t, mc_fsbase, 736);
OFFSET(mcontext_t, mc_gsbase, 744); OFFSET(mcontext_t, mc_xfpustate, 752);
OFFSET(mcontext_t, mc_xfpustate_len, 760); OFFSET(mcontext_t, mc_tlsbase, 768);
""")
        result = subprocess.run([*flags, str(probe)], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        for name in ('sce/sce_xi.c', 'sce/sce_xi_exec.c', 'sce/sce_thread.c', 'sce/sce_xi_signal.c',
                     'sce/sce_xi_host_signal.c', 'orbis/orbis_sysvec.c',
                     'orbis/orbis_signal.c', 'sce/sce_dynlib_bind.c',
                     'sce/sce_dynlib.c', 'sce/sce_vm.c'):
            with self.subTest(source=name):
                result = subprocess.run([*flags, str(REPO / 'kernel/sys/compat' / name)],
                                        capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
