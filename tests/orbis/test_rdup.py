"""Production handler with faultable services, and buildable guest coverage.

The host services assert lock/reference ordering; real file tables, credentials,
exec and WITNESS require the guest run. No Sony code or console access.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import build
import run

REPO = Path(__file__).resolve().parents[2]


class Rdup(unittest.TestCase):
    def test_production_cleanup_and_lock_protocol_with_sanitizers(self):
        production = (REPO / 'kernel/sys/compat/sce/sce_rdup.c').read_text()
        production = re.sub(r'^#include[^\n]*\n', '', production, flags=re.M)
        harness = (REPO / 'tests/orbis/host/rdup.c').read_text()
        with tempfile.TemporaryDirectory(prefix='orbis-rdup-host-') as directory:
            source = Path(directory, 'rdup.c')
            exe = Path(directory, 'rdup')
            source.write_text(harness.replace('/* PRODUCTION_HANDLER */', production))
            cc = os.environ.get('CC') or shutil.which('clang')
            self.assertIsNotNone(cc, 'host clang required')
            subprocess.run([cc, '-O1', '-g', '-Wall', '-Wextra', '-Werror',
                            '-fsanitize=address,undefined', str(source), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('rdup host: permissions, locks, exec rechecks, references, caps and failures PASS',
                          result.stdout)

    def test_guest_images_build_with_pinned_freestanding_toolchain(self):
        binpath = build.llvm_bin()
        with tempfile.TemporaryDirectory(prefix='orbis-rdup-images-') as directory:
            for name, crt, units, builder in (
                    ('rdup', 'sce_crt.S', ('fork_child.S', 'rdup.c'), build.build_image),
                    ('rdup_native', 'native_crt.S', ('rdup_native.c',), build.build_native)):
                builder(binpath + '/clang', binpath + '/ld.lld', name,
                        [str(Path(build.IMAGES, x)) for x in (crt, *units)], directory)

    def test_contract_and_images_select_the_rdup_guest_group(self):
        plan = run.make_plan({'self': {'refused': {}}})
        records = run.contracts.load_toml(str(REPO / 'contracts/orbis/syscalls.toml'), 'syscall')
        for selector in ('603', 'rdup', 'rdup.c', 'rdup_native.c'):
            self.assertEqual(run.select_groups([selector], plan, records), {'setup', 'rdup'})


if __name__ == '__main__':
    unittest.main()
