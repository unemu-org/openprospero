"""S32 M8a host-only tests: authored files and command doubles; no builds/VMs."""
import argparse
import contextlib
import importlib
import io
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

import syscore_explore as s24
import syscore_trace
import evf_trace
import gpu_ipc_trace
import pad_script

ROOT = Path(s24.REPO)
GUEST = (ROOT / 'tests/orbis/syscore_guest.sh').read_text()


class Arm64(unittest.TestCase):
    def parse(self, directory, command='run', flags=()):
        argv = ['syscore_explore.py', '--out', str(directory), command, '--arch', 'arm64']
        if command == 'run':
            argv += ['--label', 'authored']
        with patch.object(sys, 'argv', argv + list(flags)), patch.object(
                s24, command, return_value=0) as operation:
            self.assertEqual(s24.main(), 0)
        return operation.call_args.args[0]

    def test_cli_defaults_and_mini_opt_in(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = self.parse(tmp)
            self.assertEqual(args.launch, 'direct')
            self.assertEqual(args.workaround, [])
            self.assertEqual(s24.launch_config(args)[1], '/system/sys/SceSysCore.elf')
            self.assertEqual(self.parse(tmp, flags=['--launch', 'mini']).launch, 'mini')
            self.assertEqual(self.parse(tmp, 'image').arch, 'arm64')

    def test_unsupported_features_refused_before_run(self):
        with tempfile.TemporaryDirectory() as tmp:
            for option, reason in (
                    (['--audio', 'wav'], 'arm64-audio'),
                    (['--opgpu-capture-after-submit', '0'], 'arm64-gpu-byte-captures'),
                    (['--opgpu-capture-window-bytes', '0'], 'arm64-gpu-byte-captures'),
                    (['--opgpu-capture-admission-tails'], 'arm64-gpu-byte-captures'),
                    (['--opgpu-capture-draw-class', 'textures'], 'arm64-gpu-byte-captures'),
                    (['--opgpu-capture-window', '1:2'], 'arm64-gpu-byte-captures'),
                    (['--pad-native-trace'], 'arm64-pid-probes'),
                    (['--np-snapshot'], 'x86-core-lldb'),
                    (['--module', '/authored/module'], 'arm64-module-overlay')):
                with self.subTest(option=option), contextlib.redirect_stderr(io.StringIO()) as err:
                    with self.assertRaises(SystemExit):
                        self.parse(tmp, flags=option)
                    self.assertIn(reason, err.getvalue())
        with self.assertRaisesRegex(ValueError, 'arm64-hvf-required'):
            s24.vm_environment({'A1_ACCEL': 'tcg'}, argparse.Namespace(arch='arm64'))

    def test_arm64_accepts_timed_and_login_pad_options_with_explicit_module(self):
        with tempfile.TemporaryDirectory() as tmp:
            module = Path(tmp, 's24_pad_test.ko')
            module.write_text('authored arm64 test module')
            script = '60:attach,130:press:ps,132:release:ps,170:press:ps,172:release:ps'
            args = self.parse(tmp, flags=['--launch', 'mini', '--wait', '900',
                '--pad-module', str(module), '--pad-script', script,
                '--pad-script-scale', '4', '--pad-script-max-seconds', '800'])
            self.assertEqual([s['scheduled_ms'] for s in s24.pad_config(args)],
                             [240000, 520000, 528000, 680000, 688000])
            args = self.parse(tmp, flags=['--pad-module', str(module), '--pad-login', '--wait', '900'])
            self.assertEqual(s24.pad_config(args)[0]['budget_ms'], 900000)
            for flags in (['--pad-script', '0:attach'], ['--pad-module', str(module)],
                    ['--pad-login'], ['--pad-script-scale', '2'],
                    ['--pad-module', str(module), '--pad-login', '--pad-script', script]):
                with self.subTest(flags=flags), contextlib.redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit):
                        self.parse(tmp, flags=flags)

    def test_type3_host_backing_preserves_sony_query_metadata(self):
        # Execute production dmem with the existing checked host VM doubles.
        # Select only dmem's host branch; no kernel or runtime is built.
        import ctypes as C
        import shutil
        import test_dmem as dmem
        production = (ROOT / 'kernel/sys/compat/sce/sce_dmem.c').read_text()
        production = re.sub(r'^#include .*\n', '', production, flags=re.M)
        source = dmem.program()
        self.assertIn(production, source)
        with tempfile.TemporaryDirectory() as tmp:
            for arm64, attr in ((False, 1), (True, 0)):
                cfile, library = Path(tmp, f'dmem-{arm64}.c'), Path(tmp, f'dmem-{arm64}.so')
                cfile.write_text(source.replace(production,
                    ('#define SCE_HOST_ARM64 1\n' if arm64 else '') + production +
                    ('\n#undef SCE_HOST_ARM64\n' if arm64 else '')))
                subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-shared', '-fPIC',
                    '-Wall', '-Wextra', '-Werror', str(cfile), '-o', str(library)],
                    check=True, capture_output=True, timeout=30)
                lib = C.CDLL(str(library))
                lib.dio.argtypes = [C.c_int, C.c_ulong, C.c_void_p]
                lib.probe.argtypes = [C.c_ulong, C.c_ulong, C.c_int, C.c_int,
                                      C.c_int, C.c_long, C.c_ulong, C.c_int]
                lib.dreset()
                try:
                    for kind in (0, 3, 10):
                        allocation = dmem.Allocate(0, 0x30000000, 0x4000, 0, kind, 0)
                        self.assertEqual(lib.dio(0, 0xc0288001, C.byref(allocation)), 0)
                        base = 0x880000000 + kind * 0x10000
                        self.assertEqual(lib.probe(base, 0x4000, 0x33, 1, 10,
                                                   allocation.start, base, 0), 0)
                        self.assertEqual(lib.object_attr(kind), attr if kind == 3 else 0)
                        query_type = dmem.GetType(allocation.start)
                        self.assertEqual(lib.dio(0, 0xc0208004, C.byref(query_type)), 0)
                        self.assertEqual(query_type.type, kind)
                        info = dmem.Info()
                        query = dmem.Query(0, 1, 0, 0, allocation.start, C.addressof(info), 24)
                        self.assertEqual(lib.dio(0, 0x80288012, C.byref(query)), 0)
                        self.assertEqual((info.start, info.end, info.type),
                                         (allocation.start, allocation.start + 0x4000, kind))
                finally:
                    lib.dreset()

    def test_arm64_keyboard_window_cli_accepts_run_and_refuses_missing_window(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'opgpu.ko').write_text('authored arm64 module')
            backend = root / 'opgpu'
            backend.write_text('#!/bin/sh\n')
            backend.chmod(0o755)
            flags = ['--opgpu-draws', '--opgpu-backend', str(backend),
                     '--opgpu-pad-input', 'keyboard']
            args = self.parse(root, flags=[*flags, '--opgpu-window'])
            self.assertEqual(args.opgpu_pad_input, 'keyboard')
            self.assertTrue(args.opgpu_window)
            with contextlib.redirect_stderr(io.StringIO()) as err:
                with self.assertRaises(SystemExit):
                    self.parse(root, flags=flags)
            self.assertIn('--opgpu-pad-input requires --opgpu-window', err.getvalue())

    def test_gpu_opt_in_accepts_supported_subset_and_defaults_to_staged_module(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            module, backend = root / 'opgpu.ko', root / 'opgpu'
            module.write_text('authored arm64 module')
            backend.write_text('#!/bin/sh\n')
            backend.chmod(0o755)
            for mode in ('--opgpu-draws', '--opgpu-no-draw'):
                args = self.parse(root, flags=[mode, '--opgpu-backend', str(backend),
                    '--opgpu-frames', str(root / 'frames'), '--opgpu-frame-interval-ms', '500'])
                self.assertEqual(args.opgpu_module, module)
                self.assertTrue(s24.nodraw_config(args))
                env = s24.vm_environment({}, args)
                self.assertEqual(env['MEM'], '16G')
                self.assertEqual(s24.vm_environment({'MEM': '24G'}, args)['MEM'], '24G')
            args = self.parse(root, flags=['--opgpu-draws', '--opgpu-module', str(module),
                                          '--opgpu-backend', str(backend)])
            self.assertEqual(args.opgpu_module, module)

    def test_arm_gpu_fragment_has_metadata_without_bytes_or_native_x86_observers(self):
        script = syscore_trace.compose(gnm_payload=False, arch='arm64', gpu=True)
        for record in ('gpu-ioctl', 'gpu-submit', 'gpu-flip', 'gpu-phase',
                       'gpu-wire ctx', 'gpu-completion ctx', 'result %d', 'tid %d'):
            self.assertIn(record, script)
        for forbidden in ('uregs[', 'ustack(', 'smap_', 'gpu-ib ',
                          'gc-ib-tail', 'gnm-data', 'pad-ipmi'):
            self.assertNotIn(forbidden, script)
        for forbidden in ('tracemem(', 'copyin(', 'uregs[', 'ustack('):
            self.assertNotIn(forbidden, gpu_ipc_trace.GPU_ARM64)
        self.assertIn(gpu_ipc_trace.GPU_ARM64, script)
        self.assertEqual(syscore_trace.pointer_type_errors(script), [])
        with tempfile.TemporaryDirectory() as tmp:
            syscore_trace.write_fragments(tmp, arch='arm64')
            self.assertEqual(Path(tmp, 'gpu_trace.d').read_text(), gpu_ipc_trace.GPU_ARM64)
            self.assertEqual(Path(tmp, 'pad_trace.d').read_text(), '')
            self.assertEqual(Path(tmp, 'gnm_trace.d').read_text(), '')

    def test_hvf_command_disks_results_and_pl011(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            # This executable only records arguments. Never launch real QEMU.
            mock = out / 'qemu-system-aarch64'
            mock.write_text(f'#!{sys.executable}\nimport json, os, sys\n'
                            'from pathlib import Path\n'
                            'Path(os.environ["QEMU_RECORD"]).write_text(json.dumps(sys.argv[1:]))\n')
            mock.chmod(0o755)
            for name in ('efi-code', 'efi-vars', 'disk.qcow2', 'guest.iso'):
                (out / name).write_text('authored fixture')
            retail = out / 'retail'
            retail.mkdir()
            records = []
            for name in s24.RETAIL_NAMES:
                (retail / (name + '.img')).write_bytes(b'authored')
                records.append(dict(name=name, file=name + '.img', serial='op-' + name, bytes=8))
            (retail / 'manifest.json').write_text(json.dumps(records))
            args = argparse.Namespace(arch='arm64')
            env = s24.vm_environment(dict(os.environ, QEMU=str(mock), A1_ACCEL='hvf',
                CPU='amd64-must-not-leak', SMP='8', RESULTS_CONTROL='/authored/unused', QEMU_VHOST='1',
                IMAGE=str(out / 'disk.qcow2'), RESULTS=str(out / 'results.log'),
                EFI_CODE=str(out / 'efi-code'), EFI_VARS=str(out / 'efi-vars'),
                QEMU_RECORD=str(out / 'qemu.json')), args)
            command = s24.vm_command(args, out / 'guest.iso', s24.retail_drives(retail))
            subprocess.run(command, env=env, check=True, capture_output=True, timeout=5)
            qemu = json.loads((out / 'qemu.json').read_text())
            for option, value in (('-M', 'virt,highmem=on'), ('-accel', 'hvf'),
                                  ('-cpu', 'host'), ('-smp', '8')):
                self.assertEqual(qemu[qemu.index(option) + 1], value)
            self.assertIn('-snapshot', qemu)
            self.assertEqual(qemu.count('-serial'), 1)
            self.assertIn('mon:stdio', qemu)  # PL011 remains the kernel console.
            self.assertIn('virtio-serial-pci,id=resultbus', qemu)
            self.assertIn('virtserialport,bus=resultbus.0,nr=1,chardev=results,name=org.openprospero.results', qemu)
            self.assertIn(f'file,id=results,path={out}/results.log', qemu)
            self.assertIn('virtio-blk-pci,drive=s24config,serial=op-s24-config', qemu)
            for name in s24.RETAIL_NAMES:
                self.assertTrue(any(f'serial=op-{name}' in arg for arg in qemu))
            for forbidden in ('intel-hda', 'hda-output', 'vhost-user', 'EPYC'):
                self.assertNotIn(forbidden, ' '.join(qemu))
            launch = s24.guest_command(args)
            self.assertIn('/dev/ttyV0.1', launch)
            self.assertLess(launch.index('exec 3>'), launch.index('stty -f'))
            self.assertNotIn('/dev/cuau1', launch)
            # nmdm terminal/deci logs are exported over results, as on amd64.
            self.assertIn('cat /var/log/orbis-sony-console.log', GUEST)
            self.assertIn('cat /var/log/orbis-sony-deci.log', GUEST)

    def test_gpu_fd_and_ram_reach_recording_arm64_qemu_through_run_sh(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'iso').mkdir()
            (root / 'iso/opgpu.ko').write_text('authored module')
            qemu = root / 'qemu-system-aarch64'
            qemu.write_text(f'#!{sys.executable}\nimport json, os, sys\n'
                'from pathlib import Path\n'
                'os.fstat(int(os.environ["EXPECTED_FD"]))\n'
                'Path(os.environ["QEMU_RECORD"]).write_text(json.dumps(sys.argv[1:]))\n')
            qemu.chmod(0o755)
            for name in ('efi-code', 'efi-vars', 'disk.qcow2', 'guest.iso'):
                (root / name).write_text('authored fixture')
            args = argparse.Namespace(arch='arm64', opgpu_draws=True)
            process = Mock(); process.poll.return_value = None
            with patch.object(s24.subprocess, 'Popen', return_value=process):
                backend = s24.NoDrawBackend(root, '/authored/opgpu', '32G', capture=False).__enter__()
            try:
                env = s24.vm_environment(dict(os.environ, QEMU=str(qemu), MEM='32G',
                    A1_ACCEL='hvf', IMAGE=str(root / 'disk.qcow2'),
                    EFI_CODE=str(root / 'efi-code'), EFI_VARS=str(root / 'efi-vars'),
                    QEMU_RECORD=str(root / 'qemu.json'), EXPECTED_FD=str(backend.pass_fds[0])), args)
                command = s24.vm_command(args, root / 'guest.iso', extras=backend.args)
                subprocess.run(command, env=env, pass_fds=backend.pass_fds,
                               check=True, capture_output=True, timeout=5)
                launched = json.loads((root / 'qemu.json').read_text())
                self.assertEqual(launched[launched.index('-m') + 1], '32G')
                self.assertTrue(any('size=34359738368,' in arg for arg in launched))
                self.assertTrue(any(f'fd={backend.pass_fds[0]}' in arg for arg in launched))
            finally:
                backend.__exit__()
            self.assertFalse((root / 'opgpu-ram').exists())

    def test_gpu_run_records_arm64_launch_and_cleans_startup_failures(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'image').mkdir()
            (root / 'image/openprospero.qcow2').touch()
            module, executable, qemu = (root / name for name in ('opgpu.ko', 'opgpu', 'qemu'))
            module.write_text('authored arm64 module')
            for path in (executable, qemu):
                path.write_text('#!/bin/sh\n'); path.chmod(0o755)
            for mode, memory, failure in (('draws', '32G', None), ('no-draw', '32768', None),
                    ('draws', '32G', 'backend'), ('draws', '32G', 'qemu'),
                    ('draws', '32G', 'guest'), ('draws', '32G', 'observation')):
                with self.subTest(mode=mode, failure=failure):
                    args = self.parse(root, flags=['--opgpu-' + mode, '--opgpu-backend', str(executable),
                        '--opgpu-frames', str(root / 'frames'), '--opgpu-frame-interval-ms', '500',
                        '--opgpu-window', '--opgpu-pad-input', 'keyboard'])
                    c = Mock(); c.expect.return_value = re.search(rb'(0)', b'0'); c.elapsed.return_value = 1
                    if failure == 'guest':
                        c.expect.side_effect = EOFError('authored startup failure')
                    ch = Mock(); ch.buf = b'=== teardown ===\nteardown-left=0\nteardown-status=0\n=== end ===\n'
                    process = Mock(); process.poll.return_value = 2 if failure == 'backend' else None
                    if failure == 'observation':
                        process.poll.side_effect = [None, 2, 2]
                    def console_start(*argv, **kwargs):
                        self.assertEqual(len(kwargs['pass_fds']), 1)
                        os.fstat(kwargs['pass_fds'][0])
                        if s24.NoDrawBackend.ram_mode() == 'file':
                            self.assertEqual((root / 'runs/authored/opgpu-ram').stat().st_size, 32 * 1024**3)
                        else:
                            self.assertFalse((root / 'runs/authored/opgpu-ram').exists())
                            self.assertIn(f'memory-backend-shm,id=opgpu_ram,size={32 * 1024**3},share=on,prealloc=off',
                                          argv[0])
                        self.assertEqual(kwargs['env']['MEM'], memory)
                        if failure == 'qemu':
                            raise OSError('authored QEMU exec failure')
                        return c
                    with patch.object(s24, 'wait_free'), patch.object(s24, 'recover_known_dev_lock'), \
                            patch.object(s24, 'make_guest_iso'), patch.object(s24, 'retail_drives', return_value=[]), \
                            patch.object(s24, 'Console', side_effect=console_start) as console, \
                            patch.object(s24, 'Channel', return_value=ch), \
                            patch.object(s24.subprocess, 'Popen', return_value=process) as popen, \
                            patch.object(s24.sys, 'platform', 'darwin'), patch.dict(os.environ,
                                MEM=memory, QEMU=str(qemu), A1_ACCEL='hvf'), \
                            patch.object(s24.gpu_capture, 'write_artifacts') as captures, \
                            contextlib.redirect_stdout(io.StringIO()):
                        if failure in ('backend', 'qemu'):
                            with self.assertRaises((OSError, RuntimeError)):
                                s24.run(args)
                        else:
                            self.assertEqual(s24.run(args), 1 if failure else 0)
                        captures.assert_not_called()
                    run = root / 'runs/authored'
                    self.assertFalse((run / 'opgpu-ram').exists())
                    process.wait.assert_called_once()
                    self.assertNotIn('--capture', popen.call_args.args[0])
                    self.assertIn('--frames', popen.call_args.args[0])
                    backend_command = popen.call_args.args[0]
                    self.assertIn('--window', backend_command)
                    self.assertEqual(backend_command[backend_command.index('--pad-input') + 1], 'keyboard')
                    self.assertEqual(len(popen.call_args.kwargs['pass_fds']), 1)
                    self.assertIn('SKIP gpu-byte-captures:', (run / 'skips.txt').read_text())
                    self.assertNotIn('SKIP gpu-captures:', (run / 'skips.txt').read_text())
                    if failure != 'backend':
                        record = json.loads((run / 'opgpu-launch.json').read_text())
                        self.assertEqual(record['arch'], 'arm64')
                        self.assertEqual(record['qemu'], str(qemu.resolve()))
                        self.assertEqual(record['memory'], memory)
                        self.assertEqual(record['QEMU_VHOST'], '0')
                        for name in ('pad_trace.d', 'gnm_trace.d'):
                            self.assertEqual((run / 'iso' / name).read_text(), '')

    def test_guest_translation_branch_and_failure_stop(self):
        block = GUEST.split('# Begin architecture setup.', 1)[1].split('\n', 1)[1].split('# End architecture setup.', 1)[0]
        with tempfile.TemporaryDirectory() as tmp:
            runtime = Path(tmp, 'orbis-xlate')
            runtime.touch()
            runtime.chmod(0o755)
            block = block.replace('/root/orbis/orbis-xlate', shlex.quote(str(runtime)))
            for arch, fail, flags, dev in (('aarch64', '', '0', '0'), ('amd64', '', '0', '0'),
                    ('aarch64', 'exec_translate_all', '0', '0'), ('aarch64', '', '0x120000', '0'),
                    ('aarch64', 'start_flags', '0x120000', '0'),
                    ('aarch64', '', '0x160000', '1'), ('aarch64', 'exec_translate_all', '0', '1')):
                setup = '''OPGPU_NO_DRAW=0 AUDIO=0 NP_SNAPSHOT=0 PAD_NATIVE_TRACE=0
PAD_SCRIPT=1 DEV=$DEV_MODE
sysctl() {
    if [ "$1" = -n ]; then echo "$ARCH"; return; fi
    echo "$*" >&2
    case "$*" in *"$FAIL"*) [ -z "$FAIL" ] || return 1;; esac
}
'''
                result = subprocess.run(['sh', '-u'], input=setup + block + '\necho SONY-LAUNCH\n',
                    env=dict(os.environ, ARCH=arch, FAIL=fail, XLATE_START_FLAGS=flags,
                             DEV_MODE=dev), text=True, capture_output=True, timeout=5)
                if fail:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertNotIn('SONY-LAUNCH', result.stdout)
                else:
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertIn('SONY-LAUNCH', result.stdout)
                if arch == 'aarch64':
                    settings = ['translator=', 'guest_signals=1', f'start_flags={flags}']
                    if fail != 'start_flags':
                        settings.append('exec_translate_all=1')
                    for setting in settings:
                        self.assertIn('debug.sce_xlate.' + setting, result.stderr)
                    if not fail:
                        self.assertIn('SKIP x86-core-lldb:', result.stdout)
                        self.assertIn('debug.sce_xlate.exec_manifest= debug.sce_xlate.match=', result.stderr)
                else:
                    self.assertEqual(result.stderr, '')
                    self.assertNotIn('SKIP', result.stdout)
        self.assertLess(GUEST.index('# Begin architecture setup.'), GUEST.index('for pre in $PRE; do'))
        self.assertLess(GUEST.index('# Begin architecture setup.'), GUEST.index('jexec -d $W sony $PROG'))

    def test_arm_pad_trace_requires_each_probe_and_compiles_final_composition(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            syscore_trace.write_fragments(root, arch='arm64')
            (root / 'arm64-trace.d').write_text(syscore_trace.arm64_base())
            (root / 'pad-script-trace.d').write_text(pad_script.trace_script())
            start = GUEST.index("cat > $R/trace.d <<'EOF'\n")
            block = GUEST[start:GUEST.index('# $1 is the CPU count', start)]
            block = re.sub(r'/mnt/([\w-]+\.d)', lambda m: shlex.quote(str(root / m[1])), block)
            setup = '''S24_ARCH=aarch64 PAD_SCRIPT=1 OPGPU_NO_DRAW=0 GNM_PAYLOAD=0 ncpu=8 JID=42
dtrace() {
    if [ "$1" = -e ]; then
        cp -f "$R/trace.d" "$R/compiled.d"
        [ "$FAIL" != compile ]; return
    fi
    [ "$1" = -l ] || return 9
    [ "$3" != "$FAIL" ] || return 0
    echo '1 fixture probe present entry'
}
'''
            for fail in ('none', 'compile', 'fbt:orbis:sce_hid_pad_set:entry',
                         'fbt:orbis:sce_hid_pad_set:return'):
                (root / 'compiled.d').unlink(missing_ok=True)
                result = subprocess.run(['sh', '-u'], input=setup + block + '\necho SONY-LAUNCH\n',
                    env=dict(os.environ, R=tmp, FAIL=fail), text=True, capture_output=True, timeout=5)
                self.assertEqual(result.returncode == 0, fail == 'none', result.stdout + result.stderr)
                self.assertEqual('SONY-LAUNCH' in result.stdout, fail == 'none')
                if fail.startswith('fbt:'):
                    self.assertIn('required S24 producer probe missing: ' + fail, result.stdout)
                    self.assertFalse((root / 'compiled.d').exists())
                else:
                    script = (root / 'compiled.d').read_text()
                    self.assertIn(pad_script.trace_script(), script)
                    for forbidden in ('uregs[', 'ustack(', 'smap_', 'pad-ipmi'):
                        self.assertNotIn(forbidden, script)
                    self.assertEqual(syscore_trace.pointer_type_errors(script), [])
                    self.assertIn('self->s24_pad_attached = arg1', script)
                    self.assertIn('self->s24_pad_buttons = (uint32_t)arg2', script)
                    self.assertIn('self->s24_pad_buttons, (int)arg1', script)
        for gpu in (False, True):
            self.assertIn(pad_script.trace_script(),
                          syscore_trace.compose(False, pad=True, arch='arm64', gpu=gpu))

    def test_pad_module_binds_exact_jail_and_stops_on_load_or_binding_failure(self):
        start = GUEST.index('if [ "$PAD_SCRIPT" = 1 ]; then', GUEST.index('pad_cleanup()'))
        block = GUEST[start:GUEST.index('if [ "$PAD_NATIVE_TRACE"', start)]
        setup = '''PAD_SCRIPT=1 PAD_LOADED=0 JID=42
lnc_cleanup() { :; }
observer_cleanup() { :; }
pad_native_cleanup() { :; }
pad_cleanup() { :; }
kldload() { echo "load $*"; [ "$FAIL" != load ]; }
sysctl() { echo "$BOUND:0:00000000:1000"; }
'''
        for fail, bound in (('none', '42'), ('none', '43'), ('load', '42')):
            result = subprocess.run(['sh', '-u'], input=setup + block + '\necho SONY-LAUNCH\n',
                env=dict(os.environ, FAIL=fail, BOUND=bound), text=True, capture_output=True, timeout=5)
            self.assertEqual(result.returncode == 0, fail == 'none' and bound == '42')
            self.assertEqual('SONY-LAUNCH' in result.stdout, result.returncode == 0)
            self.assertIn('load /mnt/s24_pad_test.ko', result.stdout)

    def test_arm_observer_reuses_shared_events_without_native_x86_assumptions(self):
        trace = syscore_trace.arm64_base()
        for forbidden in ('uregs[', 'ustack(', 'smap_', 'gpu-ib'):
            self.assertNotIn(forbidden, trace)
        for shared in ('proc:::exec-success', 'sce:::mdbg-out-text', 'sce:::dynlib-map',
                       'syscall:orbis::entry', 'syscall:orbis::return', 'xi-refused'):
            self.assertIn(shared, trace)
        self.assertEqual(syscore_trace.pointer_type_errors(trace), [])
        self.assertEqual(syscore_trace.compose(gnm_payload=False, arch='arm64'),
                         trace + evf_trace.script())
        for name in ('umtx', 'budget_getid', 'sem'):
            self.assertIn(f'self->{name} = 1;', trace)
        self.assertIn('curthread->td_sa.args[0]', trace)

    def test_arm_observer_printf_arguments_match_formats(self):
        """Guest DTrace compiles only on the VM; catch format/argument drift here."""
        script = syscore_trace.compose(False, arch='arm64', gpu=True)
        self.assertIn('$1', script)
        self.assertIn('$2', script)  # the guest passes CPU count and jail ID
        checked = 0
        for match in re.finditer(r'\bprintf\(', script):
            depth, k, quoted = 1, match.end(), False
            while depth:
                c = script[k]
                if quoted:
                    if c == '\\':
                        k += 1
                    elif c == '"':
                        quoted = False
                elif c == '"':
                    quoted = True
                elif c in '([':
                    depth += 1
                elif c in ')]':
                    depth -= 1
                k += 1
            body = script[match.end():k - 1]
            fmt = re.match(r'\s*"((?:[^"\\]|\\.)*)"', body)
            if not fmt:
                continue
            specs = len(re.findall(r'%(?!%)[-+ #0-9.]*[a-zA-Z@]+', fmt.group(1)))
            depth = commas = 0
            for c in body[fmt.end():]:
                depth += c in '(['
                depth -= c in ')]'
                commas += c == ',' and depth == 0
            line = script[:match.start()].count('\n') + 1
            self.assertEqual(specs, commas, f'trace.d line {line}: {fmt.group(1)[:60]}')
            checked += 1
        self.assertGreater(checked, 20)

    def test_run_stages_arm_observer_attaches_retail_in_both_modes_and_skips_captures(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            image = root / 'disk.qcow2'
            image.touch()
            firmware = root / 'firmware'
            firmware.mkdir()
            for name in ('mini-syscore.elf', 'SceSysAvControl.elf'):
                (firmware / name).write_text('authored launch fixture')
            module = root / 's24_pad_test.ko'
            module.write_text('authored arm64 producer')
            for mode, pad_mode in (('direct', None), ('mini', 'timed'), ('mini', 'login')):
                pad_flags = [] if pad_mode is None else ['--pad-module', str(module)]
                if pad_mode == 'timed':
                    pad_flags += ['--pad-script', '1:attach,2:press:ps,3:release:ps',
                                  '--pad-script-scale', '2']
                elif pad_mode == 'login':
                    pad_flags += ['--pad-login']
                args = self.parse(root, flags=['--image', str(image), '--firmware', str(firmware),
                    '--launch', mode, '--wait', '180', '--xlate-start-flags', '0x160000', *pad_flags])
                steps = s24.pad_config(args)
                journal = 'pad-start uptime_ms 1000\n'
                for step in steps:
                    ms = step['scheduled_ms']
                    journal += (f"pad-step {step['index']} scheduled_ms {ms} actual_ms {ms} "
                                f"uptime_ms {1000 + ms} attached {int(step['attached'])} "
                                f"buttons {step['buttons']:08x} rc 0\n")
                transcript = ('=== teardown ===\nteardown-left=0\nteardown-status=0\n'
                    '=== pad-script ===\n' + journal +
                    'pad-script-complete\npad-script-worker-rc=0\n=== trace ===\n=== end ===\n').encode()
                with patch.object(s24, 'wait_free'), patch.object(s24, 'recover_known_dev_lock'), \
                        patch.object(s24, 'make_guest_iso'), patch.object(s24, 'Console') as console, \
                        patch.object(s24, 'Channel') as channel, patch.object(s24, 'retail_drives',
                        return_value=['-drive', 'authored-retail']) as retail, patch.object(
                        s24.gpu_capture, 'write_artifacts') as captures, \
                        contextlib.redirect_stdout(io.StringIO()):
                    channel.return_value.buf = transcript
                    console.return_value.expect.return_value = re.search(rb'(0)', b'0')
                    self.assertEqual(s24.run(args), 0)
                    retail.assert_called_once()
                    captures.assert_not_called()
                    self.assertEqual(console.call_args.args[0][1:3], ['--arch', 'arm64'])
                    self.assertIn('authored-retail', console.call_args.args[0])
                    self.assertEqual(console.call_args.kwargs['env']['PERSIST'], '0')
                    self.assertTrue(all(call.args[1] <= 840 for call in
                                        console.return_value.expect.call_args_list))
                    console.return_value.wait_exit.assert_called_once()
                run = root / 'runs/authored'
                self.assertIn(f'LAUNCH={mode}', (run / 'iso/s24.conf').read_text())
                self.assertIn('XLATE_START_FLAGS=1441792', (run / 'iso/s24.conf').read_text())
                self.assertIn('GNM_PAYLOAD=0', (run / 'iso/s24.conf').read_text())
                self.assertIn('xi-refused', (run / 'iso/arm64-trace.d').read_text())
                self.assertIn('SKIP gpu-captures:', (run / 'skips.txt').read_text())
                if pad_mode:
                    self.assertEqual((run / 'iso/s24_pad_test.ko').read_bytes(), module.read_bytes())
                    self.assertEqual(json.loads((run / 'pad-script-plan.json').read_text()), steps)
                    self.assertEqual((run / 'iso/pad-script.sh').read_text(), pad_script.guest_script(steps))
                    self.assertIn(pad_script.trace_script(), (run / 'iso/pad-script-trace.d').read_text())
                    self.assertIn('PAD_SCRIPT=1', (run / 'iso/s24.conf').read_text())
                    summary = json.loads((run / 'pad-ipmi-summary.json').read_text())['script']
                    self.assertTrue(summary['complete'])
                    self.assertEqual(summary['mode'], pad_mode)
                    if pad_mode == 'login':
                        self.assertIn('PAD_LOGIN_BUDGET=180', (run / 'iso/s24.conf').read_text())

    def test_shared_a1_build_recipe_selects_world_and_keeps_objects_private(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, out, freebsd, obj = (root / name for name in ('source', 'out', 'freebsd', 'obj'))
            out.mkdir()
            # Command doubles only; neither script compiles or links anything.
            for name in ('tools/build/build.sh', 'runtime/orbis-xlate/build.sh'):
                script = source / name
                script.parent.mkdir(parents=True)
                script.write_text('#!/bin/sh\n[ -z "${MEM:-}" ] || exit 9\n'
                                  '[ "$LOCAL_MODULES" = "orbis systrace_orbis opgpu s24_pad_test" ] || exit 10\n'
                                  'printf "%s\\n" "$*" >> "$BUILD_RECORD"\n'
                                  'printf "%s\\n" "$CARGO_TARGET_DIR" >> "$BUILD_RECORD"\n')
                script.chmod(0o755)
            for name in ('opgpu', 's24_pad_test'):
                module = Path(str(obj) + str(freebsd)) / (
                    'arm64.aarch64/sys/OPENPROSPERO_ARM64/modules' + str(source) +
                    f'/kernel/sys/modules/{name}/{name}.ko')
                module.parent.mkdir(parents=True)
                module.write_text(f'authored arm64 {name} module')
            env = dict(os.environ, FREEBSD_SRC=str(freebsd), MAKEOBJDIRPREFIX=str(obj), MEM='8G',
                       BUILD_RECORD=str(root / 'calls'))
            for warm in (False, True):
                if warm:
                    legacy = Path(str(obj) + str(freebsd)) / 'arm64.aarch64/tmp/legacy/usr'
                    (legacy / 'bin').mkdir(parents=True)
                    (legacy / 'include').mkdir()
                (root / 'calls').write_text('')
                subprocess.run(['sh', str(ROOT / 'tools/s32/arm64-build.sh'), str(source), str(out)],
                               env=env, check=True, capture_output=True, timeout=5)
                for name in ('opgpu', 's24_pad_test'):
                    self.assertEqual((out / f'{name}.ko').read_text(), f'authored arm64 {name} module')
                calls = (root / 'calls').read_text().splitlines()
                self.assertEqual(calls, ['--arch arm64 ' + ('kernel' if warm else 'all'),
                                        str(out / 'cargo-target'),
                                        f'--arch arm64 --out {out}/orbis-xlate',
                                        str(out / 'cargo-target')])

    def test_image_uses_a1_snapshot_builds_and_stages_arm_runtime(self):
        # All outputs and firmware are authored text. subprocess never executes.
        sys.path.insert(0, str(ROOT / 'tools/s32'))
        a1 = importlib.import_module('a1_hvf')
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            fw = out / 'firmware'
            for sub in ('system', 'system_ex', 'preinst'):
                (fw / sub).mkdir(parents=True)
                (fw / sub / 'authored').write_text('authored firmware stand-in')
            for name in ('mini-syscore.elf', 'SceSysAvControl.elf'):
                (fw / name).write_text('authored program stand-in')
            def snapshot(source, dest):
                dest.mkdir()
                (dest / '.op-source-commit').write_text('authored-source\n')
            def command(argv, **kwargs):
                self.assertNotIn('MEM', kwargs['env'])
                self.assertEqual(kwargs['env']['LOCAL_MODULES'], 'orbis systrace_orbis opgpu s24_pad_test')
                if argv[0] == 'sh':
                    self.assertEqual(argv[1:], [str(out / 'source/tools/s32/arm64-build.sh'),
                                               str(out / 'source'), str(out)])
                    (out / 'orbis-xlate').write_text('authored arm64 runtime')
                    for name in ('opgpu', 's24_pad_test'):
                        (out / f'{name}.ko').write_text('authored uninstalled module')
                elif '--vmlib-only' in argv:
                    (out / 'vmlib/extra/usr/lib').mkdir(parents=True)
                else:
                    self.assertEqual(argv[-3:], ['--arch', 'arm64', str(out / 'image')])
                    for name in ('opgpu', 's24_pad_test'):
                        staged = out / f'image/stage/boot/kernel/{name}.ko'
                        staged.parent.mkdir(parents=True, exist_ok=True)
                        staged.write_text(f'authored installed arm64 {name} module')
                return subprocess.CompletedProcess(argv, 0)
            with patch.object(a1, 'snapshot', side_effect=snapshot) as snap, patch.object(
                    s24, 'Lock'), patch.object(s24, 'REPO', str(out / 'input')), \
                    patch.object(s24.subprocess, 'run', side_effect=command), \
                    contextlib.redirect_stdout(io.StringIO()):
                s24.image(argparse.Namespace(out=str(out), firmware=str(fw), arch='arm64', size='8g'))
            snap.assert_called_once_with(out / 'input', out / 'source')
            self.assertEqual((out / 'extra/root/orbis/orbis-xlate').read_text(), 'authored arm64 runtime')
            self.assertTrue(os.access(out / 'extra/root/orbis/orbis-xlate', os.X_OK))
            for name in ('opgpu', 's24_pad_test'):
                self.assertEqual((out / f'{name}.ko').read_text(), f'authored installed arm64 {name} module')
            self.assertEqual((out / 'image/arch.txt').read_text(), 'arm64\n')
            self.assertEqual((out / 'image/source.txt').read_text(), 'authored-source\n')


if __name__ == '__main__':
    unittest.main()
