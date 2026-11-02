"""Production GC submit/scanout admission under deterministic fork races."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


class GraphicsAdmission(unittest.TestCase):
    def test_submit_sleep_and_scanout_revoke_recheck_fork_gate(self):
        gc = (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
        fork = (REPO / 'kernel/sys/compat/sce/sce_fork.c').read_text()
        gate = fork[fork.index('int\nsce_aspace_fork_wait('):fork.index('/* All non-NULL')]
        scanout = gc[gc.index('int\norbis_gpu_scanout('):gc.index('/* The caller has retired its port')]
        submit = gc[gc.index('int\norbis_gc_forward_flip('):gc.index('void\norbis_gc_detach(')]
        shim = (REPO / 'tests/orbis/host/gc_admission.c').read_text()
        source = shim.replace('/* GATE */', gate).replace('/* SCANOUT */', scanout)
        source = source.replace('/* SUBMIT */', submit)
        with tempfile.TemporaryDirectory(prefix='gc-admission-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(source)
            compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                '-Wall', '-Wextra', '-Werror', '-O1', '-g', '-fsanitize=address,undefined',
                str(path), '-o', str(exe)], capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('GC fork admission PASS', result.stdout)
