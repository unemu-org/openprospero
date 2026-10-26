"""Execute AJM boot handlers with the checked production VM/dmem harness."""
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


class AjmBoot(unittest.TestCase):
    def test_production_boot_shapes_state_isolation_lifetime_and_refusal(self):
        source = test_gc_boot.program().split('int main(void) {')[0]
        source += (REPO / 'tests/orbis/host/ajm_boot.c').read_text()
        with tempfile.TemporaryDirectory(prefix='orbis-ajm-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(source)
            compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                *KERNEL_WARNINGS, '-Wno-missing-prototypes', '-Wno-unused-function', '-Wno-unused-variable',
                '-fsanitize=address,undefined', '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)],
                capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('ajm boot host PASS', result.stdout)

    def test_guest_build_contract_and_selection(self):
        with tempfile.TemporaryDirectory(prefix='orbis-ajm-guest-') as directory:
            cc = os.environ.get('CC') or shutil.which('clang')
            lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
            for name, crt, extra, builder in (
                ('ajm_boot', 'sce_crt.S', ['fork_child.S'], build.build_image),
                ('ajm_boot_native', 'native_crt.S', [], build.build_native)):
                builder(cc, lld, name, [str(Path(build.IMAGES, n)) for n in
                        [crt, *extra, name + '.c']], directory)
        plan = run.make_plan({'self': {'refused': {}}})
        records = tomllib.loads((REPO / 'contracts/orbis/devices.toml').read_text())['device']
        for name in ('ajm',):
            record = next(r for r in records if r['name'] == name)
            self.assertIn(tuple(record['test'].split('#')), plan.anchors)
        self.assertEqual(run.select_groups(['ajm_boot.c'], plan, []), {'setup', 'ajm_boot'})

    def test_optional_original_audio_client_and_launcher_build(self):
        sdk = Path(os.environ.get('ORBSDK', Path.home() / 'src/orbis-ports/orbsdk'))
        if not (sdk / 'build/sysroot/usr/lib/crt1.o').exists():
            self.skipTest('original-library client build needs the local orbsdk CRT')
        with tempfile.TemporaryDirectory(prefix='orbis-ajm-original-') as directory:
            cc = os.environ.get('CC') or shutil.which('clang')
            lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
            build.build_ipmi_public(cc, lld, str(sdk), directory, 'ajm_audio')
            build.build_image(cc, lld, 'ajm_mbus', [str(Path(build.IMAGES, n)) for n in
                              ('sce_crt.S', 'ajm_mbus.c')], directory)
            build.build_native(cc, lld, 'ajm_audiod_native', [
                str(Path(build.IMAGES, 'native_crt.S')),
                str(Path(build.IMAGES, 'fork_child.S')),
                str(REPO / 'tests/orbis/ajm_audiod_native.c')], directory)
