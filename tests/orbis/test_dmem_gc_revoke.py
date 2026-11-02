"""Production dmem Release and GC revoke with a submit at a revoke sleep."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import test_dmem

REPO = test_dmem.REPO


def source():
    s = test_dmem.program()
    s = s.replace('unsigned fork_copies;', '''unsigned fork_copies;
struct gc_export *gpu_exports, *gpu_revoking;
bool gpu_busy, gpu_failed;
struct thread *gpu_changing;''', 1)
    # Replace the unattached-GPU doubles with production export revocation.
    start = s.index('/* These VM-only harnesses model an unattached GPU.')
    end = s.index('static struct sce_proc state =', start)
    s = s[:start] + '''int sce_gpu_revoke(struct sce_aspace *, uint64_t, uint64_t);
int sce_gpu_revoke_object(struct sce_aspace *, vm_object_t, uint64_t, uint64_t);
''' + s[end:]
    s = s.replace('static int sx_sleep(', 'static int gate_sleep(', 1)
    pos = s.index('static int gate_sleep(')
    s = s[:pos] + '''static int sx_sleep(void *, struct sx *, int, const char *, int);
''' + s[pos:]
    # Every CPU alias removal must already be safe, as must page removal.
    s = s.replace('int sce_mmap_revoke(struct thread *,',
                  'static void assert_revoked(void);\nint sce_mmap_revoke(struct thread *,', 1)
    s = s.replace('static void vm_object_page_remove(vm_object_t o, uint64_t lo, uint64_t hi, int opts) {',
                  'static void vm_object_page_remove(vm_object_t o, uint64_t lo, uint64_t hi, int opts) {\n assert_revoked();')
    s = s.replace('static int kern_munmap(struct thread *t, uintptr_t addr, size_t len) {',
                  'static int kern_munmap(struct thread *t, uintptr_t addr, size_t len) {\n assert_revoked();')
    gc = (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
    structure = re.search(r'struct gc_export \{.*?\n\};', gc, re.S)[0]
    helpers = gc[gc.index('static struct gc_export *\ngc_split'):
                 gc.index('/* A confirmed recoverable execution ERROR')]
    shim = (REPO / 'tests/orbis/host/dmem_gc_revoke.c').read_text()
    return s + shim.replace('/* STRUCTURE */', structure).replace('/* HELPERS */', helpers)


class DirectGpuRevoke(unittest.TestCase):
    def test_release_restarts_type_sweep_after_revoke_drops_lock(self):
        with tempfile.TemporaryDirectory(prefix='dmem-gc-revoke-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(source())
            compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                '-Wall', '-Wextra', '-Werror', '-Wno-unused-function', '-Wno-unused-variable',
                '-O1', '-g', '-fsanitize=address,undefined', str(path), '-o', str(exe)],
                capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('dmem GC revoke sweep PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
