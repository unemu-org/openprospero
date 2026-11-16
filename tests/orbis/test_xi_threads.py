"""Stage-B production lifecycle with lock/fault doubles; no guest execution."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS
from xi_kernel_headers import prepare_headers
from test_xi_skeleton import no_includes

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


class XiThreads(unittest.TestCase):
    def test_kernel_headers(self):
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='xi-thread-headers-') as tmp:
            includes = prepare_headers(tmp, freebsd)
            flags = [shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                     '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                     *KERNEL_WARNINGS, *includes, '-I', str(freebsd / 'sys'),
                     '-I', str(freebsd / 'include'), '-I', str(REPO / 'kernel/sys'),
                     '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                     '-D__printf__=__freebsd_kprintf__']
            for name in ('sce/sce_xi.c', 'sce/sce_thread.c', 'orbis/orbis_sysvec.c'):
                with self.subTest(source=name):
                    result = subprocess.run([*flags, str(REPO / 'kernel/sys/compat' / name)],
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)

    def test_prepare_adopt_cancel_and_exit(self):
        shim, checks = (REPO / 'tests/orbis/host/xi_threads.c').read_text().split('/* HOST TESTS */')
        source = no_includes((SCE / 'sce_xi.h').read_text())
        source = shim + source
        impl = (SCE / 'sce_xi.c').read_text()
        doubles = checks.split('/* PRODUCTION */')[0]
        owner = (SCE / 'sce_thread.c').read_text()
        predicate = owner[owner.index('bool\nsce_thread_xi_last('):owner.index('void\nsce_thread_exec(')]
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        signal = (freebsd / 'sys/kern/kern_sig.c').read_text()
        notify = signal[signal.index('void\nsignotify('):signal.index('/*', signal.index('void\nsignotify('))]
        source += doubles.replace('/* LAST GUEST PREDICATE */', predicate).replace('/* SIGNOTIFY */', notify)
        # The child report is an #include of a .c file inside the slice; it is not under test here.
        source += no_includes(impl[impl.index('struct xi_prepared {'):impl.index('/* No operational XI state is modified.')])
        source += checks.split('/* PRODUCTION */')[1]
        with tempfile.TemporaryDirectory(prefix='orbis-xi-threads-') as tmp:
            src, exe = Path(tmp, 'threads.c'), Path(tmp, 'threads')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-O1', '-g',
                            '-Wall', '-Wextra', '-Werror', '-Wno-unused-function', '-pthread', '-fsanitize=address,undefined',
                            '-fno-sanitize-recover=undefined', str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('xi threads: prepare adopt cancel robust last and fault paths PASS', result.stdout)
            self.assertIn('xi threads: asynchronous last/internal, simultaneous exits, '
                          'prepare/exit and cancel/exit PASS', result.stdout)

    def test_guest_record_owner_and_internal_signal_mask(self):
        from test_thr_prio import SHIM
        source = SHIM + no_includes((SCE / 'sce_thread.c').read_text()) + r'''
int main(void) {
    init_hook(NULL);
    translated = true;
    sce_thread_schedtail(&created);
    assert(created.td_sigmask == (~0UL & ~0x10100UL));
    sce_thread_start(&creator);
    creator.td_sigmask = 0x1234;
    assert(sce_thread_xi_set_ctx(&creator, 0x7e0000001040) == 0);
    struct thr_param param = {.stack_size = 32768, .spare = {"guest",0,0}};
    struct orbis_thr_new_args args = {&param, sizeof(param)};
    allow(&param, sizeof(param), 1); allow("guest", 6, 0);
    assert(sys_orbis_thr_new(&creator, &args) == 0);
    assert(!strcmp(created.td_name, "guest") && created.td_sigmask == creator.td_sigmask);
    assert(sce_thread_xi_ctx(&created) == 0x7e0000000040);
    PROC_LOCK(&proc);
    assert(!sce_thread_xi_last(&creator));
    sce_thread_exit(&created);
    assert(sce_thread_xi_last(&creator));
    sce_thread_exit(&created); /* Later native exit is idempotent. */
    PROC_UNLOCK(&proc);
    assert(!sce_thread_has_record(&created) && context_exits == 2);
    assert(created.td_sigmask == (~0UL & ~0x10100UL));
    args.param_size = -1;
    assert(sys_orbis_thr_new(&creator, &args) == EINVAL && cancels == 1);
    args.param_size = sizeof(param); adopt_error = EFAULT;
    assert(sys_orbis_thr_new(&creator, &args) == EFAULT && cancels == 2);
    fini_hook(NULL); assert(allocations == 0 && delegated == 0 && native_sets > 0 && before_run == 0);
    puts("xi thread owner PASS");
}
'''
        from test_xi_decode import XiDecode
        XiDecode.compile_run(self, source, 'xi thread owner PASS')


if __name__ == '__main__':
    unittest.main()
