"""S1 cross-unit registry behavior with a second nonempty pool in host doubles."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import test_dmem_share
from test_metadbg import KERNEL_WARNINGS


class DirectUnits(unittest.TestCase):
    def test_freebsd_headers_with_witness_and_invariants(self):
        repo = test_dmem_share.REPO
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        obj = Path(os.environ.get('MAKEOBJDIRPREFIX', '~/src/orbkit-dev/obj')).expanduser()
        kobj = Path(f'{obj}{freebsd.resolve()}/amd64.amd64/sys/OPENPROSPERO')
        with tempfile.TemporaryDirectory(prefix='orbis-dmem-units-headers-') as directory:
            Path(directory, 'machine').symlink_to(freebsd / 'sys/amd64/include')
            Path(directory, 'x86').symlink_to(freebsd / 'sys/x86/include')
            for source in ('sce/sce_dmem.c', 'sce/sce_vm.c', 'sce/sce_fork.c',
                           'sce/sce_blockpool.c', 'sce/sce_scanin.c',
                           'sce/sce_sysctl.c', 'sce/imgact_sce.c', 'orbis/dev/uvd/codec.c',
                           'orbis/dev/gc/gc_exec.c'):
                with self.subTest(source=source):
                    p = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-target',
                        'x86_64-unknown-freebsd15', '-ffreestanding', '-fsyntax-only', '-std=gnu17',
                        '-nostdinc', *KERNEL_WARNINGS, '-I', directory, '-I', str(freebsd / 'sys'),
                        '-I', str(freebsd / 'include'), '-I', str(repo / 'kernel/sys'), '-I', str(kobj),
                        '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                        '-D__printf__=__freebsd_kprintf__', str(repo / 'kernel/sys/compat' / source)],
                        capture_output=True, text=True)
                    self.assertEqual(p.returncode, 0, p.stderr)

    def test_cross_unit_tokens_queries_grants_and_available(self):
        source = test_dmem_share.source().replace('int main(', 'int legacy_main(')
        source += (test_dmem_share.REPO / 'tests/orbis/host/dmem_units.c').read_text()
        with tempfile.TemporaryDirectory(prefix='orbis-dmem-units-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(source)
            p = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                '-Wall', '-Wextra', '-Werror', '-Wno-unused-function', '-Wno-unused-variable',
                '-fsanitize=address,undefined', str(src), '-o', str(exe)],
                capture_output=True, text=True)
            self.assertEqual(p.returncode, 0, p.stderr)
            p = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
            self.assertIn('dmem units host PASS', p.stdout)
