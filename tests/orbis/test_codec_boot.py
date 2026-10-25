"""Execute codec boot handlers with the checked production VM/dmem harness."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run
import test_gc_boot
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]


class CodecBoot(unittest.TestCase):
    def test_production_boot_shapes_state_isolation_lifetime_and_refusal(self):
        source = test_gc_boot.program().split('int main(void) {')[0]
        source += (REPO / 'tests/orbis/host/codec_boot.c').read_text()
        with tempfile.TemporaryDirectory(prefix='orbis-codec-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(source)
            compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                *KERNEL_WARNINGS, '-Wno-missing-prototypes', '-Wno-unused-function', '-Wno-unused-variable',
                '-fsanitize=address,undefined', '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)],
                capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('codec boot host PASS', result.stdout)

    def test_guest_build_contract_and_selection(self):
        with tempfile.TemporaryDirectory(prefix='orbis-codec-guest-') as directory:
            cc = os.environ.get('CC') or shutil.which('clang')
            lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
            for name, crt, extra, builder in (
                ('codec_boot', 'sce_crt.S', ['fork_child.S'], build.build_image),
                ('codec_boot_native', 'native_crt.S', [], build.build_native)):
                builder(cc, lld, name, [str(Path(build.IMAGES, n)) for n in
                        [crt, *extra, name + '.c']], directory)
        plan = run.make_plan({'self': {'refused': {}}})
        records = tomllib.loads((REPO / 'contracts/orbis/devices.toml').read_text())['device']
        for name in ('uvd', 'vce'):
            record = next(r for r in records if r['name'] == name)
            self.assertIn(tuple(record['test'].split('#')), plan.anchors)
        self.assertEqual(run.select_groups(['codec_boot.c'], plan, []), {'setup', 'codec_boot'})
