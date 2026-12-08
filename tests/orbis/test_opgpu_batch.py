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

    def test_concurrent_callers_with_production_reaping(self):
        source = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.c').read_text()
        header = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.h').read_text()
        wire = header[header.index('#define OPGPU_FRAME_MAX'):header.index('/* Optional-device')]
        transfer = header[header.index('struct opgpu_transfer {'):header.index('typedef void')]
        records = source[source.index('#define OPGPU_NRX'):source.index('struct opgpu_softc {')]
        rx = source[source.index('static void\nopgpu_receive('):source.index('/* Take every reply')]
        reap = source[source.index('static struct opgpu_req *\nopgpu_reap('):source.index('static int\nopgpu_live_prepare(')]
        call = source[source.index('static void\nopgpu_transport_call('):source.index('/*\n * One request/response')]
        shim = (REPO / 'tests/orbis/host/opgpu_concurrent.c').read_text()
        gc = (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
        cleanup = (REPO / 'tests/orbis/host/opgpu_gc.c').read_text()
        cleanup = (cleanup.replace('/* CREDIT */', gc[gc.index('static int\ngc_transfer_owned('):gc.index('int\norbis_gpu_send(')])
                   .replace('/* EXPORT */', gc[gc.index('struct gc_export {'):gc.index('SDT_PROVIDER_DECLARE')])
                   .replace('/* UNPIN */', gc[gc.index('static void\ngc_unpin('):gc.index('static uint64_t\ngc_page_limit(')])
                   .replace('/* SPLIT_REVOKE */', gc[gc.index('static struct gc_export *\ngc_split('):gc.index('int\nsce_gpu_revoke(')])
                   .replace('/* RESULT */', gc[gc.index('static int\ngc_submit_result('):gc.index('static int\ngc_send(')])
                   .replace('/* RETIRE */', gc[gc.index('static int\ngc_retire_submit('):gc.index('/* gpu_busy reserves')])
                   .replace('/* PUBLISH */', gc[gc.index('static int\ngc_publish_plan('):gc.index('/* Called without graphics sx or a preparation')]))
        program = (shim.replace('/* WIRE */', (REPO / 'graphics/protocol/errors.h').read_text() + wire + transfer)
                   .replace('/* RECORDS */', records).replace('/* RX */', rx)
                   .replace('/* REAP */', reap).replace('/* CALL */', call).replace('/* GC */', cleanup))
        with tempfile.TemporaryDirectory(prefix='opgpu-concurrent-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(program)
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11', '-pthread',
                            '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                            str(path), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('late same-context MAP batch doorbell retained submit PASS', result.stdout)
            self.assertIn('concurrent independent completion timeout reset detach PASS', result.stdout)
            self.assertIn('cold submit control progress stalled host PASS', result.stdout)
            self.assertIn('older flip younger execution bounded publisher PASS', result.stdout)
            self.assertIn('slow scanout invalidation both orders bounded publisher PASS', result.stdout)
            self.assertIn('GC unpublished rollback FIFO capacity uncertain publication PASS', result.stdout)

    def test_real_kernel_headers(self):
        from test_metadbg import KERNEL_WARNINGS
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        with tempfile.TemporaryDirectory(prefix='opgpu-headers-') as tmp:
            # Generate interface headers in scratch only, without a kernel build.
            for interface in ('kern/bus_if.m', 'kern/device_if.m', 'dev/pci/pci_if.m',
                              'dev/virtio/virtio_if.m', 'dev/virtio/virtio_bus_if.m'):
                subprocess.run(['awk', '-f', str(freebsd / 'sys/tools/makeobjops.awk'),
                                str(freebsd / 'sys' / interface), '-h'], cwd=tmp, check=True)
            subprocess.run(['awk', '-f', str(freebsd / 'sys/tools/vnode_if.awk'),
                            str(freebsd / 'sys/kern/vnode_if.src'), '-h', '-p', '-q'], cwd=tmp, check=True)
            flags = [os.environ.get('CC') or shutil.which('clang'),
                     '-ffreestanding', '-fsyntax-only', '-std=gnu17',
                     '-nostdinc', *KERNEL_WARNINGS, '-I', tmp, '-I', str(REPO / 'kernel/sys'),
                     '-I', str(freebsd / 'sys'), '-I', str(freebsd / 'include'),
                     '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                     '-D__printf__=__freebsd_kprintf__']
            # Both modules participate in the arm64 images. Check GC and its
            # DCE caller with the same real machine headers as the transport.
            for arch, target in (('amd64', 'x86_64'), ('arm64', 'aarch64')):
                includes = Path(tmp, arch)
                includes.mkdir()
                (includes / 'machine').symlink_to(freebsd / f'sys/{arch}/include')
                if arch == 'amd64':
                    (includes / 'x86').symlink_to(freebsd / 'sys/x86/include')
                for path in ('dev/virtio/opgpu/opgpu.c', 'compat/orbis/dev/gc/gc_exec.c',
                             'compat/orbis/dev/dce/dce_exec.c', 'compat/orbis/dev/dce/dce.c',
                             'compat/orbis/dev/gc/gc.c', 'compat/orbis/dev/gc/graphics.c',
                             'compat/orbis/dev/gc/gc_queue.c'):
                    with self.subTest(arch=arch, source=path):
                        result = subprocess.run([*flags, '-target', f'{target}-unknown-freebsd15',
                                                 '-I', str(includes), str(REPO / 'kernel/sys' / path)],
                                                capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0, result.stderr)

    def test_publication_drain_timeout_and_partial_failure(self):
        source = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.c').read_text()
        start = source.index('static void\nopgpu_transport_call(')
        call = source[start:source.index('/*\n * One request/response', start)]
        start = source.index('static void\nopgpu_receive(')
        rx = source[start:source.index('/* Take every reply', start)]
        header = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.h').read_text()
        wire = header[header.index('#define OPGPU_FRAME_MAX'):header.index('/* Optional-device')]
        transfer = header[header.index('struct opgpu_transfer {'):header.index('typedef void')]
        records = source[source.index('#define OPGPU_NRX'):source.index('struct opgpu_softc {')]
        shim = (REPO / 'tests/orbis/host/opgpu_batch.c').read_text()
        with tempfile.TemporaryDirectory(prefix='opgpu-batch-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(shim.replace('/* WIRE */', (REPO / 'graphics/protocol/errors.h').read_text() + wire + transfer + records)
                           .replace('/* RX */', rx).replace('/* CALL */', call))
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11',
                            '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                            str(path), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('MAP batch PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
