"""Run production CPU scanout pin/publication code with checked VM primitives."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


class ScanoutExports(unittest.TestCase):
    def test_surface_bounded_cpu_pins_and_publication(self):
        source = (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
        structure = re.search(r'struct gc_export \{.*?\n\};', source, re.S)[0]
        pin = source[source.index('static void\ngc_unpin('):source.index('bool\norbis_gpu_attached(')]
        publish = source[source.index('static int\ngc_publish('):source.index('/* Bounded CPU scanout')]
        shim = (REPO / 'tests/orbis/host/gc_scanout.c').read_text()
        with tempfile.TemporaryDirectory(prefix='gc-scanout-') as tmp:
            path, executable = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(shim.replace('/* STRUCTURE */', structure)
                            .replace('/* PIN */', pin).replace('/* PUBLISH */', publish))
            result = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                                     '-Wall', '-Wextra', '-Werror', '-O1', '-g',
                                     '-fsanitize=address,undefined', str(path), '-o', str(executable)],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('failure ownership PASS', result.stdout)
