"""Execute production export splitting/revocation with checked host primitives."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


class Exports(unittest.TestCase):
    def test_partial_revoke_waits_without_aspace_and_quarantines_on_failure(self):
        source = (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
        structure = re.search(r'struct gc_export \{.*?\n\};', source, re.S)[0]
        helpers = source[source.index('static struct gc_export *\ngc_split'):
                         source.index('/* gpu_busy reserves the shared cache')]
        result = source[source.index('static int\ngc_submit_result('):source.index('static int\ngc_send(')]
        errors = (REPO / 'graphics/protocol/errors.h').read_text()
        shim = (REPO / 'tests/orbis/host/gc_exports.c').read_text()
        with tempfile.TemporaryDirectory(prefix='gc-exports-') as tmp:
            path, executable = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(shim.replace('/* STRUCTURE */', structure)
                            .replace('/* HELPERS */', errors + result + helpers))
            result = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                                     '-pthread', '-Wall', '-Wextra', '-Werror', '-O1', '-g',
                                     '-fsanitize=address,undefined', str(path), '-o', str(executable)],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('partial revoke, in-flight wait, unrelated mmap, quarantine PASS', result.stdout)
