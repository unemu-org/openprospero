"""Execute the production idle input pump and HID dispatcher on the host."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

REPO = Path(__file__).resolve().parents[2]


class OpgpuPad(unittest.TestCase):
    def test_real_freebsd_headers_and_module_recipe_on_both_architectures(self):
        import build
        from test_metadbg import KERNEL_WARNINGS
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        cc = os.environ.get('CC') or shutil.which('clang')
        with tempfile.TemporaryDirectory(prefix='opgpu-pad-headers-') as tmp:
            for interface in ('kern/bus_if.m', 'kern/device_if.m', 'dev/pci/pci_if.m',
                              'dev/virtio/virtio_if.m', 'dev/virtio/virtio_bus_if.m'):
                subprocess.run(['awk', '-f', str(freebsd / 'sys/tools/makeobjops.awk'),
                                str(freebsd / 'sys' / interface), '-h'], cwd=tmp, check=True)
            wire = Path(tmp, 'wire.c')
            wire.write_text('#include <sys/types.h>\n#include "graphics/protocol/input.h"\n'
                            '_Static_assert(__offsetof(struct opgpu_pad_frame, epoch) == 16, "epoch");\n'
                            '_Static_assert(__offsetof(struct opgpu_pad_frame, sample) == 24, "sample");\n'
                            '_Static_assert(__offsetof(struct opgpu_pad_frame, revision) == 38, "revision");\n')
            for arch, target, machine_flags in (
                    ('amd64', 'x86_64', ['-mno-red-zone', '-mno-mmx', '-mno-sse',
                                         '-msoft-float', '-mcmodel=kernel']),
                    ('arm64', 'aarch64', ['-mgeneral-regs-only'])):
                with self.subTest(arch=arch):
                    inc = Path(tmp, arch)
                    inc.mkdir()
                    (inc / 'machine').symlink_to(freebsd / 'sys' / arch / 'include')
                    if arch == 'amd64':
                        (inc / 'x86').symlink_to(freebsd / 'sys/x86/include')
                    flags = [cc, '-target', target + '-unknown-freebsd15', '-fsyntax-only',
                             '-ffreestanding', '-fno-common', '-fno-pic', '-fno-stack-protector',
                             '-std=gnu17', '-nostdinc', *machine_flags, *KERNEL_WARNINGS,
                             '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                             '-D__printf__=__freebsd_kprintf__', '-I', tmp, '-I', str(inc),
                             '-I', str(REPO / 'kernel/sys'), '-I', str(freebsd / 'sys'),
                             '-I', str(freebsd / 'include'), '-I', str(REPO)]
                    for unit in (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.c',
                                 REPO / 'tests/orbis/kmod/opgpu_pad_test.c', wire):
                        result = subprocess.run([*flags, str(unit)], capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0, result.stderr)
                    # Exercise the actual build.py target/flags, replacing object
                    # emission with syntax-only compilation and never running lld.
                    def syntax_only(command):
                        if command[0] == cc:
                            self.assertEqual(command[command.index('-target') + 1], target + '-unknown-freebsd15')
                            for flag in machine_flags:
                                self.assertIn(flag, command)
                            end = command.index('-c')
                            result = subprocess.run([*command[:end], '-fsyntax-only', command[end + 1]],
                                                    capture_output=True, text=True)
                            self.assertEqual(result.returncode, 0, result.stderr)
                        else:
                            self.assertEqual(command[0], 'unused-lld')
                    with patch.object(build, 'run', side_effect=syntax_only):
                        build.build_hid_state_module(cc, 'unused-lld', tmp,
                                                    name='opgpu_pad_test', arch=arch)

    def test_thread_exit_shutdown_suspend_and_allocation_failure(self):
        source = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.c').read_text()
        worker = source[source.index('static void\nopgpu_pad_worker('):source.index('static int\nopgpu_probe')]
        lifecycle = source[source.index('static int\nopgpu_shutdown('):source.index('static device_method_t opgpu_methods[]')]
        attach = source[source.index('static int\nopgpu_attach('):]
        allocation = attach[attach.index('\tif (sc->pad_vq != NULL) {'):attach.index('\n\n\n\t/*')]
        reinit = source[source.index('static int\nopgpu_reinit('):]
        reset_guard = reinit[reinit.index('\tsx_xlock(&sc->pad_run);'):reinit.index('\topgpu_pad_release(sc);')]
        shim = (REPO / 'tests/orbis/host/opgpu_pad_lifecycle.c').read_text()
        with tempfile.TemporaryDirectory(prefix='opgpu-pad-lifecycle-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(shim.replace('/* WORKER */', worker)
                            .replace('/* LIFECYCLE */', lifecycle)
                            .replace('/* RESET_GUARD */', reset_guard)
                            .replace('/* ALLOCATION */', allocation))
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11',
                            '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                            '-pthread', str(path), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('lifecycle and allocation PASS', result.stdout)

    def test_production_pump_and_exact_jail_dispatch(self):
        source = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.c').read_text()
        handlers = source[source.index('/* Input production handler.'):source.index('static int\nopgpu_probe')]
        messages = source[source.index('struct opgpu_msg {'):source.index('#define\tOPGPU_NREQ')]
        messages = messages.replace('CTASSERT(OPGPU_PAD_BUTTONS == SCE_HID_PAD_BUTTONS);', '')
        call = source[source.index('static int\nopgpu_call('):source.index('static void\nopgpu_wait_mode(')]
        lifecycle = source[source.index('static int\nopgpu_shutdown('):source.index('static device_method_t opgpu_methods[]')]
        shim = (REPO / 'tests/orbis/host/opgpu_pad.c').read_text()
        with tempfile.TemporaryDirectory(prefix='opgpu-pad-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(shim.replace('/* WIRE */', (REPO / 'graphics/protocol/input.h').read_text())
                            .replace('/* HANDLERS */', handlers)
                            .replace('/* MESSAGES */', messages)
                            .replace('/* CALL */', call)
                            .replace('/* LIFECYCLE */', lifecycle))
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11',
                            '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                            '-pthread',
                            str(path), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('production handlers PASS', result.stdout)
            self.assertIn('bulk benchmark execution budget and bounded timeout PASS', result.stdout)
            self.assertIn('boot login to keyboard handoff PASS', result.stdout)
            self.assertIn('polling control/input concurrency PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
