"""Production launch handlers + budget lifecycle, actual headers, guest fixture/oracle."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import build
import launch_guest
import run
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


class Launch(unittest.TestCase):
    def test_production_handlers_with_budget_lifetime_and_sanitizers(self):
        header = (SCE / 'sce_dynlib.h').read_text()
        record = header[header.index('struct sce_launch_record {'):header.index('struct sce_proc {')]
        text = (REPO / 'tests/orbis/host/budget_shim.h').read_text().replace('/* LAUNCH_RECORD */', record)
        text += '\n#include "compat/sce/sce_budget_policy.h"\n'
        for name in ('sce_budget.c', 'sce_launch.c'):
            text += re.sub(r'^#include[^\n]*\n', '', (SCE / name).read_text(), flags=re.M)
        text += (REPO / 'tests/orbis/host/launch.c').read_text()
        with tempfile.TemporaryDirectory(prefix='orbis-launch-') as tmp:
            src, exe = Path(tmp, 'launch.c'), Path(tmp, 'launch')
            src.write_text(text)
            subprocess.run([shutil.which('clang'), '-pthread', '-O1', '-g', *KERNEL_WARNINGS,
                            '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('launch host: bounds permissions pairs races isolation budget lifetime PASS', result.stdout)

    def test_kernel_headers_with_actual_warning_flags(self):
        fb = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='launch-kernel-headers-') as tmp:
            Path(tmp, 'machine').symlink_to(fb / 'sys/amd64/include')
            Path(tmp, 'x86').symlink_to(fb / 'sys/x86/include')
            flags = [shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                     '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc', *KERNEL_WARNINGS,
                     '-I', tmp, '-I', str(fb / 'sys'), '-I', str(fb / 'include'),
                     '-I', str(REPO / 'kernel/sys'), '-D_KERNEL', '-DKLD_MODULE',
                     '-DWITNESS', '-DINVARIANTS', '-D__printf__=__freebsd_kprintf__']
            result = subprocess.run([*flags, str(SCE / 'sce_launch.c')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_images_build(self):
        with tempfile.TemporaryDirectory(prefix='launch-images-') as tmp:
            llvm = Path(build.llvm_bin())
            build.build_image(str(llvm / 'clang'), str(llvm / 'ld.lld'), 'launch',
                              [str(Path(build.IMAGES, n)) for n in
                               ('sce_crt.S', 'fork_child.S', 'launch.c')], tmp)
            build.build_native(str(llvm / 'clang'), str(llvm / 'ld.lld'), 'launch_native',
                               [str(Path(build.IMAGES, n)) for n in
                                ('native_crt.S', 'launch_native.c')], tmp)

    def test_oracle_rejects_partial_failure_timeout_and_selects_syscalls(self):
        good = ''.join('ok   ' + x + '\n' for x in launch_guest.required())
        good += ''.join('launch-' + k + '-rc=0\n'
                        for k in ('system', 'title', 'native-host', 'native-jail'))
        self.assertTrue(launch_guest.ok(good, run.rc_of))
        for line in good.splitlines(keepends=True):
            self.assertFalse(launch_guest.ok(good.replace(line, ''), run.rc_of))
        for bad in ('', good + 'FAIL late\n', good.replace('system-rc=0', 'system-rc=124')):
            self.assertFalse(launch_guest.ok(bad, run.rc_of))
        subprocess.run(['sh', '-n'], input=launch_guest.command(run.J), text=True, check=True)
        plan = run.make_plan({'self': {'refused': {}}})
        records = run.contracts.load_toml(str(REPO / 'contracts/orbis/syscalls.toml'), 'syscall')
        for selector in ('648', '675', 'launch.c', 'launch_native.c'):
            self.assertEqual(run.select_groups([selector], plan, records), {'setup', 'launch'})


if __name__ == '__main__':
    unittest.main()
