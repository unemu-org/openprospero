"""Execute the kernel UFS2 formatter on regular host files via vn_rdwr."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'
FREEBSD = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()


def without_includes(text):
    return re.sub(r'^#include .*\n', '', text, flags=re.M)


class Mkfs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='orbis-mkfs-')
        cls.addClassCleanup(cls.tmp.cleanup)
        # Real on-disk structures and macros; omit only native include chains.
        headers = '\n'.join(without_includes((FREEBSD / 'sys' / path).read_text()) for path in (
            'ufs/ufs/dinode.h', 'ufs/ufs/dir.h', 'ufs/ffs/fs.h'))
        production = '\n'.join(without_includes((SCE / name).read_text()) for name in (
            'sce_ufs_mkfs.h', 'sce_pfsctl.h', 'sce_ufs_mkfs.c', 'sce_pfsctl.c'))
        shim = (REPO / 'tests/orbis/host/mkfs_shim.h').read_text()
        source = Path(cls.tmp.name, 'test.c')
        source.write_text(shim.replace('/* PINNED UFS HEADERS */', headers)
                          .replace('/* PRODUCTION */', production)
                          + (REPO / 'tests/orbis/host/mkfs.c').read_text())
        cls.exe = Path(cls.tmp.name, 'test')
        subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                        *KERNEL_WARNINGS, '-fsanitize=address,undefined',
                        str(source), '-o', str(cls.exe)], check=True)

    def scenario(self, length):
        result = subprocess.run([str(self.exe), str(length)], capture_output=True, text=True, timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('PASS', result.stdout)

    def test_minimum_image(self):
        self.scenario(8 * 32768)

    def test_shellcore_image(self):
        # S28's 96 requested 32K blocks plus the specified 32 MiB allowance.
        self.scenario(96 * 32768 + 32 * 1024 * 1024)

    def test_large_image(self):
        self.scenario(1024 * 1024 * 1024)

    def test_partial_last_cylinder_group(self):
        self.scenario(96 * 32768 + 32 * 1024 * 1024 + 32768)

    def test_requests_isolation_lifetime_and_all_write_failures(self):
        self.scenario(0)

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix='orbis-mkfs-headers-') as tmp:
            Path(tmp, 'machine').symlink_to(FREEBSD / 'sys/amd64/include')
            Path(tmp, 'x86').symlink_to(FREEBSD / 'sys/x86/include')
            subprocess.run(['awk', '-f', str(FREEBSD / 'sys/tools/vnode_if.awk'),
                            str(FREEBSD / 'sys/kern/vnode_if.src'), '-h', '-p', '-q'],
                           cwd=tmp, check=True)
            for name in ('sce_pfsctl.c', 'sce_ufs_mkfs.c'):
                with self.subTest(source=name):
                    result = subprocess.run([
                        os.environ.get('CC') or shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                        '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc', *KERNEL_WARNINGS,
                        '-I', tmp, '-I', str(FREEBSD / 'sys'), '-I', str(FREEBSD / 'include'),
                        '-I', str(REPO / 'kernel/sys'), '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                        '-D__printf__=__freebsd_kprintf__', str(SCE / name)], capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_probes_compile(self):
        cc = os.environ.get('CC') or shutil.which('clang')
        lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
        with tempfile.TemporaryDirectory(prefix='orbis-mkfs-images-') as tmp:
            build.build_image(cc, lld, 'mkfs', [str(Path(build.IMAGES, name)) for name in
                              ('sce_crt.S', 'mkfs.c')], tmp)
            build.build_native(cc, lld, 'mkfs_native', [str(Path(build.IMAGES, name)) for name in
                               ('native_crt.S', 'mkfs_native.c')], tmp)
        result = subprocess.run(['sh', '-n', str(REPO / 'tests/orbis/mkfs_guest.sh')])
        self.assertEqual(result.returncode, 0)

    def test_contract_devfs_and_guest_selection(self):
        records = tomllib.loads((REPO / 'contracts/orbis/devices.toml').read_text())['device']
        record = next(r for r in records if r['name'] == 'pfsctldev')
        self.assertEqual(record['status'], 'partial')
        self.assertEqual([(r['command'], r['direction'], r['size']) for r in record['ioctl']],
                         [(0x8078910f, 'in', 120)])
        self.assertIn('add path pfsctldev unhide', (REPO / 'config/devfs.orbis.rules').read_text().splitlines())
        plan = run.make_plan({'self': {'refused': {}}})
        self.assertIn(tuple(record['test'].split('#')), plan.anchors)
        for selector in ('mkfs', 'mkfs.c', 'mkfs_native.c'):
            self.assertEqual(run.select_groups([selector], plan, []), {'setup', 'mkfs'})


if __name__ == '__main__':
    unittest.main()
