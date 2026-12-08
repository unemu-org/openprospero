"""Run production pin/publication and profile caps with checked VM primitives."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


class ScanoutExports(unittest.TestCase):
    def test_surface_pins_publication_and_profile_physical_limits(self):
        source = (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
        structure = re.search(r'struct gc_export \{.*?\n\};', source, re.S)[0]
        pin = source[source.index('static void\ngc_unpin('):source.index('bool\norbis_gpu_attached(')]
        publish = source[source.index('static int\ngc_publish_plan('):source.index('/* Called without graphics sx or a preparation')]
        header = (REPO / 'kernel/sys/compat/sce/sce_dmem.h').read_text()
        dmem = (REPO / 'kernel/sys/compat/sce/sce_dmem.c').read_text()
        # Use the production profile definitions, including their direct units.
        profiles = '\n'.join(
            re.search(rf'^#define SCE_DMEM_{name}\s+.*$', header, re.M)[0]
            for name in ('UNITS', 'CAPACITY'))
        profiles += '\n' + re.search(r'struct sce_mem_profile \{.*?\n\};', header, re.S)[0]
        profiles += '\n' + '\n'.join(re.findall(
            r'static const struct sce_mem_profile sce_mem_(?:service|title)\s*=.*?;',
            dmem, re.S))
        shim = (REPO / 'tests/orbis/host/gc_scanout.c').read_text()
        with tempfile.TemporaryDirectory(prefix='gc-scanout-') as tmp:
            path, executable = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(shim.replace('/* STRUCTURE */', structure)
                            .replace('/* PROFILES */', profiles)
                            .replace('/* CREDIT */', source[source.index('static int\ngc_transfer_owned('):source.index('int\norbis_gpu_send(')])
                            .replace('/* PIN */', pin).replace('/* PUBLISH */', publish))
            result = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                                     '-Wall', '-Wextra', '-Werror', '-O1', '-g',
                                     '-fsanitize=address,undefined', str(path), '-o', str(executable)],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('failure ownership PASS', result.stdout)
            self.assertIn('title >1 GiB publication, cached accounting, profile and physical guard limits PASS',
                          result.stdout)
            self.assertIn('async pin discovers post-ioctl GPU mappings in retained owner VM PASS',
                          result.stdout)
