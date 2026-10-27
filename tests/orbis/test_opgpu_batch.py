"""Run production MAP publication/wait logic against a deterministic ring."""
import os
import importlib.util
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


class MapBatch(unittest.TestCase):
    def test_quiet_vm_log_allows_errors_but_rejects_routine_event_details(self):
        sys.path.insert(0, str(REPO / 'tests/vhost'))
        try:
            spec = importlib.util.spec_from_file_location('nodraw_probe', REPO / 'tests/vhost/run_nodraw.py')
            probe = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(probe)
        finally:
            sys.path.pop(0)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp, 'backend.log')
            path.write_text('opgpu: request_seq=10 event_seq=10 Error { ctx: 2 }\n')
            probe.verify_quiet_log(path)
            for kind in ('Label', 'SubmitComplete', 'FlipDone'):
                path.write_text(f'opgpu: request_seq=10 event_seq=20 {kind} {{ ctx: 2 }}\n')
                with self.assertRaisesRegex(RuntimeError, 'verbose'):
                    probe.verify_quiet_log(path)

    def test_publication_drain_timeout_and_partial_failure(self):
        source = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.c').read_text()
        start = source.index('static void\nopgpu_transport_call(')
        call = source[start:source.index('/*\n * One request/response', start)]
        start = source.index('static void\nopgpu_receive(')
        rx = source[start:source.index('/* Take every reply', start)]
        header = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.h').read_text()
        wire = header[header.index('#define OPGPU_FRAME_MAX'):header.index('/* Optional-device')]
        transfer = header[header.index('struct opgpu_transfer {'):header.index('typedef void')]
        shim = (REPO / 'tests/orbis/host/opgpu_batch.c').read_text()
        with tempfile.TemporaryDirectory(prefix='opgpu-batch-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(shim.replace('/* WIRE */', (REPO / 'graphics/protocol/errors.h').read_text() + wire + transfer)
                           .replace('/* RX */', rx).replace('/* CALL */', call))
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11',
                            '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                            str(path), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('MAP batch PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
