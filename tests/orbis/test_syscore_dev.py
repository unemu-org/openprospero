"""Light host-only persistent S24 lifecycle tests; never start QEMU or firmware."""
import argparse
import base64
from contextlib import contextmanager
import gzip
import io
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import tempfile
import time
import unittest
from unittest.mock import MagicMock, patch

import syscore_dev as dev
import syscore_explore as harness
import pad_script
from test_syscore_storage import package
from smoke import Channel


def observer_reply(replies):
    """Mock the shell transport while preserving its streamed line callback."""
    pending = iter(replies) if not callable(replies) else None
    def reply(directory, command, **kwargs):
        output = replies(directory, command, **kwargs) if pending is None else next(pending)
        if 'on_line' in kwargs:
            for line in output.encode().splitlines():
                kwargs['on_line'](line)
            return ''
        return output
    return reply


class DevHost(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        obj = self.root / 'obj'
        obj.mkdir()
        for name, value in (('OBJ', str(obj)), ('LOCK', str(obj / 'image.lock')),
                            ('PRIVATE_LOCK', False)):
            replacement = patch.object(harness, name, value)
            replacement.start()
            self.addCleanup(replacement.stop)
        replacement = patch.object(harness, 'lstart', return_value='start')
        replacement.start()
        self.addCleanup(replacement.stop)
        self.directory = self.root / 'dev'
        self.directory.mkdir()
        self.app = package(self.root / 'build/pkg-stage', 'TMPS10071')
        (self.app / 'eboot.bin').chmod(0o755)
        self.kick = self.root / 'eboot.bin'
        self.kick.write_bytes(bytes.fromhex('4f153d1d') +
                              b'authored dev stop complete\0sceLncUtilForceKillApp\0dev stop state retry\0'
                              b'dev fallback probe v1\0dev wait-absent complete\0')
        self.state = dict(version=2, owner='10 start', qemu_owner='20 start', phase='ready',
                          run_dir=str(self.root / 'runs/dev1'), apps={'TMPS10071': str(self.app)})
        (self.directory / 'state.json').write_text(json.dumps(self.state))
        self.args = argparse.Namespace(out=str(self.root), app_dir=self.app)

    def arm64_up_args(self, flags=()):
        argv = ['syscore', '--out', str(self.root), 'dev', 'up', '--arch', 'arm64',
                '--label', 'arm-dev', '--launch', 'mini', '--share-app', str(self.app),
                '--lnc-kick', str(self.kick), *flags]
        with patch.object(harness.sys, 'argv', argv), patch.dict(os.environ, A1_ACCEL='hvf'), \
                patch.object(dev, 'main', return_value=0) as main:
            self.assertEqual(harness.main(), 0)
        return main.call_args.args[0]

    def test_arm64_dev_keyboard_window_and_pad_login_options(self):
        module, backend = self.root / 'opgpu.ko', self.root / 'opgpu'
        module.write_text('authored arm64 module')
        backend.write_text('#!/bin/sh\n')
        backend.chmod(0o755)
        pad = self.root / 's24_pad_test.ko'
        pad.write_text('authored arm64 pad module')
        flags = ['--opgpu-draws', '--opgpu-backend', str(backend),
                 '--opgpu-pad-input', 'keyboard', '--pad-module', str(pad), '--pad-login']
        args = self.arm64_up_args([*flags, '--opgpu-window'])
        self.assertTrue(args.opgpu_window)
        self.assertEqual(args.opgpu_pad_input, 'keyboard')
        self.assertTrue(args.pad_login)
        self.assertTrue(harness.nodraw_config(args))
        with patch('sys.stderr', new_callable=io.StringIO) as err:
            with self.assertRaises(SystemExit):
                self.arm64_up_args(flags)
        self.assertIn('--opgpu-pad-input requires --opgpu-window', err.getvalue())

    def test_arm64_dev_reuses_run_gpu_pad_and_startup_settings(self):
        module, backend = self.root / 'opgpu.ko', self.root / 'opgpu'
        module.write_text('authored arm64 module')
        backend.write_text('#!/bin/sh\n')
        backend.chmod(0o755)
        pad = self.root / 's24_pad_test.ko'
        pad.write_text('authored arm64 pad module')
        a = self.arm64_up_args(['--opgpu-draws', '--opgpu-backend', str(backend),
            '--pad-module', str(pad), '--pad-login', '--wait', '1800',
            '--xlate-start-flags', '0x160000'])
        self.assertEqual(a.opgpu_module, module)
        self.assertEqual(a.xlate_start_flags, 0x160000)
        run = argparse.Namespace(**(vars(a) | dict(cmd='run', dev_cmd=None)))
        self.assertEqual(harness.pad_config(a), harness.pad_config(run))
        self.assertEqual(harness.pad_config(a)[0]['heartbeat_lost_ms'], 120000)
        self.assertEqual(harness.vm_environment({}, a), harness.vm_environment({}, run))
        self.assertEqual(harness.vm_environment({}, a)['MEM'], '32G')
        self.assertEqual(harness.startup_timeout(a), 2280)
        self.assertEqual(harness.startup_timeout(a), harness.startup_timeout(run))
        a.wait = 60
        self.assertEqual(harness.startup_timeout(a), 840)
        with patch.dict(os.environ, A1_ACCEL='tcg'):
            with self.assertRaisesRegex(ValueError, 'arm64-hvf-required'):
                dev.validate_up(a, harness)

    def test_arm64_dev_named_refusals_precede_app_inspection(self):
        for flags, reason in (
                (['--module', '/authored/orbis.ko'], 'arm64-module-overlay'),
                (['--audio', 'wav'], 'arm64-audio'),
                (['--np-snapshot'], 'x86-core-lldb'),
                (['--pad-native-trace'], 'arm64-pid-probes'),
                (['--opgpu-capture-after-submit', '0'], 'arm64-gpu-byte-captures'),
                (['--opgpu-capture-window-bytes', '0'], 'arm64-gpu-byte-captures'),
                (['--opgpu-capture-window', '1:2'], 'arm64-gpu-byte-captures'),
                (['--opgpu-capture-draw-class', 'textures'], 'arm64-gpu-byte-captures'),
                (['--opgpu-capture-admission-tails'], 'arm64-gpu-byte-captures')):
            with self.subTest(flags=flags), patch.object(dev, 'shared_apps') as apps, \
                    patch('sys.stderr', new_callable=io.StringIO) as err:
                with self.assertRaises(SystemExit):
                    self.arm64_up_args(flags)
                self.assertIn(reason, err.getvalue())
                apps.assert_not_called()

    def test_arm64_reload_refuses_explicit_arch_and_remembered_session_before_down(self):
        self.args.module = self.kick
        dev.update_state(self.directory, arch='arm64')
        for arch in ('arm64', 'amd64'):
            self.args.arch = arch
            with self.subTest(arch=arch), patch.object(harness, 'owner_alive', return_value=True), \
                    patch.object(dev, '_down') as down, patch.object(dev.subprocess, 'run') as boot:
                with self.assertRaisesRegex(ValueError, 'arm64-reload-kernel'):
                    dev.reload_kernel(self.args, harness)
                down.assert_not_called()
                boot.assert_not_called()
        self.assertEqual(json.loads((self.directory / 'state.json').read_text())['phase'], 'ready')

    def test_arm64_9p_and_bidirectional_results_reach_recording_qemu(self):
        # Only this authored argv recorder executes, never a QEMU binary.
        stub = self.root / 'qemu-stub'
        stub.write_text(f'#!{harness.sys.executable}\nimport json,sys\nprint(json.dumps(sys.argv[1:]))\n')
        stub.chmod(0o755)
        for name in ('efi-code', 'efi-vars', 'image.qcow2'):
            (self.root / name).write_text('authored fixture')
        for memory in (None, '12G'):
            a = argparse.Namespace(arch='arm64', opgpu_draws=True)
            env = dict(os.environ, QEMU=str(stub), A1_ACCEL='hvf', ACCEL='tcg',
                IMAGE=str(self.root / 'image.qcow2'), RESULTS=str(self.root / 'results.log'),
                EFI_CODE=str(self.root / 'efi-code'), EFI_VARS=str(self.root / 'efi-vars'))
            env.pop('MEM', None)
            if memory:
                env['MEM'] = memory
            env = harness.vm_environment(env, a)
            env['RESULTS_CONTROL'] = str(self.directory / 'control.sock')
            command = harness.vm_command(a, self.root / 'guest.iso',
                extras=dev.qemu_args(self.directory, self.state['apps']))
            result = subprocess.run(command, env=env, check=True, capture_output=True, text=True, timeout=5)
            argv = json.loads(result.stdout)
            for option, value in (('-M', 'virt,highmem=on'), ('-accel', 'hvf'),
                                  ('-cpu', 'host'), ('-m', memory or '32G'), ('-smp', env.get('SMP', '8'))):
                self.assertEqual(argv[argv.index(option) + 1], value)
            self.assertEqual(argv.count('-serial'), 1)
            self.assertIn('mon:stdio', argv)
            self.assertIn('virtio-serial-pci,id=resultbus', argv)
            self.assertIn('virtserialport,bus=resultbus.0,nr=1,chardev=results,name=org.openprospero.results', argv)
            # QEMU drops virtio serial output while no client is connected: the results
            # stream stays a file on port 1 and the command shell gets its own port 2.
            self.assertIn(f'file,id=results,path={self.root}/results.log', argv)
            self.assertIn(f'socket,id=control,path={self.directory}/control.sock,server=on,wait=off,'
                          f'logfile={self.directory}/control.log,logappend=on', argv)
            self.assertIn('virtserialport,bus=resultbus.0,nr=2,chardev=control,name=org.openprospero.control', argv)
            self.assertFalse(any(arg.startswith('socket,id=results') for arg in argv))
            self.assertIn(f'local,id=devTMPS10071,path={self.app},security_model=none,readonly=on', argv)
            self.assertIn('virtio-9p-pci,fsdev=devTMPS10071,mount_tag=devTMPS10071', argv)
            self.assertNotIn('intel-hda', ' '.join(argv))

    def test_arm64_command_shell_selects_control_port_and_closes_extra_descriptor(self):
        guest = Path(harness.HERE, 'syscore_dev_guest.sh').read_text()
        serve = guest.split('serve() {', 1)[1].split('\n}\n', 1)[0]
        bin_dir = self.root / 'bin'
        bin_dir.mkdir()
        stub = bin_dir / 'sh'
        stub.write_text(f'#!{harness.sys.executable}\nimport os\n'
            'try: os.fstat(3)\nexcept OSError: print("fd3-closed", flush=True)\n'
            'else: raise SystemExit("fd3 leaked")\n')
        stub.chmod(0o755)
        for arch, device in (('aarch64', '/dev/ttyV0.2'), ('amd64', '/dev/cuau1')):
            port = self.root / 'authored-port'
            port.write_text('')
            block = serve.replace(device, shlex.quote(str(port)))
            script = f'audio_snapshot() {{ :; }}; sysctl() {{ echo {arch}; }}; stty() {{ :; }};\n' + block
            subprocess.run(['/bin/sh', '-eu', '-c', script], check=True, capture_output=True, timeout=5,
                env=dict(os.environ, PATH=str(bin_dir) + os.pathsep + os.environ['PATH']))
            self.assertEqual(port.read_text(), 'fd3-closed\n')

    def test_arm64_dev_run_stages_shared_guest_and_survives_startup_deadline(self):
        firmware = self.root / 'firmware'
        firmware.mkdir()
        for name in ('mini-syscore.elf', 'SceSysAvControl.elf'):
            (firmware / name).write_text('authored firmware fixture')
        image = self.root / 'image.qcow2'
        image.touch()
        a = self.arm64_up_args(['--image', str(image), '--firmware', str(firmware),
                                '--wait', '900', '--xlate-start-flags', '0x160000'])
        a.dev_worker, a.dev_directory = True, str(self.directory)
        transcript = b'=== teardown ===\nteardown-left=0\nteardown-status=0\n=== trace ===\n=== end ===\n'
        for ready in (True, False):
            with self.subTest(ready=ready), patch.dict(os.environ, A1_ACCEL='hvf'), \
                    patch.object(harness, 'Console') as create, patch.object(harness, 'Channel') as channel, \
                    patch.object(harness, 'make_guest_iso'), patch.object(harness, 'retail_drives',
                        return_value=['-drive', 'authored-retail']) as retail, \
                    patch.object(dev, 'wait_for_exit') as wait, \
                    patch.object(dev, 'wait_ready', return_value=ready) as readiness, \
                    patch.object(harness.time, 'monotonic', return_value=0) as clock:
                if ready:
                    wait.side_effect = lambda *args, **kwargs: setattr(clock, 'return_value', 7200)
                c = create.return_value
                c.p.pid = 20
                c.expect.return_value = re.search(rb'(0)', b'0')
                channel.return_value.buf = transcript
                channel.return_value.pos = 0
                self.assertEqual(harness.run(a), 0 if ready else 1)
                retail.assert_called_once()
                command = create.call_args.args[0]
                self.assertEqual(command[1:3], ['--arch', 'arm64'])
                self.assertIn('authored-retail', command)
                self.assertIn('virtio-9p-pci,fsdev=devTMPS10071,mount_tag=devTMPS10071', command)
                env = create.call_args.kwargs['env']
                self.assertEqual(env['RESULTS_CONTROL'], str(self.directory / 'control.sock'))
                self.assertEqual((env['ACCEL'], env['CPU'], env['PERSIST']), ('hvf', 'host', '0'))
                c.send.assert_any_call(harness.guest_command(a), timeout=60)
                self.assertIn('sh /mnt/guest.sh >&3 2>&1 3>&-', harness.guest_command(a))
                c.expect.assert_any_call(r'login: ', 300)
                self.assertEqual(readiness.call_args.args[-1], 1200)
                self.assertEqual(wait.call_args.kwargs['timeout'], None if ready else 30)
                # End markers/shutdown get their full budget after hours of use.
                channel.return_value.expect.assert_called_once_with('=== end ===', 5)
                c.wait_exit.assert_called_once()
        iso = self.root / 'runs/arm-dev/iso'
        config = (iso / 's24.conf').read_text()
        for setting in ('DEV=1', 'XLATE_START_FLAGS=1441792', 'GNM_PAYLOAD=0'):
            self.assertIn(setting, config)
        self.assertEqual((iso / 'guest.sh').read_text(), Path(harness.HERE, 'syscore_guest.sh').read_text())
        self.assertEqual((iso / 'dev-guest.sh').read_text(), Path(harness.HERE, 'syscore_dev_guest.sh').read_text())
        self.assertIn('xi-refused', (iso / 'arm64-trace.d').read_text())

    def test_arm64_deploy_keeps_native_prison0_command_and_translated_jexec(self):
        dev.update_state(self.directory, arch='arm64')
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', return_value='deployed\n') as shell:
            self.assertEqual(dev.deploy(self.args, harness), 0)
        self.assertRegex(shell.call_args.args[1],
                         r'^sh /mnt/dev-guest.sh deploy-launch TMPS10071 deploy-[a-z0-9-]+$')
        guest = Path(harness.HERE, 'syscore_guest.sh').read_text()
        dev_guest = Path(harness.HERE, 'syscore_dev_guest.sh').read_text()
        self.assertLess(guest.index('debug.sce_xlate.exec_translate_all=1'),
                        guest.index('sh /mnt/dev-guest.sh serve'))
        self.assertLess(guest.index('kldload -n virtio_p9fs'), guest.index('jexec -d $W sony $PROG'))
        self.assertIn('step "$1" jexec -d /lnc_kick sony /lnc_kick/eboot.bin', dev_guest)
        self.assertIn('step mount mount -t p9fs -o ro "dev$title" "$target"', dev_guest)

    def test_cli_reuses_run_options_and_title_memory(self):
        argv = ['syscore', '--out', str(self.root), 'dev', 'up', '--label', 'dev1',
                '--title-app', str(self.app), '--lnc-kick', str(self.kick),
                '--image', '/private/image.qcow2', '--baseline', '/private/home-menu3',
                '--module', '/private/orbis.ko', '--wait', '900', '--workaround', 'userdirs']
        with patch.object(harness.sys, 'argv', argv), patch.object(dev, 'main', return_value=0) as main:
            self.assertEqual(harness.main(), 0)
        a = main.call_args.args[0]
        self.assertEqual(a.baseline, Path('/private/home-menu3'))
        self.assertEqual(a.module, Path('/private/orbis.ko'))
        self.assertEqual(a.workaround, ['userdirs'])
        self.assertEqual(harness.vm_environment({}, a)['MEM'], '8G')
        self.assertEqual(harness.vm_environment({'MEM': '12G'}, a)['MEM'], '12G')
        for changes in (dict(title_app=None), dict(lnc_kick=None), dict(launch='direct'),
                        dict(launch_title='TMPS10071'), dict(save_baseline=Path('/save')),
                        dict(label='../dev'), dict(wait=0)):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                dev.validate_up(argparse.Namespace(**(vars(a) | changes)), harness)
        self.kick.write_bytes(bytes.fromhex('4f153d1d') + b'old authored helper')
        with self.assertRaisesRegex(ValueError, 'rebuild'):
            dev.validate_up(a, harness)
        self.kick.write_bytes(bytes.fromhex('4f153d1d') + b'old dev stop complete\0')
        with self.assertRaisesRegex(ValueError, 'rebuild'):
            dev.validate_up(a, harness)
        self.kick.write_bytes(bytes.fromhex('4f153d1d') +
                              b'old dev stop complete\0sceLncUtilForceKillApp\0')
        with self.assertRaisesRegex(ValueError, 'rebuild'):
            dev.validate_up(a, harness)

    def test_cli_accepts_retail_share_without_any_boot_payload_staging(self):
        argv = ['syscore', '--out', str(self.root), 'dev', 'up', '--label', 'retail',
                '--share-app', str(self.app), '--lnc-kick', str(self.kick)]
        with patch.object(harness.sys, 'argv', argv), patch.object(dev, 'main', return_value=0) as main:
            self.assertEqual(harness.main(), 0)
        a = main.call_args.args[0]
        self.assertIsNone(a.title_app)
        self.assertEqual(harness.storage_config(a), {})
        self.assertEqual(dev.shared_apps(a, harness), self.state['apps'])
        for changes in (dict(out=str(self.app / 'results')), dict(out=str(self.app)),
                        dict(title_app=[self.app])):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                dev.validate_up(argparse.Namespace(**(vars(a) | changes)), harness)

    def test_state_rejects_dead_reused_owners_and_non_ready_sessions(self):
        dev.update_state(self.directory, phase='booting')
        with patch.object(harness, 'owner_alive', return_value=True):
            self.assertEqual(dev.read_state(self.directory, harness, ready=False)['phase'], 'booting')
            with self.assertRaisesRegex(ValueError, 'booting'):
                dev.read_state(self.directory, harness)
        with patch.object(harness, 'owner_alive', return_value=False):
            with self.assertRaisesRegex(ValueError, 'gone'):
                dev.read_state(self.directory, harness)
        dev.update_state(self.directory, phase='ready')
        with patch.object(harness, 'owner_alive', side_effect=[True, False]):
            with self.assertRaises(ValueError):
                dev.read_state(self.directory, harness)
        with dev.operation(self.directory):
            with self.assertRaisesRegex(ValueError, 'another dev command'):
                with dev.operation(self.directory):
                    self.fail('concurrent deploy acquired lock')

    def test_run_lock_is_only_held_by_dev_worker_and_worker_failure_is_recorded(self):
        events = []
        lock = MagicMock()
        lock.__enter__.side_effect = lambda: events.append('locked')
        lock.__exit__.side_effect = lambda *args: events.append('released')
        self.args.dev_worker = True
        with patch.object(harness, 'Lock', return_value=lock), patch.object(
                harness, '_run', side_effect=lambda a: events.append('run') or 0):
            self.assertEqual(harness.run(self.args), 0)
        self.assertEqual(events, ['locked', 'run', 'released'])
        self.args.dev_worker = False
        for private in (False, True):
            with patch.object(harness, 'PRIVATE_LOCK', private), patch.object(harness, 'Lock') as locked, \
                    patch.object(harness, 'wait_free') as wait, patch.object(harness, '_run', return_value=0):
                self.assertEqual(harness.run(self.args), 0)
                locked.assert_not_called()
                wait.assert_called_once_with('boot')
        with patch.object(harness, 'run', side_effect=RuntimeError('fixture')), patch.object(
                harness, 'lstart', return_value='start'), patch('signal.signal'):
            with self.assertRaisesRegex(RuntimeError, 'fixture'):
                dev.worker(self.args, harness)
        self.assertEqual(json.loads((self.directory / 'state.json').read_text())['phase'], 'failed')

    def test_deploy_shares_entire_tree_without_copy_or_payload_reads(self):
        for name in ('Content/Maps/a.bin', 'Mono.dll', 'libfmod.prx'):
            path = self.app / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b'authored payload')
        original = Path.open
        opened = []
        def guarded(path, *args, **kwargs):
            if path.is_relative_to(self.app):
                self.assertEqual(path, self.app / 'sce_sys/param.sfo')
                opened.append(path)
            return original(path, *args, **kwargs)
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(
                Path, 'open', guarded), patch.object(harness, 'make_guest_iso') as iso, patch.object(
                harness, 'stage_title_apps') as copy, patch.object(dev, 'shell', return_value='deployed\n') as shell:
            self.assertEqual(dev.deploy(self.args, harness), 0)
        self.assertTrue(opened)
        iso.assert_not_called()
        copy.assert_not_called()
        self.assertEqual(shell.call_count, 2)
        command = shell.call_args_list[0].args[1]
        self.assertTrue(command.startswith('sh /mnt/dev-guest.sh deploy-prepare TMPS10071 deploy-'))
        self.assertNotIn('eboot.bin', command)
        generation = next(self.directory.glob('deploy-*'))
        self.assertEqual(sorted(p.name for p in generation.iterdir()), ['result.txt', 'source.json'])
        watch = json.loads((self.directory / 'title-watch.json').read_text())
        self.assertEqual(watch['generation'], generation.name)
        self.assertEqual(watch['run_dir'], self.state['run_dir'])
        self.assertEqual(watch['offset'], 0)
        self.assertGreater(watch['deadline'], time.monotonic())

    def test_deploy_refuses_new_ids_or_paths_and_records_guest_failure(self):
        (self.directory / 'title-watch.json').write_text('{}')
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(
                dev, 'shell', side_effect=RuntimeError('mount failed')) as shell:
            with self.assertRaisesRegex(RuntimeError, 'mount failed'):
                dev.deploy(self.args, harness)
            self.assertIn('mount failed', next(self.directory.glob('deploy-*/result.txt')).read_text())
            self.assertFalse((self.directory / 'title-watch.json').exists())
            for title in ('TMPS10071', 'TMPS10072'):
                self.args.app_dir = package(self.root / title, title)
                (self.args.app_dir / 'eboot.bin').chmod(0o755)
                shell.reset_mock()
                with self.assertRaisesRegex(ValueError, 'registration'):
                    dev.deploy(self.args, harness)
                shell.assert_not_called()

    def test_deploy_observer_arguments_and_cli_defaults(self):
        source = self.root / 'observer.d'
        source.write_text('BEGIN { jail = $1; }\n')
        for command in (['deploy', str(self.app), '--observer', str(source)],
                        ['deploy', str(self.app), '--observer', str(source), '--observer-seconds', '1800'],
                        ['logs', '--observer']):
            with self.subTest(command=command), patch.object(harness.sys, 'argv',
                    ['syscore', '--out', str(self.root), 'dev', *command]), \
                    patch.object(dev, 'main', return_value=0) as main:
                self.assertEqual(harness.main(), 0)
                args = main.call_args.args[0]
                if command[0] == 'deploy':
                    config = dev.deploy_observer_config(args)
                    self.assertEqual(config['seconds'], 1800 if command[-1] == '1800' else 30)
                    self.assertEqual(config['data'], source.read_bytes())
                else:
                    self.assertTrue(args.observer)
        self.args.observer = source
        for seconds in (0, -1, 1801):
            with self.subTest(seconds=seconds), self.assertRaisesRegex(ValueError, '1..1800'):
                self.args.observer_seconds = seconds
                dev.deploy_observer_config(self.args)
        self.args.observer_seconds = 1
        for data, valid in ((b'a' * 65536, True), (b'a' * 65537, False),
                            (b'\xff', False), (b'\0', False)):
            source.write_bytes(data)
            with self.subTest(size=len(data), valid=valid):
                if valid:
                    self.assertEqual(dev.deploy_observer_config(self.args)['data'], data)
                else:
                    with self.assertRaisesRegex(ValueError, 'ASCII'):
                        dev.deploy_observer_config(self.args)
        for path in (self.root, self.root / 'missing'):
            self.args.observer = path
            with self.assertRaisesRegex(ValueError, 'regular file'):
                dev.deploy_observer_config(self.args)

    def test_deploy_observer_uses_bounded_compressed_control_chunks(self):
        source = self.root / 'observer.d'
        data = base64.b64encode(os.urandom(45000))
        source.write_bytes(data)
        self.args.observer = source
        self.args.observer_seconds = 7
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(
                dev, 'shell', return_value='deployed\n') as shell:
            self.assertEqual(dev.deploy(self.args, harness), 0)
        commands = [call.args[1] for call in shell.call_args_list]
        chunks = []
        for i, command in enumerate(commands[:-3]):
            prefix = 'sh /mnt/dev-guest.sh observer-source ' + ('reset' if i == 0 else 'append') + ' '
            self.assertTrue(command.startswith(prefix))
            chunk = command.removeprefix(prefix)
            self.assertLessEqual(len(chunk), 4096)
            chunks.append(chunk)
        self.assertGreater(len(chunks), 1)
        self.assertEqual(gzip.decompress(base64.b64decode(''.join(chunks))), data)
        self.assertEqual(commands[-3], 'sh /mnt/dev-guest.sh observer-source ready')
        self.assertRegex(commands[-2], r'^sh /mnt/dev-guest.sh deploy-prepare TMPS10071 deploy-[a-f0-9]+ 7$')
        self.assertRegex(commands[-1], r'^sh /mnt/dev-guest.sh deploy-launch TMPS10071 deploy-[a-f0-9]+$')

    def test_deploy_cursor_excludes_draws_during_stop_and_keeps_fast_launch_draw(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        log = run / 'opgpu-backend.log'
        old = b'opgpu: phase=context_create ctx=3 pid=100\nopgpu: phase=draw_batch ctx=3 draws=5\n'
        new = b'opgpu: phase=context_create ctx=4 pid=200\nopgpu: phase=draw_batch ctx=4 draws=2\n'
        def reply(directory, command, **kwargs):
            if 'deploy-prepare ' in command:
                log.write_bytes(old)
                return 'prepared\n'
            self.assertIn('deploy-launch ', command)
            with log.open('ab') as stream:
                stream.write(new)
            return 'launched\n'
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(
                dev, 'shell', side_effect=reply):
            dev.deploy(self.args, harness)
        watch = json.loads((self.directory / 'title-watch.json').read_text())
        self.assertEqual(watch['offset'], len(old))
        self.assertEqual(next(self.directory.glob('deploy-*/result.txt')).read_text(), 'prepared\nlaunched\n')
        watchdog = dev.TitleWatchdog(self.directory)
        with patch.object(dev, 'capture_stacks') as capture, patch.object(
                dev.time, 'monotonic', return_value=watch['deadline'] + 1):
            watchdog.poll()
            self.assertTrue(watchdog.done)
            self.assertEqual(watchdog.contexts, {4})
            capture.assert_not_called()

    def test_failed_launch_disarms_watchdog(self):
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(
                dev, 'shell', side_effect=['prepared\n', RuntimeError('launch failed')]):
            with self.assertRaisesRegex(RuntimeError, 'launch failed'):
                dev.deploy(self.args, harness)
        self.assertFalse((self.directory / 'title-watch.json').exists())

    def test_draws_before_stop_do_not_hide_a_replacement_with_no_draws(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        log = run / 'opgpu-backend.log'
        def reply(directory, command, **kwargs):
            if 'deploy-prepare ' in command:
                log.write_bytes(b'opgpu: phase=context_create ctx=3 pid=100\n'
                                b'opgpu: phase=draw_batch ctx=3 draws=20\n')
            return 'ok\n'
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(
                dev, 'shell', side_effect=reply):
            dev.deploy(self.args, harness)
        record = json.loads((self.directory / 'title-watch.json').read_text())
        with patch.object(dev.time, 'monotonic', return_value=record['deadline']), patch.object(
                dev, 'capture_stacks') as capture:
            dev.TitleWatchdog(self.directory).poll()
            capture.assert_called_once()

    def test_cli_pad_and_sending_reports_the_authored_steps(self):
        script = '0:attach,0:press:cross,0:release:cross'
        with patch.object(harness.sys, 'argv', ['syscore', '--out', str(self.root), 'dev', 'pad', script]), \
                patch.object(dev, 'main', return_value=0) as main:
            self.assertEqual(harness.main(), 0)
        args = main.call_args.args[0]
        steps = pad_script.parse(script, 60)
        journal = 'pad-start uptime_ms 1000\n' + ''.join(
            f'pad-step {s["index"]} scheduled_ms 0 actual_ms 0 uptime_ms 1000 attached 1 '
            f'buttons {s["buttons"]:08x} rc 0\n' for s in steps)
        journal += 'pad-script-complete\npad-script-worker-rc=0\n'
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', side_effect=lambda d, c, **k: f'pad-job 123 {c.rsplit(" ", 1)[1]}\n' if c.startswith('sh /mnt/dev-guest.sh pad ') else journal) as shell, \
                patch.object(dev.sys, 'stdout', new_callable=io.StringIO) as output:
            self.assertEqual(dev.main(args, harness), 0)
        commands = [c.args[1] for c in shell.call_args_list]
        self.assertTrue(commands[0].startswith('sh /mnt/dev-guest.sh pad-source reset '))
        data = gzip.decompress(base64.b64decode(commands[0].rsplit(' ', 1)[1]))
        self.assertEqual(data.decode(), pad_script.guest_script(steps))
        token = commands[-2].rsplit(' ', 1)[1]
        self.assertRegex(token, r'^[0-9a-f]{16}$')
        self.assertEqual(commands[-3:], ['sh /mnt/dev-guest.sh pad-source ready',
                                       f'sh /mnt/dev-guest.sh pad {token}',
                                       f'sh /mnt/dev-guest.sh pad-status {token}'])
        self.assertEqual(shell.call_args.kwargs, dict(timeout=15, guest_timeout=5))
        self.assertIn('buttons 00004000 rc 0', output.getvalue())
        self.assertIn('dev pad sent 3 steps', output.getvalue())
        generation, = self.directory.glob('pad-*')
        self.assertEqual(json.loads((generation / 'plan.json').read_text()), steps)
        self.assertEqual((generation / 'result.txt').read_text(), journal)

    def test_cli_pad_cancel_and_busy_refusal_leave_existing_job_alone(self):
        with patch.object(harness.sys, 'argv', ['syscore', '--out', str(self.root), 'dev', 'pad', '--cancel']), \
                patch.object(dev, 'main', return_value=0) as main:
            self.assertEqual(harness.main(), 0)
        args = main.call_args.args[0]
        self.assertIsNone(args.script)
        self.assertTrue(args.cancel)
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', return_value='pad cancelled; neutral\n') as shell:
            self.assertEqual(dev.pad(args, harness), 0)
            shell.assert_called_once_with(self.directory, 'sh /mnt/dev-guest.sh pad-cancel',
                                          timeout=15, guest_timeout=8)
        args = argparse.Namespace(out=self.root, script='0:attach', wait=1)
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', side_effect=RuntimeError('previous pad job still running')) as shell:
            with self.assertRaisesRegex(RuntimeError, 'previous pad job'):
                dev.pad(args, harness)
            self.assertEqual(shell.call_count, 1)

    def test_pad_pending_interleaved_terminal_then_ctrl_c_cancels_and_releases_lock(self):
        args = argparse.Namespace(out=self.root, script='0:attach', wait=1)
        commands = []
        def reply(directory, command, **kwargs):
            commands.append(command)
            if command.startswith('sh /mnt/dev-guest.sh pad '):
                return f'pad-job 123 {command.rsplit(" ", 1)[1]}\n'
            return 'S24-TERMINAL before\r\npad-script-pending\r\nS24-TERMINAL after\r\n'
        def interrupt(_):
            with dev.operation(self.directory):
                pass
            raise KeyboardInterrupt()
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', side_effect=reply), \
                patch.object(dev.time, 'sleep', side_effect=interrupt):
            with self.assertRaises(KeyboardInterrupt):
                dev.pad(args, harness)
        token = commands[-2].rsplit(' ', 1)[1]
        self.assertEqual(commands[-2:], [f'sh /mnt/dev-guest.sh pad-status {token}',
                                       f'sh /mnt/dev-guest.sh pad-cancel {token}'])
        with dev.operation(self.directory):
            pass

    def test_pad_pending_and_complete_ignore_terminal_before_and_after_sentinels(self):
        args = argparse.Namespace(out=self.root, script='0:attach', wait=1)
        journal = ('pad-start uptime_ms 1000\n'
                   'pad-step 0 scheduled_ms 0 actual_ms 0 uptime_ms 1000 attached 1 buttons 00000000 rc 0\n'
                   'pad-script-complete\npad-script-worker-rc=0\n')
        replies = iter(['pad-script-pending\n', journal])
        def reply(directory, command, **kwargs):
            if 'pad-status' in command:
                return ''.join('S24-TERMINAL before\n' + line + '\nS24-TERMINAL after\n'
                               for line in next(replies).splitlines())
            return f'S24-TERMINAL before\npad-job 123 {command.rsplit(" ", 1)[1]}\nS24-TERMINAL after\n'
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', side_effect=reply), patch.object(dev.time, 'sleep'):
            self.assertEqual(dev.pad(args, harness), 0)
        result, = self.directory.glob('pad-*/result.txt')
        self.assertEqual(result.read_text(), journal)

    def test_pad_refuses_bad_scripts_dead_sessions_and_incomplete_journals(self):
        for script, wait in (('0:attach,0:press:triangle', 1), ('0:press:cross', 1),
                             ('0:attach', 0), ('0:attach', 86401), ('0:attach,0:press:cross', 1)):
            args = argparse.Namespace(out=self.root, script=script, wait=wait)
            with self.subTest(script=script, wait=wait), patch.object(dev, 'shell') as shell, \
                    patch.object(harness, 'owner_alive', return_value=True):
                with self.assertRaises(ValueError):
                    dev.pad(args, harness)
                self.assertEqual(shell.call_count, 1)
                self.assertRegex(shell.call_args.args[1], r'^sh /mnt/dev-guest.sh pad-cancel [0-9a-f]{16}$')
                self.assertEqual(shell.call_args.kwargs, dict(timeout=15, guest_timeout=8))
        args = argparse.Namespace(out=self.root, script='0:attach', wait=1)
        with patch.object(harness, 'owner_alive', return_value=False), patch.object(dev, 'shell') as shell:
            with self.assertRaisesRegex(ValueError, 'worker is gone'):
                dev.pad(args, harness)
            shell.assert_not_called()
        for journal in ('pad-script-complete\npad-script-worker-rc=0\n', 'pad-start uptime_ms 1\n',
                        'pad-start uptime_ms 1000\n'
                        'pad-step 0 scheduled_ms 0 actual_ms 0 uptime_ms 1000 attached 1 buttons 00000000 rc 0\n'
                        'pad-script-complete\nPAD NEUTRAL FAILED: buttons may still be held\n'
                        'pad-script-worker-rc=0\n'):
            with patch.object(harness, 'owner_alive', return_value=True), \
                    patch.object(dev, 'shell', side_effect=lambda d, c, **k: f'pad-job 123 {c.rsplit(" ", 1)[1]}\n' if c.startswith('sh /mnt/dev-guest.sh pad ') else journal):
                with self.assertRaisesRegex(RuntimeError, 'incomplete'):
                    dev.pad(args, harness)

    def test_pad_cancels_on_every_host_failure(self):
        args = argparse.Namespace(out=self.root, script='0:attach,0:press:cross,0:release:cross', wait=1)
        errors = (OSError('socket disconnected'), KeyboardInterrupt(), TimeoutError('transport'),
                  RuntimeError('guest failed'), ValueError('validation failed'))
        for stage in ('upload', 'start', 'poll', 'validate'):
            for error in errors:
                commands = []
                def reply(directory, command, **kwargs):
                    commands.append(command)
                    if 'pad-cancel' in command:
                        return ''
                    trigger = (stage == 'upload' and 'pad-source' in command or
                               stage == 'start' and command.startswith('sh /mnt/dev-guest.sh pad ') or
                               stage == 'poll' and 'pad-status' in command)
                    if trigger:
                        raise error
                    return f'pad-job 123 {command.rsplit(" ", 1)[1]}\n' if command.startswith('sh /mnt/dev-guest.sh pad ') else 'pad-script-worker-rc=0\n'
                summary = dict(complete=True, steps=[dict(status='applied')] * 2)
                with self.subTest(stage=stage, error=type(error).__name__), \
                        patch.object(harness, 'owner_alive', return_value=True), \
                        patch.object(dev, 'shell', side_effect=reply), \
                        patch.object(pad_script, 'summarize', side_effect=error if stage == 'validate' else None,
                                     return_value=summary):
                    with self.assertRaises(type(error)):
                        dev.pad(args, harness)
                    generation = max(self.directory.glob('pad-*'), key=lambda p: p.stat().st_mtime_ns)
                    self.assertEqual(commands[-1], f'sh /mnt/dev-guest.sh pad-cancel {generation.name[4:]}')
                with dev.operation(self.directory):
                    pass
        # Missing events after a successful guest exit still require cancellation.
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', side_effect=lambda d, c, **k: f'pad-job 123 {c.rsplit(" ", 1)[1]}\n' if c.startswith('sh /mnt/dev-guest.sh pad ') else 'pad-script-worker-rc=0\n') as shell:
            with self.assertRaisesRegex(RuntimeError, 'incomplete'):
                dev.pad(args, harness)
            self.assertRegex(shell.call_args.args[1], r'^sh /mnt/dev-guest.sh pad-cancel [0-9a-f]{16}$')

    def test_pad_poll_deadline_and_failed_cancel_are_recorded(self):
        args = argparse.Namespace(out=self.root, script='0:attach,0:press:cross,0:release:cross', wait=1)
        def reply(directory, command, **kwargs):
            if 'pad-cancel' in command:
                raise OSError('cancel disconnected')
            return f'pad-job 123 {command.rsplit(" ", 1)[1]}\n' if command.startswith('sh /mnt/dev-guest.sh pad ') else 'pad-script-pending\n'
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', side_effect=reply) as shell, \
                patch.object(dev.time, 'monotonic', side_effect=[0, 12]):
            with self.assertRaisesRegex(TimeoutError, 'dev pad deadline'):
                dev.pad(args, harness)
        self.assertRegex(shell.call_args.args[1], r'^sh /mnt/dev-guest.sh pad-cancel [0-9a-f]{16}$')
        result, = self.directory.glob('pad-*/result.txt')
        self.assertIn('PAD CANCELLATION FAILED', result.read_text())

    def test_observer_wait_releases_lock_and_interruption_allows_pad_and_down(self):
        generation = self.directory / 'deploy-abc'
        generation.mkdir()
        commands = []
        def reply(directory, command, **kwargs):
            commands.append(command)
            if command.endswith('observer-info'):
                return 'dev-observer deploy-abc 1802\n'
            if 'observer-status' in command:
                self.assertEqual(kwargs, dict(timeout=15, guest_timeout=5))
                return 'S24-TERMINAL before\nobserver-pending\nS24-TERMINAL after\n'
            return f'pad-job 123 {command.rsplit(" ", 1)[1]}\n' if command.startswith('sh /mnt/dev-guest.sh pad ') else 'pad-script-worker-rc=0\n'
        def interrupt(_):
            with dev.operation(self.directory):
                pass
            raise KeyboardInterrupt()
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', side_effect=reply), \
                patch.object(dev.time, 'sleep', side_effect=interrupt):
            with self.assertRaises(KeyboardInterrupt):
                dev.observer_logs(self.directory, harness)
            args = argparse.Namespace(out=self.root, script='0:attach,0:press:cross,0:release:cross', wait=1)
            with patch.object(pad_script, 'summarize', return_value=dict(
                    complete=True, steps=[dict(status='applied')] * 2)):
                self.assertEqual(dev.pad(args, harness), 0)
        # Use real down retirement after the simulated VM/worker have exited.
        dev.update_state(self.directory, phase='stopped')
        with patch.object(harness, 'owner_alive', return_value=False), \
                patch.object(harness, 'recover_known_dev_lock'):
            self.assertEqual(dev.down(self.args, harness), 0)
        self.assertFalse(any('observer-wait' in command for command in commands))

    def test_large_chunked_observer_export_streams_within_the_existing_deadline(self):
        # Authored random bytes defeat gzip's compression. Small receives expose
        # repeated whole-buffer regex scans/copies without needing any real socket.
        data = os.urandom(5 * 1024 * 1024)
        encoded = base64.encodebytes(gzip.compress(data, mtime=0))
        wire = (b'S24-DEV-OBSERVER-DATA-BEGIN\n' + encoded +
                b'S24-DEV-OBSERVER-DATA-END\n\nDEV-fixture:0\n')
        channel = MagicMock()
        channel.__enter__.return_value = channel
        channel.recv.side_effect = (wire[i:i+1024] for i in range(0, len(wire), 1024))
        target = self.root / 'observer.txt'
        started = time.monotonic()
        with target.open('wb') as stream, patch.object(dev.socket, 'socket', return_value=channel), \
                patch.object(dev.secrets, 'token_hex', return_value='fixture'), patch.object(dev.time, 'sleep'):
            export = dev.ObserverExport(stream)
            output = dev.shell(self.directory, 'sh /mnt/dev-guest.sh observer-export txt deploy-abc',
                               timeout=600, guest_timeout=590, max_output=65536, on_line=export.line)
            export.finish()
        self.assertLess(time.monotonic() - started, 10, 'chunked export should be linear')
        self.assertLessEqual(len(output.encode()), 65536)
        self.assertEqual(target.read_bytes(), data)

    def test_observer_decoder_rejects_output_above_16_mib(self):
        with (self.root / 'observer.txt').open('wb') as stream:
            export = dev.ObserverExport(stream)
            export.line(b'S24-DEV-OBSERVER-DATA-BEGIN')
            for line in base64.encodebytes(gzip.compress(b'x' * (dev.OBSERVER_MAX_BYTES + 1))).splitlines():
                export.line(line)
            export.line(b'S24-DEV-OBSERVER-DATA-END')
            with self.assertRaisesRegex(ValueError, '16 MiB'):
                export.finish()
            self.assertLessEqual(stream.tell(), dev.OBSERVER_MAX_BYTES)

    def test_pad_fragment_uses_selected_amd64_copyout_implementations(self):
        source = Path(harness.HERE, 'dev_pad.d').read_text()
        self.assertIn('fbt:kernel:copyout_*smap_*:entry', source)
        self.assertNotIn('fbt::copyout:entry', source)

    def test_long_observer_fetch_exceeds_old_duration_and_output_caps(self):
        generation = self.directory / 'deploy-abc'
        generation.mkdir()
        trace = b'authored aggregate\n' * 250000 + b'S24-DEV-OBSERVER-END\n'
        self.assertGreater(len(trace), 4 * 1024 * 1024)
        def frame(data):
            return ('S24-DEV-OBSERVER-DATA-BEGIN\n' + base64.b64encode(gzip.compress(data)).decode() +
                    '\nS24-DEV-OBSERVER-DATA-END\n')
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(dev, 'shell', side_effect=observer_reply([
                'dev-observer deploy-abc 1802\n', 'S24-TERMINAL before\nobserver-pending\nS24-TERMINAL after\n', 'S24-TERMINAL before\nobserver-dtrace-status=124\nS24-TERMINAL after\n', frame(trace), frame(b'')])) as shell:
            self.assertEqual(dev.observer_logs(self.directory, harness), 0)
        self.assertEqual(shell.call_args_list[1].kwargs, dict(timeout=15, guest_timeout=5))
        self.assertEqual((generation / 'observer.txt').read_bytes(), trace)

    def test_audio_logs_saves_sndstat_snapshot(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        dev.update_state(self.directory, audio=True)
        with patch.object(harness, 'owner_alive', side_effect=[True, False]), \
                patch.object(dev, 'shell', return_value='MEASURED sndstat logs\nunderruns 3\n') as shell:
            self.assertEqual(dev.logs(self.args, harness), 0)
        shell.assert_called_once_with(self.directory, 'sh /mnt/dev-guest.sh audio-snapshot logs')
        self.assertIn('underruns 3', (run / 'sndstat-logs.txt').read_text())

    def test_observer_logs_wait_and_fetch_compressed_streams_into_the_deploy(self):
        generation = self.directory / 'deploy-abc'
        generation.mkdir()
        self.args.observer = True
        for ended in (False, True):
            trace = (b'0 pid 123 exec-success\n' + bytes(range(256)) * 64 + b'\n' +
                     (b'S24-DEV-OBSERVER-END\n' if ended else b''))
            streams = dict(txt=trace, err=b'authored diagnostic\n')
            def reply(directory, command, **kwargs):
                self.assertEqual(directory, self.directory)
                if command.endswith('observer-info'):
                    return 'dev-observer deploy-abc 2\n'
                if 'observer-status' in command:
                    self.assertEqual(kwargs, dict(timeout=15, guest_timeout=5))
                    return 'observer-dtrace-status=124\n'
                part = command.split()[-2]
                self.assertIn(f'observer-export {part}', command)
                self.assertLessEqual(kwargs['max_output'], 65536)
                encoded = base64.encodebytes(gzip.compress(streams[part])).decode()
                lines = encoded.splitlines()
                # Live terminal lines arrive between whole base64 lines on COM2.
                lines.insert(1, 'S24-TERMINAL [SceLncService] launchApp(CUSA11302)')
                body = '\n'.join(lines)
                return f'S24-DEV-OBSERVER-DATA-BEGIN\n{body}\nS24-DEV-OBSERVER-DATA-END\n'
            with self.subTest(ended=ended), patch.object(harness, 'owner_alive', return_value=True), \
                    patch.object(dev, 'shell', side_effect=observer_reply(reply)) as shell, \
                    patch.object(dev.sys, 'stdout', new_callable=io.StringIO) as output:
                self.assertEqual(dev.logs(self.args, harness), 0)
                self.assertEqual(shell.call_count, 4)
                self.assertIn('observer-dtrace-status=124', output.getvalue())
                self.assertIn('observer-end-marker=' + ('present' if ended else 'missing'), output.getvalue())
                self.assertEqual((generation / 'observer.txt').read_bytes(), streams['txt'])
                self.assertEqual((generation / 'observer.err').read_bytes(), streams['err'])

    def test_observer_fetch_refuses_missing_frames_and_invalid_compression(self):
        (self.directory / 'deploy-abc').mkdir()
        self.args.observer = True
        compressed = bytearray(gzip.compress(b'authored trace'))
        compressed[10] = 7  # Invalid DEFLATE block type, after a valid gzip header.
        broken = base64.b64encode(compressed).decode()
        for frame in ('missing', 'S24-DEV-OBSERVER-DATA-BEGIN\nYWJj\nS24-DEV-OBSERVER-DATA-END\n',
                      f'S24-DEV-OBSERVER-DATA-BEGIN\n{broken}\nS24-DEV-OBSERVER-DATA-END\n'):
            with self.subTest(frame=frame), patch.object(harness, 'owner_alive', return_value=True), \
                    patch.object(dev, 'shell', side_effect=observer_reply(['dev-observer deploy-abc 0\n',
                        'observer-dtrace-status=2\n', frame, frame, frame])) as shell:
                with self.assertRaisesRegex(RuntimeError, 'compressed observer'):
                    dev.logs(self.args, harness)
                self.assertEqual(shell.call_count, 5, 'three export attempts before refusing')

    def test_observer_fetch_retries_a_frame_split_by_a_long_terminal_line(self):
        generation = self.directory / 'deploy-abc'
        generation.mkdir()
        self.args.observer = True
        good = base64.encodebytes(gzip.compress(b'trace\nS24-DEV-OBSERVER-END\n')).decode().splitlines()
        # A terminal line over sh's 1 KiB buffer is written in two parts with a
        # base64 line between them: that base64 line is lost on the first try.
        split = ['S24-TERMINAL ' + 'x' * 1010 + good[0], 'rest of the long line'] + good[1:]
        frames = ['S24-DEV-OBSERVER-DATA-BEGIN\n' + '\n'.join(lines) + '\nS24-DEV-OBSERVER-DATA-END\n'
                  for lines in (split, good)]
        err = 'S24-DEV-OBSERVER-DATA-BEGIN\n' + base64.b64encode(gzip.compress(b'')).decode() + \
            '\nS24-DEV-OBSERVER-DATA-END\n'
        with patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', side_effect=observer_reply(['dev-observer deploy-abc 0\n',
                    'observer-dtrace-status=124\n', frames[0], frames[1], err])) as shell, \
                patch.object(dev.sys, 'stdout', new_callable=io.StringIO):
            self.assertEqual(dev.logs(self.args, harness), 0)
            self.assertEqual(shell.call_count, 5)
        self.assertEqual((generation / 'observer.txt').read_bytes(), b'trace\nS24-DEV-OBSERVER-END\n')

    def test_shared_apps_requires_at_least_one_eboot_execute_bit(self):
        eboot = self.app / 'eboot.bin'
        args = argparse.Namespace(share_app=[self.app], out=str(self.root))
        eboot.chmod(0o644)
        with self.assertRaises(ValueError) as error:
            dev.shared_apps(args, harness)
        self.assertEqual(str(error.exception),
                         'shared app eboot.bin is not executable; p9fs passes host modes '
                         '(chmod a+x on a private copy)')
        self.assertEqual(eboot.stat().st_mode & 0o777, 0o644)
        for mode in (0o744, 0o654, 0o645):
            with self.subTest(mode=oct(mode)):
                eboot.chmod(mode)
                self.assertEqual(dev.shared_apps(args, harness), self.state['apps'])

    def test_shared_apps_rejects_links_and_special_nodes_without_following_them(self):
        link = self.app / 'Content'
        link.symlink_to(self.root, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, 'link or special'):
            dev.shared_apps(argparse.Namespace(share_app=[self.app], out=str(self.root)), harness)
        link.unlink()
        os.mkfifo(link)
        with self.assertRaisesRegex(ValueError, 'link or special'):
            dev.shared_apps(argparse.Namespace(share_app=[self.app], out=str(self.root)), harness)

    def test_down_waits_for_clean_worker_exit_and_preserves_artifacts(self):
        alive = {'10 start': True, '20 start': True}
        def stop(directory, command, **kwargs):
            self.assertEqual(command, 'sh /mnt/dev-guest.sh down')
            alive.update({'10 start': False, '20 start': False})
            dev.update_state(directory, phase='stopped')
        with patch.object(harness, 'owner_alive', side_effect=lambda owner: alive[owner]), patch.object(
                dev, 'shell', side_effect=stop):
            self.assertEqual(dev.down(self.args, harness), 0)
        self.assertFalse(self.directory.exists())
        self.assertEqual(len(list(self.root.glob('dev-ended-*/state.json'))), 1)
        self.assertEqual(dev.down(self.args, harness), 0)

    def test_audio_down_requests_snapshot_before_stop_and_saves_it(self):
        dev.update_state(self.directory, audio=True)
        alive = {'10 start': True, '20 start': True}
        def stop(directory, command, **kwargs):
            self.assertEqual(command, 'sh /mnt/dev-guest.sh down')
            alive.update({'10 start': False, '20 start': False})
            dev.update_state(directory, phase='stopped')
            return 'MEASURED sndstat down\nunderruns 3\n'
        with patch.object(harness, 'owner_alive', side_effect=lambda owner: alive[owner]), \
                patch.object(dev, 'shell', side_effect=stop):
            self.assertEqual(dev.down(self.args, harness), 0)
        self.assertIn('underruns 3', Path(self.state['run_dir'], 'sndstat-down.txt').read_text())

    def forced_down(self, *, reload=False, survive=False, changed_identity=False, zombie=False):
        alive = {'10 start': True, '20 start': True}
        is_zombie = [False]
        real_owner_alive = harness.owner_alive
        clock = [0]
        events = []
        run = Path(self.state['run_dir'])
        def sleep(seconds):
            clock[0] += seconds
            if zombie and is_zombie[0]:
                with (self.directory / 'shutdown.lock').open('a') as lock:
                    try:
                        dev.fcntl.flock(lock, dev.fcntl.LOCK_EX | dev.fcntl.LOCK_NB)
                    except BlockingIOError:
                        return
                    # The live parent can now enter shutdown_vm/reap the child.
                    self.assertEqual(dev.shutdown_record(run)['mode'], 'forced')
                    self.assertIn('stuck', (run / 'shutdown-diagnostics.txt').read_text())
                    alive.update({'10 start': False, '20 start': False})
                    is_zombie[0] = False
        def shell(directory, command, **kwargs):
            if command == 'sh /mnt/dev-guest.sh down':
                events.append('request')
            else:
                self.assertEqual(command, 'sh /mnt/dev-guest.sh shutdown-diagnostics')
                self.assertEqual(kwargs['timeout'], 15)
                self.assertGreaterEqual(clock[0], 30)
                events.append('diagnostics')
                if changed_identity:
                    alive.update({'10 start': False, '20 start': False})
                return 'jls: sony dying\nps: 123 sony\nprocstat -kk 123: stuck\n'
        def kill(pid, sig):
            if sig == 0:
                if not alive['20 start']:
                    raise ProcessLookupError
                return
            self.assertEqual((pid, sig), (20, dev.signal.SIGKILL))
            self.assertEqual(events[-1], 'diagnostics')
            self.assertIn('stuck', (run / 'shutdown-diagnostics.txt').read_text())
            events.append('kill')
            if zombie:
                is_zombie[0] = True  # kill(pid, 0) still succeeds until the parent reaps.
            elif not survive:
                alive.update({'10 start': False, '20 start': False})
                dev.update_state(self.directory, phase='failed')  # Legacy worker's exit.
        def boot(command, **kwargs):
            if command[0] == 'ps':
                return subprocess.CompletedProcess(command, 0,
                    stdout='start ' + ('Z' if is_zombie[0] else 'S') + '\n')
            self.assertFalse(self.directory.exists())
            self.assertFalse(alive['20 start'])
            self.assertFalse(alive['10 start'])
            events.append('up')
            return subprocess.CompletedProcess(command, 0)
        if reload:
            self.args.module = self.kick
            dev.update_state(self.directory, restart=dict(argv=['--out', str(self.root), 'dev', 'up'],
                cwd=str(self.root), environment={}))
        def owner_alive(owner):
            return real_owner_alive(owner) if zombie and owner == '20 start' else alive.get(owner, False)
        with patch.object(harness, 'owner_alive', side_effect=owner_alive), \
                patch.object(dev.time, 'monotonic', side_effect=lambda: clock[0]), \
                patch.object(dev.time, 'sleep', side_effect=sleep), \
                patch.object(dev, 'shell', side_effect=shell), patch.object(dev.os, 'kill', side_effect=kill), \
                patch.object(dev.subprocess, 'run', side_effect=boot):
            result = dev.reload_kernel(self.args, harness) if reload else dev.down(self.args, harness)
        return result, events, run

    def test_down_collects_diagnostics_then_forces_a_stuck_legacy_worker_vm(self):
        result, events, run = self.forced_down()
        self.assertEqual(result, 0)
        self.assertEqual(events, ['request', 'diagnostics', 'kill'])
        self.assertFalse(self.directory.exists())
        self.assertEqual(json.loads((run / 'shutdown.json').read_text())['mode'], 'forced')
        retired, = self.root.glob('dev-ended-*')
        self.assertEqual(json.loads((retired / 'state.json').read_text())['phase'], 'forced')

    def test_down_refuses_to_retire_if_qemu_survives_forcing(self):
        with self.assertRaisesRegex(TimeoutError, 'QEMU survived SIGKILL'):
            self.forced_down(survive=True)
        self.assertTrue(self.directory.exists())
        self.assertFalse((self.directory / 'shutdown-request.json').exists())
        record = dev.shutdown_record(Path(self.state['run_dir']))
        self.assertEqual(record['mode'], 'failed')
        self.assertFalse(record['complete'])

    def test_down_rechecks_identity_after_diagnostics_before_signalling(self):
        result, events, run = self.forced_down(changed_identity=True)
        self.assertEqual(result, 0)
        self.assertEqual(events, ['request', 'diagnostics'])
        self.assertEqual(dev.shutdown_record(run)['method'], 'already-exited')

    def test_down_does_not_race_worker_diagnostics_on_control_serial(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        alive = {'10 start': True, '20 start': True}
        clock = [0]
        with (self.directory / 'shutdown.lock').open('a') as lock:
            dev.fcntl.flock(lock, dev.fcntl.LOCK_EX)
            def sleep(seconds):
                clock[0] += seconds
                if clock[0] >= 31:
                    dev.shutdown_record(run, dict(mode='forced', complete=True, stage='complete'))
                    dev.update_state(self.directory, phase='forced')
                    alive.update({'10 start': False, '20 start': False})
                    dev.fcntl.flock(lock, dev.fcntl.LOCK_UN)
            with patch.object(harness, 'owner_alive', side_effect=lambda owner: alive.get(owner, False)), \
                    patch.object(dev.time, 'monotonic', side_effect=lambda: clock[0]), \
                    patch.object(dev.time, 'sleep', side_effect=sleep), \
                    patch.object(dev, 'shell') as shell, patch.object(dev.os, 'kill') as kill:
                self.assertEqual(dev.down(self.args, harness), 0)
            shell.assert_called_once_with(self.directory, 'sh /mnt/dev-guest.sh down', timeout=10)
            kill.assert_not_called()

    def test_reload_continues_after_verified_forced_down_and_reports_phase_times(self):
        output = io.StringIO()
        with patch('sys.stdout', output):
            result, events, run = self.forced_down(reload=True)
        self.assertEqual(result, 0)
        self.assertEqual(events, ['request', 'diagnostics', 'kill', 'up'])
        self.assertIn('dev down (forced)', output.getvalue())
        self.assertRegex(output.getvalue(), r'shutdown elapsed 30\.[0-9]s')
        self.assertRegex(output.getvalue(), r'startup elapsed [0-9.]+s')
        self.assertIn('reload-kernel ready;', output.getvalue())

    def test_reload_counts_zombie_qemu_as_dead_while_parent_waits_for_shutdown_lock(self):
        result, events, run = self.forced_down(reload=True, zombie=True)
        self.assertEqual(result, 0)
        self.assertEqual(events, ['request', 'diagnostics', 'kill', 'up'])
        self.assertEqual(dev.shutdown_record(run)['mode'], 'forced')
        self.assertIn('procstat -kk 123: stuck', (run / 'shutdown-diagnostics.txt').read_text())

    def test_up_never_replaces_an_existing_session(self):
        with patch.object(dev, 'validate_up'), patch.object(dev, 'qemu_args'), patch.object(
                dev.subprocess, 'Popen') as popen:
            with self.assertRaises(FileExistsError):
                dev.up(self.args, harness)
            popen.assert_not_called()

    def test_up_detaches_existing_runner_with_exact_options_and_records_readiness(self):
        shutil.rmtree(self.directory)
        self.args.label, self.args.wait, self.args.title_app = 'dev1', 900, [self.app]
        self.args.firmware, self.args.lnc_kick = '/private/firmware', self.kick
        argv = ['syscore', '--out', str(self.root), 'dev', 'up', '--label', 'dev1']
        def start(command, **kwargs):
            self.assertEqual(command[-1], '--dev-worker')
            self.assertEqual(command[3:-1], argv[1:])
            self.assertTrue(kwargs['start_new_session'])
            self.assertEqual(kwargs['stdin'], subprocess.DEVNULL)
            dev.update_state(self.directory, owner='10 start', qemu_owner='20 start', phase='ready')
            return MagicMock(pid=10)
        with patch.object(dev, 'validate_up'), patch.object(dev, 'qemu_args'), patch.object(
                harness, 'owner_alive', return_value=True), patch.object(
                harness, 'lstart', return_value='start'), patch.object(
                dev.sys, 'argv', argv), patch.object(dev.subprocess, 'Popen', side_effect=start):
            self.assertEqual(dev.up(self.args, harness), 0)
        state = json.loads((self.directory / 'state.json').read_text())
        self.assertEqual(state['apps'], {'TMPS10071': str(self.app)})
        self.assertEqual(state['owner'], '10 start')  # Popen's PID, never the up caller's PID.
        self.assertEqual(state['restart']['argv'], argv[1:] +
                         ['--firmware', '/private/firmware', '--lnc-kick', str(self.kick)])
        self.assertEqual(state['restart']['cwd'], os.getcwd())
        self.assertEqual(state['restart']['environment']['MAKEOBJDIRPREFIX'], str(harness.OBJ))
        self.assertNotIn('HOME', state['restart']['environment'])

    def test_reload_clean_shutdown_then_up_with_remembered_options_and_environment(self):
        module = self.root / 'new orbis.ko'
        module.write_bytes(b'authored module')
        self.args.module = module
        restart = dict(argv=['--out', str(self.root), '--private-lock', 'dev', 'up',
                            '--label=dev1', '--module', '/old/orbis.ko', '--wait', '900',
                            '--workaround', 'userdirs', '--workaround', 'appdb', '--pad-login',
                            '--pad-module', '/old/pad.ko', '--share-app', str(self.app)],
                       cwd=str(self.root), environment={'ACCEL': 'kvm', 'MEM': '12G',
                                                       'SMP': '8', 'CPU': None})
        dev.update_state(self.directory, restart=restart,
                         run_dir=str(self.root / 'runs/dev1-reload-deadbeef'))
        events = []
        def stop(directory, command, **kwargs):
            events.append('down')
            self.assertEqual(command, 'sh /mnt/dev-guest.sh down')
            dev.update_state(directory, phase='stopped', owner='', qemu_owner='')
        def boot(command, **kwargs):
            events.append('up')
            self.assertFalse(self.directory.exists())
            self.assertEqual(len(list(self.root.glob('dev-ended-*/state.json'))), 1)
            self.assertNotIn('--label=dev1', command)
            self.assertNotIn('/old/orbis.ko', command)
            self.assertEqual(command[-4:-1], ['--module', str(module), '--label'])
            self.assertTrue(command[-1].startswith('dev1-reload-'))
            self.assertEqual(len(command[-1]), len('dev1-reload-') + 8)
            self.assertIn('--pad-login', command)
            self.assertEqual(command.count('--workaround'), 2)
            self.assertEqual(kwargs['cwd'], str(self.root))
            self.assertEqual(kwargs['env']['ACCEL'], 'kvm')
            self.assertEqual(kwargs['env']['MEM'], '12G')
            self.assertNotIn('CPU', kwargs['env'])
            return subprocess.CompletedProcess(command, 0)
        output = io.StringIO()
        with patch.object(harness, 'owner_alive', side_effect=lambda owner: bool(owner) and
                json.loads((self.directory / 'state.json').read_text())['phase'] == 'ready'), patch.object(
                dev, 'shell', side_effect=stop), patch.object(dev.subprocess, 'run', side_effect=boot), patch(
                'sys.stdout', output), patch.dict(os.environ, ACCEL='tcg', MEM='4G', CPU='other'):
            self.assertEqual(dev.reload_kernel(self.args, harness), 0)
        self.assertEqual(events, ['down', 'up'])
        self.assertRegex(output.getvalue(), r'dev reload-kernel ready; elapsed [0-9.]+s')
        self.assertRegex(output.getvalue(), r'dev reload-kernel shutdown elapsed [0-9.]+s')
        self.assertRegex(output.getvalue(), r'dev reload-kernel startup elapsed [0-9.]+s')

    def test_reload_refuses_missing_module_legacy_state_concurrency_and_unclean_shutdown(self):
        self.args.module = self.root / 'missing.ko'
        with patch.object(dev.subprocess, 'run') as boot, patch.object(dev, '_down') as down:
            with self.assertRaises(FileNotFoundError):
                dev.reload_kernel(self.args, harness)
            self.args.module.write_bytes(b'authored module')
            with patch.object(harness, 'owner_alive', return_value=True):
                with self.assertRaisesRegex(ValueError, 'remembered options'):
                    dev.reload_kernel(self.args, harness)
            down.assert_not_called()
            dev.update_state(self.directory, restart=dict(argv=['dev', 'up'], cwd=str(self.root), environment={}))
            with dev.operation(self.directory), self.assertRaisesRegex(ValueError, 'another dev command'):
                dev.reload_kernel(self.args, harness)
            down.side_effect = RuntimeError('unclean shutdown')
            with patch.object(harness, 'owner_alive', return_value=True):
                with self.assertRaisesRegex(RuntimeError, 'unclean shutdown'):
                    dev.reload_kernel(self.args, harness)
            boot.assert_not_called()
        self.assertTrue(self.directory.exists())

    def test_reload_reports_failed_boot_and_cli_accepts_module(self):
        argv = ['syscore', '--out', str(self.root), 'dev', 'reload-kernel', str(self.kick)]
        with patch.object(harness.sys, 'argv', argv), patch.object(dev, 'main', return_value=0) as main:
            self.assertEqual(harness.main(), 0)
        self.assertEqual(main.call_args.args[0].module, self.kick)
        self.args.module = self.kick
        dev.update_state(self.directory, restart=dict(argv=['dev', 'up'], cwd=str(self.root), environment={}))
        output = io.StringIO()
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(dev, '_down'), patch.object(
                dev.subprocess, 'run', return_value=subprocess.CompletedProcess([], 1)), patch('sys.stdout', output):
            self.assertEqual(dev.reload_kernel(self.args, harness), 1)
        self.assertIn('reload-kernel failed; elapsed', output.getvalue())

    def test_logs_streams_console_klog_and_result_channel_through_worker_exit(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        (run / 'console.log').write_bytes(b'[123 eboot.bin] loop: second=1\n')
        (run / 'results.log').write_bytes(b'S24-DEV-READY\n')
        output = io.BytesIO()
        with patch.object(harness, 'owner_alive', side_effect=[True, False]), patch.object(
                dev.sys, 'stdout', MagicMock(buffer=output)):
            self.assertEqual(dev.logs(self.args, harness), 0)
        self.assertEqual(output.getvalue(), b'[123 eboot.bin] loop: second=1\nS24-DEV-READY\n')

    def test_logs_lists_every_vmlib_pid_and_comm_across_chunks_and_at_exit(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        title = b'dynlib vmlib libSceNpTrophy pid 123 comm eboot.bin'
        firmware = b'Nov 3 12:00:00 vm kernel: dynlib vmlib libSceNpTrophy pid 456 comm SceShellCore'
        refused = b'dynlib vmlib libSceNpTrophy refused pid 789 comm SceShellUI error 8'
        # Split the first marker across a read, and leave the last line unterminated.
        (run / 'console.log').write_bytes(b'x' * 65530 + b'\n' + title + b'\n' + firmware)
        (run / 'results.log').write_bytes(refused + b'\n')
        output = io.BytesIO()
        with patch.object(harness, 'owner_alive', side_effect=[True, False]), patch.object(
                dev.sys, 'stdout', MagicMock(buffer=output)):
            self.assertEqual(dev.logs(self.args, harness), 0)
        listed = [line for line in output.getvalue().splitlines() if line.startswith(b'dev vmlib [')]
        self.assertCountEqual(listed, [b'dev vmlib [console.log]: ' + title,
                                      b'dev vmlib [console.log]: ' + firmware,
                                      b'dev vmlib [results.log]: ' + refused])

    def test_idle_wait_ignores_shell_echo_and_drains_until_numeric_exit(self):
        console = MagicMock(buf=b'echo S24-GUEST-EXIT=$?\r\n', pos=0)
        channel = MagicMock()
        chunks = iter([b'loop: live\n', b'S24-GUEST-EXIT=0\r\n'])
        def pump(timeout):
            console.buf += next(chunks)
        console.pump.side_effect = pump
        dev.wait_for_exit(console, channel)
        self.assertEqual(console.pump.call_count, 2)
        self.assertEqual(channel.check_panic.call_count, 2)

    def test_readiness_accepts_failure_or_guest_exit_without_waiting_for_ready(self):
        results = self.root / 'results.log'
        for failure, exited in ((b'S24-DEV-FAILED pad worker failed\r\n', b''),
                                (b'', b'S24-GUEST-EXIT=1\r\n')):
            with self.subTest(failure=failure, exited=exited):
                results.write_bytes(b'S24-TERMINAL live terminal line\r\n' + failure)
                c = MagicMock(buf=exited, pos=0)
                with results.open('rb'):
                    channel = Channel(str(results), None)
                    terminal = dev.TerminalStream(self.root / 'terminal.txt')
                    try:
                        self.assertFalse(dev.wait_ready(c, channel, terminal, 30))
                        c.pump.assert_not_called()
                        self.assertEqual((self.root / 'terminal.txt').read_bytes(), b'live terminal line\n')
                    finally:
                        channel.close()
                        terminal.close()

    def test_live_terminal_handles_split_transport_and_keeps_only_control_text(self):
        results = self.root / 'results.log'
        results.touch()
        channel = Channel(str(results), None)
        terminal = dev.TerminalStream(self.root / 'terminal.txt')
        try:
            with results.open('ab', buffering=0) as wire:
                for chunk in (b'=== setup ===\r\nS24-TER', b'MINAL partial', b' line\r\n',
                              b'S24-TERMINAL === end ===\r\nS24-DEV-READY\r\n'):
                    wire.write(chunk)
                    terminal.read(channel)
            self.assertEqual((self.root / 'terminal.txt').read_bytes(), b'partial line\n=== end ===\n')
            self.assertEqual(channel.buf, b'=== setup ===\r\nS24-DEV-READY\r\n')
        finally:
            channel.close()
            terminal.close()

    def test_guest_observation_start_replaces_the_long_boot_deadline(self):
        results = self.root / 'results.log'
        results.write_bytes(b'S24-DEV-WAIT seconds=1\r\n')
        channel = Channel(str(results), None)
        terminal = dev.TerminalStream(self.root / 'terminal.txt')
        try:
            # --wait=1 plus the 5-second transport allowance, even though
            # module preparation/boot was allowed a much larger budget.
            with patch.object(dev.time, 'monotonic', side_effect=[0, 0, 0, 0, 7]):
                with self.assertRaisesRegex(TimeoutError, 'readiness deadline'):
                    dev.wait_ready(MagicMock(buf=b'', pos=0), channel, terminal, 901)
        finally:
            channel.close()
            terminal.close()

    def test_failed_start_requests_teardown_before_bounded_poweroff(self):
        c = MagicMock(buf=b'', pos=0)
        channel = MagicMock()
        terminal = MagicMock()
        def stop(directory, command, *, timeout):
            self.assertEqual(command, 'touch /tmp/s24/dev.stop')
            self.assertEqual(timeout, 10)
            c.buf = b'S24-GUEST-EXIT=1\r\n'
        with patch.object(dev, 'shell', side_effect=stop):
            dev.stop_failed_start(self.directory, c, channel, terminal)
            dev.poweroff(c)
        c.send.assert_called_once_with('poweroff\r', timeout=5)
        self.assertLessEqual(c.wait_exit.call_args.args[0], 30)
        c.pos = len(c.buf)  # Console.expect has consumed the numeric exit.
        with patch.object(dev, 'shell') as shell:
            dev.stop_failed_start(self.directory, c, channel, terminal)
            shell.assert_not_called()
        with patch.object(dev.time, 'monotonic', side_effect=[0, 1]), self.assertRaisesRegex(
                TimeoutError, 'teardown deadline'):
            dev.wait_for_exit(MagicMock(buf=b'', pos=0), channel, timeout=1)

    def test_worker_clean_shutdown_records_clean_without_diagnostics(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        c = MagicMock()
        with patch.object(dev, 'shell') as shell:
            self.assertTrue(dev.shutdown_vm(c, self.directory, run))
        c.send.assert_called_once_with('poweroff\r', timeout=5)
        c.p.kill.assert_not_called()
        shell.assert_not_called()
        self.assertEqual(dev.shutdown_record(run)['mode'], 'clean')

    def test_worker_shutdown_timeout_collects_then_quits_without_retrying_poweroff(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        c = MagicMock()
        c.p.poll.return_value = None
        c.expect.side_effect = TimeoutError('Stopping jails: sony')
        events = []
        def shell(*args, **kwargs):
            events.append('diagnostics')
            return 'jls sony\nps sony\nprocstat -kk 123\n'
        c.send.side_effect = lambda command, **kwargs: events.append(command)
        with patch.object(dev, 'shell', side_effect=shell):
            self.assertFalse(dev.shutdown_vm(c, self.directory, run))
        self.assertEqual(events, ['poweroff\r', 'diagnostics', '\x01x'])
        self.assertLessEqual(c.expect.call_args.args[1], 30)
        self.assertEqual(dev.shutdown_record(run)['method'], 'qemu-mux-quit')
        self.assertIn('procstat -kk 123', (run / 'shutdown-diagnostics.txt').read_text())
        c.p.kill.assert_not_called()

    def test_worker_shutdown_diagnostic_timeout_preserves_partial_output_then_kills(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        c = MagicMock()
        c.p.poll.return_value = None
        c.expect.side_effect = TimeoutError('Stopping jails: sony')
        c.send.side_effect = [None, TimeoutError('mux blocked')]
        with patch.object(dev, 'shell', side_effect=TimeoutError('partial jls/ps/procstat output')):
            self.assertFalse(dev.shutdown_vm(c, self.directory, run))
        c.p.kill.assert_called_once()
        self.assertIn('partial jls/ps/procstat output', (run / 'shutdown-diagnostics.txt').read_text())
        self.assertEqual(dev.shutdown_record(run)['method'], 'qemu-sigkill')

    def test_legacy_iso_diagnostic_fallback_uses_remaining_budget_before_forcing(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        events = []
        def shell(directory, command, *, timeout):
            events.append(command)
            if len(events) == 1:
                raise RuntimeError('expected serve or deploy TITLE_ID generation')
            self.assertIn('jls & ps -axlww -J sony', command)
            self.assertIn('procstat -kk', command)
            self.assertGreater(timeout, 0)
            self.assertLessEqual(timeout, 15)
            return 'old ISO jail stacks\n'
        def stop():
            self.assertIn('old ISO jail stacks', (run / 'shutdown-diagnostics.txt').read_text())
            events.append('stop')
            return 'qemu-sigkill'
        with patch.object(dev, 'shell', side_effect=shell):
            dev.force_vm(self.directory, run, 'old worker shutdown stalled', stop)
        self.assertEqual(len(events), 3)
        self.assertEqual(events[-1], 'stop')

    def test_worker_uses_remaining_down_deadline_and_does_not_repeat_parent_stop(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        (self.directory / 'shutdown-request.json').write_text(json.dumps(dict(created=0, deadline=30,
            worker=self.state['owner'], run_dir=str(run), requester='99 start')))
        c = MagicMock()
        with patch.object(dev.time, 'monotonic', return_value=25), \
                patch.object(harness, 'owner_alive', return_value=True):
            self.assertTrue(dev.shutdown_vm(c, self.directory, run))
        self.assertEqual(c.expect.call_args.args[1], 5)
        dev.shutdown_record(run, dict(mode='forced', complete=True, stage='complete'))
        c.reset_mock()
        with patch.object(dev, 'shell') as shell:
            self.assertFalse(dev.shutdown_vm(c, self.directory, run))
        c.send.assert_not_called()
        shell.assert_not_called()

    def test_worker_records_forced_phase_even_when_run_returns_nonzero(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        dev.shutdown_record(run, dict(mode='forced', complete=True, stage='complete'))
        with patch.object(harness, 'run', return_value=1), patch.object(harness, 'lstart', return_value='start'), \
                patch.object(dev.signal, 'signal'):
            self.assertEqual(dev.worker(self.args, harness), 1)
        self.assertEqual(json.loads((self.directory / 'state.json').read_text())['phase'], 'forced')

    def test_login_launch_deadline_overrides_long_wait_and_does_not_reset(self):
        results = self.root / 'results.log'
        results.write_bytes(b'S24-PAD-LOGIN-START seconds=240\r\nS24-DEV-WAIT seconds=900\r\n')
        channel = Channel(str(results), None)
        terminal = dev.TerminalStream(self.root / 'terminal.txt')
        try:
            # Epoch zero is launch/receipt. Re-reading either persistent marker
            # cannot renew the cap, even if the guest loop makes no progress.
            clock = [0]
            c = MagicMock(buf=b'', pos=0)
            ticks = iter([200, 243])
            c.pump.side_effect = lambda _: clock.__setitem__(0, next(ticks))
            with patch.object(dev.time, 'monotonic', side_effect=lambda: clock[0]):
                with self.assertRaisesRegex(TimeoutError, 'readiness deadline'):
                    dev.wait_ready(c, channel, terminal, 1800)
            self.assertEqual(c.pump.call_count, 2)
        finally:
            channel.close()
            terminal.close()

    def test_readiness_arriving_after_login_deadline_is_rejected(self):
        channel = MagicMock(buf=b'S24-PAD-LOGIN-START seconds=240\n')
        console = MagicMock(buf=b'', pos=0)
        console.pump.side_effect = lambda _: setattr(channel, 'buf', channel.buf + b'S24-DEV-READY\n')
        with patch.object(dev.time, 'monotonic', side_effect=[0, 0, 0, 243]):
            with self.assertRaisesRegex(TimeoutError, 'readiness deadline'):
                dev.wait_ready(console, channel, MagicMock(), 1800)

    def test_failed_start_uses_remaining_cleanup_budget(self):
        c = MagicMock(buf=b'', pos=0)
        with patch.object(dev.time, 'monotonic', side_effect=[29, 30]), \
                patch.object(dev, 'shell') as shell, patch.object(dev, 'wait_for_exit') as wait:
            dev.stop_failed_start(self.directory, c, MagicMock(), MagicMock(), deadline=30)
        self.assertEqual(shell.call_args.kwargs['timeout'], 1)
        self.assertEqual(wait.call_args.kwargs['timeout'], 0)

    def test_dev_boot_wiring_uses_existing_runner_without_scheduled_launch(self):
        firmware = self.root / 'firmware'
        firmware.mkdir()
        for name in ('mini-syscore.elf', 'SceSysAvControl.elf'):
            (firmware / name).write_text('authored firmware fixture')
        image = self.root / 'image.qcow2'
        image.touch()
        argv = ['syscore', '--out', str(self.root), 'dev', 'up', '--label', 'dev1',
                '--title-app', str(self.app), '--lnc-kick', str(self.kick),
                '--image', str(image), '--firmware', str(firmware)]
        with patch.object(harness.sys, 'argv', argv), patch.object(dev, 'main', return_value=0) as main:
            harness.main()
        a = main.call_args.args[0]
        a.dev_worker, a.dev_directory = True, str(self.directory)
        transcript = ('=== teardown ===\nteardown-left=0\nteardown-status=0\n'
                      '=== trace ===\n=== end ===\n')
        with patch.object(harness, 'Console') as create, patch.object(harness, 'Channel') as channel, \
                patch.object(harness, 'make_guest_iso'), patch.object(harness, 'retail_drives', return_value=[]), \
                patch.object(harness, 'lstart', return_value='start'), patch.object(dev, 'wait_for_exit') as wait, \
                patch.object(dev, 'wait_ready', return_value=True) as ready:
            c = create.return_value
            c.p.pid = 20
            c.expect.return_value = re.search(rb'(\d+)', b'0')
            channel.return_value.buf = transcript.encode()
            channel.return_value.pos = 0
            self.assertEqual(harness._run(a), 0)
            ready.assert_called_once()
            wait.assert_called_once()
            command = create.call_args.args[0]
            self.assertIn('-fsdev', command)
            self.assertIn(f'local,id=devTMPS10071,path={self.app},security_model=none,readonly=on', command)
            self.assertEqual(create.call_args.kwargs['env']['RESULTS_CONTROL'], str(self.directory / 'control.sock'))
            self.assertEqual(create.call_args.kwargs['env']['MEM'], os.environ.get('MEM', '8G'))
        config = Path(a.out, 'runs/dev1/iso/s24.conf').read_text()
        self.assertIn('DEV=1\n', config)
        self.assertTrue(Path(a.out, 'runs/dev1/iso/dev-guest.sh').is_file())
        self.assertEqual(json.loads((self.directory / 'state.json').read_text())['phase'], 'ready')

        # A guest failure without READY still follows the normal clean poweroff
        # path, records failure and returns nonzero; no readiness timeout first.
        a.label = 'dev-failed'
        a.pad_module = self.root / 's24_pad_test.ko'
        a.pad_module.write_bytes(b'authored pad module fixture')
        a.pad_login = True
        a.wait = 900
        dev.update_state(self.directory, phase='booting')
        with patch.object(harness, 'Console') as create, patch.object(harness, 'Channel') as channel, \
                patch.object(harness, 'make_guest_iso'), patch.object(harness, 'retail_drives', return_value=[]), \
                patch.object(harness, 'lstart', return_value='start'), \
                patch.object(dev, 'wait_for_exit') as wait, patch.object(dev, 'wait_ready', return_value=False):
            c = create.return_value
            c.p.pid = 20
            c.expect.return_value = re.search(rb'(\d+)', b'1')
            channel.return_value.buf = transcript.encode()
            channel.return_value.pos = 0
            self.assertEqual(harness._run(a), 1)
            self.assertEqual(wait.call_args.kwargs['timeout'], 30)
            c.send.assert_any_call('poweroff\r', timeout=5)
            c.wait_exit.assert_called_once()

        self.assertEqual(json.loads((self.directory / 'state.json').read_text())['phase'], 'booting')
        config = Path(a.out, 'runs/dev-failed/iso/s24.conf').read_text()
        self.assertIn('PAD_LOGIN_BUDGET=900\n', config)

        # A poweroff stall runs the diagnostic/forced path once; the outer
        # recovery handler must not start another poweroff window.
        a.label, a.pad_module, a.pad_login = 'dev-forced', None, False
        with patch.object(harness, 'Console') as create, patch.object(harness, 'Channel') as channel, \
                patch.object(harness, 'make_guest_iso'), patch.object(harness, 'retail_drives', return_value=[]), \
                patch.object(harness, 'lstart', return_value='start'), \
                patch.object(dev, 'wait_for_exit'), patch.object(dev, 'wait_ready', return_value=True), \
                patch.object(dev, 'shell', return_value='jls/ps/procstat evidence\n') as diagnostics:
            c = create.return_value
            c.p.pid = 20
            c.p.poll.return_value = None
            def expect(pattern, timeout):
                if pattern == r'Uptime|Powering off|halted':
                    raise TimeoutError('Stopping jails: sony')
                return re.search(rb'(\d+)', b'0')
            c.expect.side_effect = expect
            channel.return_value.buf = transcript.encode()
            channel.return_value.pos = 0
            self.assertEqual(harness._run(a), 1)
            self.assertEqual(sum(call.args[0] == 'poweroff\r' for call in c.send.call_args_list), 1)
            diagnostics.assert_called_once()
        record = dev.shutdown_record(Path(a.out, 'runs/dev-forced'))
        self.assertEqual(record['mode'], 'forced')
        self.assertTrue(record['complete'])

        # An expired host gate deadline asks the guest to stop and powers off
        # too, rather than dropping straight into QEMU mux quit.
        a.label = 'dev-deadline'
        with patch.object(harness, 'Console') as create, patch.object(harness, 'Channel') as channel, \
                patch.object(harness, 'make_guest_iso'), patch.object(harness, 'retail_drives', return_value=[]), \
                patch.object(harness, 'lstart', return_value='start'), \
                patch.object(dev, 'wait_ready', side_effect=TimeoutError('gate deadline')), \
                patch.object(dev, 'stop_failed_start') as stop:
            c = create.return_value
            c.p.pid = 20
            c.elapsed.return_value = 1.0
            channel.return_value.buf = transcript.encode()
            channel.return_value.pos = 0
            self.assertEqual(harness._run(a), 1)
            stop.assert_called_once()
            c.send.assert_any_call('poweroff\r', timeout=5)
            c.wait_exit.assert_called_once()

    def test_qemu_socket_args_and_existing_second_serial(self):
        args = dev.qemu_args(Path('/private/tmp/dev'), self.state['apps'])
        self.assertIn('virtio-9p-pci,fsdev=devTMPS10071,mount_tag=devTMPS10071', args)
        self.assertNotIn('-drive', args)
        with self.assertRaises(ValueError):
            dev.qemu_args(Path('/tmp/with,comma'))
        with self.assertRaises(ValueError):
            dev.qemu_args(Path('/tmp/' + 'long' * 30))
        # Exercise run.sh with an executable argv recorder, never real QEMU.
        stub = self.root / 'qemu-stub'
        stub.write_text('#!/usr/bin/env python3\nimport json,sys\nprint(json.dumps(sys.argv[1:]))\n')
        stub.chmod(0o755)
        result = subprocess.run(['sh', str(Path(harness.REPO, 'tools/qemu/run.sh')), *args],
            capture_output=True, text=True, check=True, env=dict(os.environ, QEMU=str(stub),
                RESULTS='/private/results', RESULTS_CONTROL='/private/control.sock', ACCEL='tcg'))
        argv = json.loads(result.stdout)
        self.assertIn('socket,id=results,path=/private/control.sock,server=on,wait=off,logfile=/private/results', argv)
        self.assertEqual(argv.count('-serial'), 2)

    def test_serial_checks_unique_completion_and_errors(self):
        fake = MagicMock()
        fake.__enter__.return_value = fake
        fake.recv.side_effect = [b'\nDEV-stale:0\npartial', b'\nDEV-fixture:0\n']
        with patch.object(dev.socket, 'socket', return_value=fake), patch.object(
                dev.secrets, 'token_hex', return_value='fixture'), patch.object(dev.time, 'sleep'):
            self.assertIn('partial', dev.shell(self.directory, "echo 'quoted'"))
        wire = b''.join(call.args[0] for call in fake.sendall.call_args_list)
        body = dev.base64.b64decode(wire.split(b'echo ', 1)[1].split(b' |', 1)[0])
        self.assertIn(b'timeout --foreground -k 2 180 sh -c ', body)
        self.assertIn(b'DEV-fixture:%s', body)
        fake.recv.side_effect = [b'\nDEV-fixture:6\n']
        with patch.object(dev.socket, 'socket', return_value=fake), patch.object(
                dev.secrets, 'token_hex', return_value='fixture'), patch.object(dev.time, 'sleep'):
            with self.assertRaisesRegex(RuntimeError, 'failed \\(6\\)'):
                dev.shell(self.directory, 'false')

    def test_serial_timeouts_preserve_step_output_and_release_operation(self):
        fake = MagicMock()
        fake.__enter__.return_value = fake
        fake.recv.side_effect = [b'dev-step stop entering\nLNCKICK failed\n', TimeoutError()]
        with patch.object(dev.socket, 'socket', return_value=fake), patch.object(dev.time, 'sleep'):
            with dev.operation(self.directory), self.assertRaisesRegex(TimeoutError, 'LNCKICK failed'):
                dev.shell(self.directory, 'deploy', timeout=1)
            with dev.operation(self.directory):
                pass
        # The same absolute budget covers connection and UART transmission.
        with patch.object(dev.socket, 'socket', return_value=fake), patch.object(
                dev.time, 'monotonic', side_effect=[0, 0, 2]), patch.object(dev.time, 'sleep'):
            with self.assertRaisesRegex(TimeoutError, 'timed out'):
                dev.shell(self.directory, 'deploy', timeout=1)

    def test_down_cancels_startup_without_a_control_socket(self):
        for phase in ('booting', 'preparing-module'):
            with self.subTest(phase=phase):
                if not self.directory.exists():
                    self.directory.mkdir()
                state = self.state | dict(phase=phase, qemu_owner='' if phase == 'booting' else '20 start')
                (self.directory / 'state.json').write_text(json.dumps(state))
                alive = {'10 start': True, '20 start': phase == 'preparing-module'}
                def terminate(pid, sig):
                    self.assertEqual((pid, sig), (10, dev.signal.SIGTERM))
                    alive.update({'10 start': False, '20 start': False})
                    dev.update_state(self.directory, phase='stopped', qemu_owner='')
                with patch.object(harness, 'owner_alive', side_effect=lambda o: alive.get(o, False)), \
                        patch.object(dev.os, 'kill', side_effect=terminate), patch.object(dev, 'shell') as shell:
                    self.assertEqual(dev.down(self.args, harness), 0)
                shell.assert_not_called()

    def test_cancelled_private_lock_wait_closes_fd_and_stops_worker(self):
        held = harness.Lock(dev=True)
        def run(args):
            with held:
                self.fail('cancelled lock was acquired')
        with patch.object(harness, 'run', side_effect=run), patch.object(harness, 'PRIVATE_LOCK', True), \
                patch.object(dev.fcntl, 'flock', side_effect=[None, dev.DevStopRequested('startup cancelled')]), \
                patch.object(dev.signal, 'signal'):
            self.assertEqual(dev.worker(self.args, harness), 0)
        self.assertTrue(held.private.closed)
        self.assertEqual(json.loads((self.directory / 'state.json').read_text())['phase'], 'stopped')

    def test_worker_can_be_cancelled_while_waiting_for_owner_publication(self):
        handlers = {}
        def install(sig, handler):
            handlers[sig] = handler
        def waiting(fd, flags):
            handlers[dev.signal.SIGTERM](dev.signal.SIGTERM, None)
        with patch.object(dev.signal, 'signal', side_effect=install), \
                patch.object(dev.fcntl, 'flock', side_effect=waiting), \
                patch.object(harness, 'run') as run:
            self.assertEqual(dev.worker(self.args, harness), 0)
        run.assert_not_called()
        self.assertEqual(json.loads((self.directory / 'state.json').read_text())['phase'], 'stopped')

    def test_cancelled_module_preparation_quits_vm_before_worker_stops(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        module = run / 'orbis.ko'
        module.write_bytes(b'authored module')
        c = MagicMock()
        c.p.pid = 20
        c.p.poll.return_value = 0
        c.expect.side_effect = dev.DevStopRequested('startup cancelled')
        def prepare(args):
            return harness.prepare_module(run / 'base.qcow2', run / 'guest.iso', run, module,
                                          dev_directory=self.directory)
        with patch.object(harness, 'run', side_effect=prepare), patch.object(harness, 'Console', return_value=c), \
                patch.object(harness.subprocess, 'run'), patch.object(dev.signal, 'signal'):
            self.assertEqual(dev.worker(self.args, harness), 0)
        c.quit.assert_called_once()
        state = json.loads((self.directory / 'state.json').read_text())
        self.assertEqual(state['phase'], 'stopped')
        self.assertEqual(state['qemu_owner'], '')

    def test_failed_down_always_removes_request_even_when_interrupted(self):
        request = self.directory / 'shutdown-request.json'
        for error in (TimeoutError('fixture'), RuntimeError('fixture'), KeyboardInterrupt()):
            request.write_text('{}')
            with patch.object(dev, '_down_session', side_effect=error):
                with self.assertRaises(type(error)):
                    dev.down(self.args, harness)
            self.assertFalse(request.exists())

    def test_stale_shutdown_requests_do_not_shorten_a_new_clean_window(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        valid = dict(created=0, deadline=30, worker=self.state['owner'], run_dir=str(run), requester='99 start')
        cases = [valid | dict(deadline=20), valid | dict(worker='old worker'),
                 valid | dict(run_dir='/old/run'), valid | dict(requester='dead caller')]
        for request in cases:
            with self.subTest(request=request):
                (self.directory / 'shutdown-request.json').write_text(json.dumps(request))
                (run / 'shutdown.json').unlink(missing_ok=True)
                c = MagicMock()
                with patch.object(dev.time, 'monotonic', return_value=25), \
                        patch.object(harness, 'owner_alive', side_effect=lambda o: o != 'dead caller'):
                    self.assertTrue(dev.shutdown_vm(c, self.directory, run))
                self.assertEqual(c.expect.call_args.args[1], 30)

    def test_live_down_with_expired_window_does_not_receive_another_clean_window(self):
        run = Path(self.state['run_dir'])
        run.mkdir(parents=True)
        request = dict(created=0, deadline=30, worker=self.state['owner'], run_dir=str(run), requester='99 start')
        (self.directory / 'shutdown-request.json').write_text(json.dumps(request))
        c = MagicMock()
        c.p.poll.return_value = None
        with dev.operation(self.directory), patch.object(dev.time, 'monotonic', return_value=31), \
                patch.object(harness, 'owner_alive', return_value=True), \
                patch.object(dev, 'shell', return_value='diagnostics'):
            self.assertFalse(dev.shutdown_vm(c, self.directory, run))
        c.send.assert_called_once_with('\x01x', timeout=1)

    def test_share_guard_resolves_symlinked_runs_before_any_deletion_or_write(self):
        before = {p.relative_to(self.app): p.read_bytes() for p in self.app.rglob('*') if p.is_file()}
        runs = self.root / 'runs'
        for parent_link in (False, True):
            with self.subTest(parent_link=parent_link):
                if runs.is_symlink():
                    runs.unlink()
                elif runs.exists():
                    shutil.rmtree(runs)
                if parent_link:
                    runs.symlink_to(self.app, target_is_directory=True)
                else:
                    runs.mkdir()
                    (runs / 'victim').symlink_to(self.app, target_is_directory=True)
                args = argparse.Namespace(out=str(self.root), label='victim', wait=900,
                    launch='mini', prog=None, pre=[], share_app=[self.app], dev_worker=True)
                with patch.object(harness.shutil, 'rmtree') as remove, patch.object(harness, 'Console') as boot:
                    with self.assertRaisesRegex(ValueError, 'run directory'):
                        harness._run(args)
                    remove.assert_not_called()
                    boot.assert_not_called()
                self.assertEqual(before, {p.relative_to(self.app): p.read_bytes()
                                          for p in self.app.rglob('*') if p.is_file()})

    def test_interrupted_wire_never_poisons_the_persistent_shell_parser(self):
        fake = MagicMock()
        fake.__enter__.return_value = fake
        fake.recv.return_value = b'\nDEV-fixture:0\n'
        with patch.object(dev.socket, 'socket', return_value=fake), \
                patch.object(dev.secrets, 'token_hex', return_value='fixture'), patch.object(dev.time, 'sleep'):
            dev.shell(self.directory, "printf '%s' \"a ' b\"")
        wire = b''.join(c.args[0] for c in fake.sendall.call_args_list)
        self.assertNotIn(b"'", wire)
        self.assertNotIn(b'"', wire)
        decoder = self.root / 'base64'
        decoder.write_text('#!' + dev.sys.executable + '\nimport base64,sys\n'
                           'assert sys.argv[1:] == ["-d"]\n'
                           'sys.stdout.buffer.write(base64.b64decode(sys.stdin.buffer.read()))\n')
        decoder.chmod(0o755)
        timer = self.root / 'timeout'
        timer.write_text('#!/bin/sh\nshift 4\nexec "$@"\n')
        timer.chmod(0o755)
        # The complete next command must parse at every truncation boundary:
        # mid-word, mid-payload, after a pipe and inside the final sh token.
        points = {0, 2, 5, 10, len(wire)//2, len(wire)-1, len(wire)-2,
                  *(i+1 for i,b in enumerate(wire) if b == ord('|'))}
        for cut in sorted(points):
            with self.subTest(cut=cut):
                result = subprocess.run(['sh'], input=wire[:cut] + wire + b'exit\n',
                    capture_output=True, timeout=5, env=dict(os.environ,
                    PATH=str(self.root) + os.pathsep + os.environ['PATH']))
                self.assertIn(b'DEV-fixture:0', result.stdout, result.stderr)

        # Model both interruption types after several bytes have reached COM2.
        for error in (KeyboardInterrupt(), TimeoutError('send')):
            fake.sendall.reset_mock()
            fake.sendall.side_effect = [None] * 12 + [error]
            with patch.object(dev.socket, 'socket', return_value=fake), patch.object(dev.time, 'sleep'):
                with self.assertRaises(type(error)):
                    dev.shell(self.directory, 'echo next')
            prefix = b''.join(c.args[0] for c in fake.sendall.call_args_list[:-1])
            result = subprocess.run(['sh'], input=prefix + wire + b'exit\n',
                capture_output=True, timeout=5, env=dict(os.environ,
                PATH=str(self.root) + os.pathsep + os.environ['PATH']))
            self.assertIn(b'DEV-fixture:0', result.stdout, result.stderr)


class DevGuest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.bin = self.root / 'bin'
        self.bin.mkdir()
        self.r = self.root / 'results'
        self.r.mkdir()
        (self.r / 'dev-titles').write_text('TMPS10071\n')
        self.j = self.root / 'sony'
        target = self.j / 'system_ex/app/TMPS10071'
        target.mkdir(parents=True)
        package(target, 'TMPS10071')
        (self.j / 'lnc_kick').mkdir()
        commands = {
            'jls': 'echo 42',
            'sysctl': '''echo "sysctl $*" >> "$R/calls"
case "$*" in
"-n debug.s24_pad.control")
    if [ -f "$R/pad-state" ] && [ -z "${PAD_ATTACHED:-}" ]; then
        echo "$(cat "$R/pad-state"):1000"
    else
        echo "42:${PAD_ATTACHED:-1}:00000000:1000"
    fi ;;
*00004000)
    [ "${PAD_FAIL:-0}" = 0 ] || exit 5
    if [ "${PAD_BLOCK_HOLD:-0}" = 1 ]; then
        while :; do echo 'child held 00004000' >> "$R/calls"; /bin/sleep 0.01; done
    fi ;;
*00000000)
    [ "${PAD_FAIL_NEUTRAL:-0}" = 0 ] || exit 5
    if [ -f "$R/fail-neutral-count" ] && grep -q '00004000' "$R/calls"; then
        remaining=$(cat "$R/fail-neutral-count")
        if [ "$remaining" -gt 0 ]; then
            echo "$((remaining - 1))" > "$R/fail-neutral-count"; exit 5
        fi
    fi
    if [ -f "$R/fail-neutral-once" ]; then
        # Fail on cancellation, after the job's initial attach succeeds.
        if grep -q '00004000' "$R/calls"; then rm -f "$R/fail-neutral-once"; exit 5; fi
    fi ;;
esac
case "$*" in
"-n debug.s24_pad.control="*) echo "${2#*=}" > "$R/pad-state" ;;
esac''',
            'cat': '''if [ "$*" = /dev/sndstat ]; then
    echo 'authored channel underruns 3'
else
    exec /bin/cat "$@"
fi''',
            'ps': '''if [ "$1" = -ww ]; then
    # Authored command-line fixture: never inspect host processes with ps.
    if [ -n "${PAD_PROCESS_ARGS:-}" ]; then
        echo "$PAD_PROCESS_ARGS"
    else
        read -r pid token < "$R/dev-pad.pid" || exit 1
        echo "sh /mnt/dev-guest.sh pad-worker $token"
    fi
elif [ "$1" = -ax ]; then
    echo '42 123 Mon Nov 2 12:00:00 2026 eboot.bin'
    echo '42 124 Mon Nov 2 12:00:00 2026 eboot.bin'
    echo '99 125 Mon Nov 2 12:00:00 2026 eboot.bin'
    echo '42 126 Mon Nov 2 12:00:00 2026 SceSysCore.elf'
else
    echo "${PID_JID:-42} 123 Mon Nov 2 12:00:00 ${PID_YEAR:-2026} ${PID_COMM:-eboot.bin}"
fi''',
            'kill': '''echo "native-kill $*" >> "$R/calls"
[ "${KILL_RC:-0}" = 0 ] || exit "$KILL_RC"
touch "$R/title-signalled"''',
            'timeout': '''case $1 in
--foreground) shift 4 ;;
-k) shift 3 ;;
-s)
    [ "$2" = INT ] && [ "$3" = -k ] && [ "$4" = 2 ] || exit 99
    echo "observer-timeout $*" >> "$R/calls"
    shift 5 ;;
*) exit 99 ;;
esac
exec "$@"''',
            'dtrace': '''echo "dtrace $*" >> "$R/calls"
[ "$#" = 8 ] && [ "$8" = 42 ] || exit 99
if [ "${OBSERVER_FAIL:-0}" = 1 ]; then echo 'authored compile error' >&2; exit 2; fi
[ "${OBSERVER_BEGIN:-1}" = 0 ] || echo S24-DEV-OBSERVER-BEGIN
echo 'authored observer diagnostic' >&2
while [ ! -f "$R/observer-release" ]; do /bin/sleep 0.01; done
[ "${OBSERVER_END:-1}" = 0 ] || echo S24-DEV-OBSERVER-END
exit "${OBSERVER_RC:-0}"''',
            'sleep': 'exec /bin/sleep 0.01',
            'mount': '''echo "mount $*" >> "$R/calls"
if [ "$*" = -p ]; then
    [ "${MOUNT_TABLE_RC:-0}" = 0 ] || exit "$MOUNT_TABLE_RC"
    [ ! -f "$R/mounts" ] || cat "$R/mounts"
    exit 0
fi
[ "${HANG_STEP:-}" != mount ] || exec /bin/sleep 30
[ "${MOUNT_RC:-0}" = 0 ] || exit "$MOUNT_RC"
for target do :; done
if [ "$2" = nullfs ]; then
    [ "${TROPHY_MOUNT_RC:-0}" = 0 ] || exit "$TROPHY_MOUNT_RC"
    printf '/var/empty %s nullfs ro 0 0\\n' "$target" >> "$R/mounts"
    exit 0
fi
printf 'devTMPS10071 %s p9fs ro 0 0\\n' "$target" >> "$R/mounts"
mkdir -p "$target/sce_sys"
touch "$target/eboot.bin" "$target/sce_sys/param.sfo"''',
            'umount': '''echo "umount $*" >> "$R/calls"
[ "${HANG_STEP:-}" != unmount ] || exec /bin/sleep 30
[ "${UMOUNT_RC:-0}" = 0 ] || exit "$UMOUNT_RC"
if [ -f "$R/mounts" ]; then
    awk -v p="$1" '$2 != p' "$R/mounts" > "$R/mounts-next" || exit 1
    mv -f "$R/mounts-next" "$R/mounts"
fi''',
            'stat': '''[ "$1" = -f ] && [ "$2" = %HT ] && [ "$#" = 3 ] || exit 99
echo "stat $*" >> "$R/calls"
[ "${HANG_STEP:-}" != trophy-type ] || exec /bin/sleep 30
[ "$LC_ALL" = C ] || exit 99
if [ -n "${TROPHY_LOOKUP_ERROR:-}" ]; then
    echo "stat: $3: lstat: $TROPHY_LOOKUP_ERROR" >&2
    exit 1
fi
if [ -L "$3" ]; then echo 'Symbolic Link'
elif [ -d "$3" ]; then echo Directory
elif [ -e "$3" ]; then echo 'Regular File'
else
    echo "stat: $3: lstat: No such file or directory" >&2
    exit 1
fi''',
            'jexec': '''[ "$*" = '-d /lnc_kick sony /lnc_kick/eboot.bin' ] || exit 99
action=$(cat "$J/lnc_kick/action")
echo "$action $(cat "$J/lnc_kick/title_id")" >> "$R/calls"
if [ "${HANG_STEP:-}" = "$action" ]; then
    [ "${EXIT_THEN_HANG:-0}" = 0 ] || echo 'LNCKICK exit status 0x0000000000000006'
    exec /bin/sleep 30
fi
if [ "$action" = stop ]; then
    if [ "${FORCE_STATE:-0}" = 1 ]; then
        echo 'LNCKICK sceLncUtilForceKillApp return 0x0000000080aa0003'
        echo 'LNCKICK dev stop state retries exhausted 0x0000000000000005'
        echo 'LNCKICK exit status 0x0000000000000006'
        exit 6
    fi
    [ "${OLD_HELPER:-0}" = 1 ] || echo 'LNCKICK dev stop complete 0x0'
    echo 'LNCKICK exit status 0x0000000000000000'
    exit "${STOP_RC:-0}"
fi
if [ "$action" = probe ]; then
    [ "$(cat "$J/lnc_kick/pids")" = "$(printf '123\\n124')" ] || exit 99
    [ "${PROBE_RC:-0}" = 0 ] || exit "$PROBE_RC"
    if [ "${PROBE_ABSENT:-0}" = 1 ]; then
        echo 'LNCKICK dev probe absent 0x0000000000000000'
    else
        echo 'LNCKICK dev fallback app id 0x0000000060001907'
        [ "${PROBE_MISSING:-0}" = 1 ] || echo 'LNCKICK dev fallback target pid 0x000000000000007b'
        [ "${PROBE_DUPLICATE:-0}" = 0 ] || echo 'LNCKICK dev fallback target pid 0x000000000000007c'
        echo 'LNCKICK dev probe complete 0x0000000000000000'
    fi
    echo 'LNCKICK exit status 0x0000000000000000'
    exit 0
fi
if [ "$action" = absent ]; then
    [ "${PROBE_ABSENT:-0}" = 1 ] || [ -f "$R/title-signalled" ] || exit 99
    [ "${ABSENT_RC:-0}" = 0 ] || exit "$ABSENT_RC"
    [ "${ABSENT_MARKER:-1}" = 0 ] || echo 'LNCKICK dev wait-absent complete 0x0000000000000000'
    echo 'LNCKICK exit status 0x0000000000000000'
    exit 0
fi
[ "${NO_EXIT_LOG:-0}" = 1 ] || echo 'LNCKICK exit status 0x0000000000000000'
exit "${LAUNCH_RC:-0}"''',
        }
        for name, body in commands.items():
            path = self.bin / name
            path.write_text('#!/bin/sh\n' + body + '\n')
            path.chmod(0o755)
        self.addCleanup(self.finish_observer)
        self.addCleanup(lambda: self.guest_command('pad-cancel'))

    def guest_command(self, *args, **env):
        if args == ('pad',):
            args = ('pad', dev.secrets.token_hex(8))
        return subprocess.run(['sh', str(Path(harness.HERE, 'syscore_dev_guest.sh')),
                               *args], capture_output=True, text=True,
            timeout=5, env=dict(os.environ, PATH=str(self.bin)+os.pathsep+os.environ['PATH'],
                               R=str(self.r), J=str(self.j), **env))

    def deploy(self, generation='deploy-abc', observer_seconds=None, **env):
        args = ['deploy', 'TMPS10071', generation]
        if observer_seconds is not None:
            args.append(str(observer_seconds))
        return self.guest_command(*args, **env)

    def finish_observer(self):
        (self.r / 'observer-release').touch()
        if (self.r / 'deploy-observer.pid').exists():
            result = self.guest_command('observer-wait')
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def run_pad(self, **env):
        result = self.guest_command('pad', **env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        token = result.stdout.split()[-1]
        deadline = time.monotonic() + 3
        while True:
            result = self.guest_command('pad-status', token)
            if 'pad-script-worker-rc=' in result.stdout:
                break
            self.assertLess(time.monotonic(), deadline, result.stdout)
            time.sleep(0.01)
        good = 'pad-script-worker-rc=0' in result.stdout
        return subprocess.CompletedProcess(result.args, 0 if good else 1, result.stdout, result.stderr)

    def test_pad_upload_runs_in_root_shell_and_reports_failures_with_neutral_cleanup(self):
        steps = pad_script.parse('0:attach,0:press:cross,0:release:cross', 1)
        data = pad_script.guest_script(steps).encode()
        encoded = base64.b64encode(gzip.compress(data)).decode()
        for mode, chunk in (('reset', encoded[:16]), ('append', encoded[16:])):
            result = self.guest_command('pad-source', mode, chunk)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.guest_command('pad-source', 'ready').returncode, 0)
        self.assertEqual((self.r / 'dev-pad.sh').read_bytes(), data)
        result = self.run_pad()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('buttons 00004000 rc 0', result.stdout)
        self.assertIn('pad-script-complete\n', result.stdout)
        self.assertIn('pad-script-worker-rc=0', result.stdout)
        self.assertTrue(pad_script.summarize(steps, result.stdout, '')['complete'])
        (self.r / 'calls').write_text('')
        result = self.run_pad(PAD_FAIL='1')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('buttons 00004000 rc 5', result.stdout)
        self.assertIn('pad-script-worker-rc=1', result.stdout)
        self.assertNotIn('pad-script-complete', result.stdout)
        self.assertTrue((self.r / 'calls').read_text().endswith(
            'sysctl -n debug.s24_pad.control=42:1:00000000\n'))

    def wait_for_pad(self, marker, path='dev-pad.journal'):
        deadline = time.monotonic() + 3
        while (not (self.r / path).exists() or marker not in (self.r / path).read_text()
               or marker.startswith('pad-script-worker-rc=') and (self.r / 'dev-pad.pid').exists()):
            self.assertLess(time.monotonic(), deadline, f'missing {marker} in {path}')
            time.sleep(0.01)

    def test_pad_cancel_kills_job_and_children_before_neutral_with_retry(self):
        steps = pad_script.parse('0:attach,0:press:cross,1:release:cross', 2)
        for retry, action in ((False, 'pad-cancel'), (True, 'pad-cancel'), (False, 'down')):
            with self.subTest(retry=retry, action=action):
                (self.r / 'calls').write_text('')
                (self.r / 'dev-pad.sh').write_text(pad_script.guest_script(steps))
                if retry:
                    (self.r / 'fail-neutral-once').touch()
                result = self.guest_command('pad', PAD_BLOCK_HOLD='1')
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.wait_for_pad('00004000', 'calls')
                pid = int((self.r / 'dev-pad.pid').read_text().split()[0])
                os.kill(pid, 0)
                result = self.guest_command(action)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('attempt 2' if retry else 'attempt 1', result.stdout)
                self.assertFalse((self.r / 'dev-pad.pid').exists())
                calls = (self.r / 'calls').read_text()
                self.assertTrue(calls.endswith('sysctl -n debug.s24_pad.control=42:1:00000000\n'), calls)
                time.sleep(0.05)
                self.assertEqual((self.r / 'calls').read_text(), calls, 'child input must stop before neutral')
                with self.assertRaises(ProcessLookupError):
                    os.kill(pid, 0)

    def test_running_pad_refuses_second_script_and_upload_without_stopping_first(self):
        steps = pad_script.parse('0:attach,0:press:cross,1:release:cross', 2)
        source = pad_script.guest_script(steps)
        (self.r / 'dev-pad.sh').write_text(source)
        self.assertEqual(self.guest_command('pad').returncode, 0)
        self.wait_for_pad('buttons 00004000 rc 0')
        pid = (self.r / 'dev-pad.pid').read_text()
        for args in (('pad',), ('pad-source', 'reset', 'bad')):
            result = self.guest_command(*args)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('previous pad job still running', result.stdout)
            self.assertEqual((self.r / 'dev-pad.pid').read_text(), pid)
            self.assertEqual((self.r / 'dev-pad.sh').read_text(), source)
            os.kill(int(pid.split()[0]), 0)
        self.assertEqual(self.guest_command('pad-cancel').returncode, 0)
        # Cancellation retires the PID: another script can start immediately.
        (self.r / 'dev-pad.sh').write_text(pad_script.guest_script(pad_script.parse('0:attach', 1)))
        self.assertEqual(self.run_pad().returncode, 0)

    def test_stale_pad_poll_and_cancel_do_not_affect_a_later_job(self):
        steps = pad_script.parse('0:attach,0:press:cross,1:release:cross', 2)
        (self.r / 'dev-pad.sh').write_text(pad_script.guest_script(steps))
        self.assertEqual(self.guest_command('pad').returncode, 0)
        self.wait_for_pad('buttons 00004000 rc 0')
        pid, token = (self.r / 'dev-pad.pid').read_text().split()
        pid = int(pid)
        result = self.guest_command('pad-status', token + '0')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('pad job replaced', result.stdout)
        calls = (self.r / 'calls').read_text()
        result = self.guest_command('pad-cancel', token + '0')
        self.assertEqual(result.returncode, 0)
        self.assertIn('left the later job alone', result.stdout)
        self.assertEqual((self.r / 'calls').read_text(), calls)
        os.kill(pid, 0)
        self.assertEqual(self.guest_command('pad-cancel').returncode, 0)

    def test_lost_pad_start_reply_cannot_cancel_replacement_between_locks(self):
        directory = self.root / 'dev'
        directory.mkdir()
        args = argparse.Namespace(out=self.root, script='0:attach', wait=1)
        replacement = 'fedcba9876543210'
        original_operation = dev.operation
        started = []
        replaced = []

        @contextmanager
        def operation(path):
            try:
                with original_operation(path):
                    yield
            finally:
                if started and not replaced:
                    # The startup lock has been released, but the failed host
                    # has not reacquired it for cleanup. Start a real guest job.
                    with original_operation(path):
                        self.wait_for_pad('pad-script-worker-rc=0')
                        steps = pad_script.parse('0:attach,0:press:cross,1:release:cross', 2)
                        (self.r / 'dev-pad.sh').write_text(pad_script.guest_script(steps))
                        result = self.guest_command('pad', replacement)
                        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                        self.wait_for_pad('buttons 00004000 rc 0')
                        replaced.append((self.r / 'dev-pad.pid').read_text())

        def transport(path, command, **kwargs):
            guest_args = command.split()[2:]
            result = self.guest_command(*guest_args)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            if guest_args[0] == 'pad':
                started.append(guest_args[1])
                raise TimeoutError('lost start reply')
            if guest_args[0] == 'pad-cancel':
                self.assertEqual(guest_args[1:], started)
                self.assertIn('left the later job alone', result.stdout)
            return result.stdout

        with patch.object(dev, 'read_state'), patch.object(dev, 'operation', operation), \
                patch.object(dev, 'shell', side_effect=transport):
            with self.assertRaisesRegex(TimeoutError, 'lost start reply'):
                dev.pad(args, harness)
        self.assertNotEqual(started[0], replacement)
        self.assertEqual((self.r / 'dev-pad.pid').read_text(), replaced[0])
        self.assertEqual((self.r / 'pad-state').read_text().strip(), '42:1:00004000')
        os.kill(int(replaced[0].split()[0]), 0)
        self.assertEqual(self.guest_command('pad-cancel', replacement).returncode, 0)

    def test_reused_pid_and_stale_record_never_signal_an_unrelated_group(self):
        source = Path(harness.HERE, 'syscore_dev_guest.sh').read_text().split('# Follow the jail-owned')[0]
        # Model PID reuse and a dead worker with command doubles. No host ps or
        # actual signal targets an unrelated process.
        for alive, args in ((True, '/usr/bin/unrelated'),
                            (True, 'sh /mnt/dev-guest.sh pad-worker fedcba'),
                            (False, 'sh /mnt/dev-guest.sh pad-worker abcdef')):
            for action in ('pad_idle', 'pad_cancel ""', 'pad_cancel abcdef'):
                with self.subTest(alive=alive, args=args, action=action):
                    (self.r / 'dev-pad.pid').write_text('12345 abcdef\n')
                    (self.r / 'signals').write_text('')
                    result = subprocess.run(['sh', '-c', source + '''
kill() { echo "$*" >> "$R/signals"; return "$PAD_KILL_RC"; }
pad_pid
if pad_running; then echo 'unrelated process counted as worker'; exit 99; fi
''' + action + '\n'], capture_output=True, text=True, timeout=5,
                        env=dict(os.environ, PATH=str(self.bin) + os.pathsep + os.environ['PATH'],
                                 R=str(self.r), J=str(self.j), PAD_PROCESS_ARGS=args,
                                 PAD_KILL_RC='0' if alive else '1'))
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertNotIn('KILL', (self.r / 'signals').read_text())
                    self.assertFalse((self.r / 'dev-pad.pid').exists())
        # An already-retired record cannot cause scoped cleanup to write input.
        calls = (self.r / 'calls').read_text()
        self.assertEqual(self.guest_command('pad-cancel', 'abcdef').returncode, 0)
        self.assertEqual((self.r / 'calls').read_text(), calls)

    def test_hostless_failed_release_retries_neutral_and_retires_record(self):
        steps = pad_script.parse('0:attach,0:press:cross,0:release:cross', 1)
        (self.r / 'dev-pad.sh').write_text(pad_script.guest_script(steps))
        # Release fails once, then the first worker cleanup write also fails.
        (self.r / 'fail-neutral-count').write_text('2\n')
        self.assertEqual(self.guest_command('pad').returncode, 0)
        # No guest control call after startup: cleanup must work hostlessly.
        self.wait_for_pad('pad-script-worker-rc=1')
        journal = (self.r / 'dev-pad.journal').read_text()
        self.assertIn('buttons 00004000 rc 0', journal)
        self.assertIn('buttons 00000000 rc 5', journal)
        self.assertIn('worker cleanup; neutral jid 42 attached 1 (attempt 2)', journal)
        self.assertNotIn('pad-script-complete', journal)
        self.assertEqual((self.r / 'pad-state').read_text().strip(), '42:1:00000000')
        self.assertFalse((self.r / 'dev-pad.pid').exists())

    def test_hostless_cleanup_failure_is_reported_and_preserves_original_status(self):
        for status in (0, 7):
            with self.subTest(status=status):
                (self.r / 'calls').write_text('')
                steps = pad_script.parse('0:attach,0:press:cross,0:release:cross', 1)
                source = pad_script.guest_script(steps)
                source = source.replace('pad_step 2 ', f'exit {status}\npad_step 2 ')
                (self.r / 'dev-pad.sh').write_text(source)
                (self.r / 'fail-neutral-count').write_text('3\n')
                result = self.guest_command('pad-worker', 'abcdef', JID='42', PAD_START='1000')
                self.assertEqual(result.returncode, status)
                self.assertIn('PAD NEUTRAL FAILED: buttons may still be held', result.stdout + result.stderr)
                self.assertIn(f'pad-script-worker-rc={status}', result.stdout)
                self.assertEqual((self.r / 'fail-neutral-count').read_text().strip(), '0')
                self.assertFalse((self.r / 'dev-pad.pid').exists())
                self.assertEqual(self.guest_command('pad-cancel').returncode, 0)

    def test_cancel_still_neutralizes_and_reports_a_job_that_does_not_stop(self):
        # Command double for a delayed kernel/reaper exit. Do not signal a real
        # unrelated process: only the pad functions see this kill replacement.
        source = Path(harness.HERE, 'syscore_dev_guest.sh').read_text().split('# Follow the jail-owned')[0]
        (self.r / 'dev-pad.pid').write_text('12345 abcdef\n')
        result = subprocess.run(['sh', '-c', source + '\nkill() { return 0; }\npad_cancel ""\n'],
            capture_output=True, text=True, timeout=5,
            env=dict(os.environ, PATH=str(self.bin) + os.pathsep + os.environ['PATH'],
                     R=str(self.r), J=str(self.j)))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('PAD CANCELLATION FAILED: job 12345 still running', result.stdout)
        self.assertTrue((self.r / 'calls').read_text().endswith('control=42:1:00000000\n'))
        self.assertTrue((self.r / 'dev-pad.pid').exists(), 'retain the PID while the job survives')
        (self.r / 'dev-pad.pid').unlink()

    def test_pad_finishes_neutral_without_host_polling_and_preserves_detached_cancel(self):
        for final in ('0:release:cross', '0:detach'):
            steps = pad_script.parse('0:attach,0:press:cross,' + final, 1)
            (self.r / 'dev-pad.sh').write_text(pad_script.guest_script(steps))
            self.assertEqual(self.guest_command('pad').returncode, 0)
            self.wait_for_pad('pad-script-worker-rc=0')
            self.assertFalse((self.r / 'dev-pad.pid').exists())
            self.assertTrue((self.r / 'calls').read_text().endswith(
                f'sysctl -n debug.s24_pad.control=42:{int(steps[-1]["attached"])}:00000000\n'))
        result = self.guest_command('pad-cancel', PAD_ATTACHED='0')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('attached 0', result.stdout)
        self.assertTrue((self.r / 'calls').read_text().endswith('control=42:0:00000000\n'))

    def test_cancel_neutral_failure_is_loud_retriable_and_down_still_requests_stop(self):
        for action in ('pad-cancel', 'down'):
            (self.r / 'calls').write_text('')
            result = self.guest_command(action, PAD_FAIL_NEUTRAL='1')
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('PAD NEUTRAL FAILED: buttons may still be held', result.stderr)
            self.assertEqual((self.r / 'calls').read_text().count('control=42:1:00000000'), 3)
        self.assertTrue((self.r / 'dev.stop').exists())
        self.assertEqual(self.guest_command('pad-cancel').returncode, 0)

    def test_audio_snapshots_only_when_enabled_and_before_launch_and_stop(self):
        result = self.guest_command('audio-snapshot', 'up', AUDIO='0')
        self.assertEqual(result.returncode, 0)
        self.assertFalse((self.r / 'dev-sndstat-up.txt').exists())
        self.assertFalse((self.r / 'calls').exists())
        result = self.guest_command('audio-snapshot', 'up', AUDIO='1')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('sysctl hw.snd.verbose=2', (self.r / 'calls').read_text())
        self.assertIn('underruns 3', (self.r / 'dev-sndstat-up.txt').read_text())
        result = self.deploy(AUDIO='1')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertLess(result.stdout.index('MEASURED sndstat launch'), result.stdout.index('dev-launched'))
        result = self.guest_command('audio-snapshot', 'logs', AUDIO='1')
        self.assertEqual(result.returncode, 0)
        self.assertIn('underruns 3', result.stdout)
        result = self.guest_command('down', AUDIO='1')
        self.assertEqual(result.returncode, 0)
        self.assertTrue((self.r / 'dev.stop').exists())
        self.assertIn('underruns 3', (self.r / 'dev-sndstat-down.txt').read_text())

    def test_guest_observer_duration_and_generation_are_bounded(self):
        for seconds in ('1801', '86400', '-1', 'bad'):
            with self.subTest(seconds=seconds):
                result = self.deploy(observer_seconds=seconds)
                self.assertNotEqual(result.returncode, 0)
        (self.r / 'deploy-observer.generation').write_text('deploy-new\n')
        self.assertNotEqual(self.guest_command('observer-status', 'deploy-old').returncode, 0)
        self.assertNotEqual(self.guest_command('observer-export', 'txt', 'deploy-old').returncode, 0)

    def test_long_observer_duration_is_accepted_by_guest(self):
        (self.r / 'deploy-observer.d').write_text('BEGIN { jail = $1; }\n')
        result = self.deploy(observer_seconds=1800)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('seconds=1800', result.stdout)
        self.assertIn('observer-timeout -s INT -k 2 1800 ', (self.r / 'calls').read_text())
        result = self.guest_command('observer-info')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertRegex(result.stdout, r'dev-observer deploy-abc 18[0-9]{2}')

    def test_observer_starts_before_launch_and_keeps_running_until_collected(self):
        source = b'BEGIN { jail = $1; }\n'
        encoded = base64.b64encode(gzip.compress(source)).decode()
        for mode, chunk in (('reset', encoded[:16]), ('append', encoded[16:])):
            result = self.guest_command('observer-source', mode, chunk)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.guest_command('observer-source', 'ready').returncode, 0)
        self.assertEqual((self.r / 'deploy-observer.d').read_bytes(), source)
        result = self.deploy(observer_seconds=30, OBSERVER_RC='124')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('dev-observer-started', result.stdout)
        self.assertFalse((self.r / 'deploy-observer.done').exists())
        program = (self.r / 'deploy-observer-run.d').read_text()
        self.assertTrue(program.startswith('BEGIN { printf("S24-DEV-OBSERVER-BEGIN\\n"); }\n'))
        self.assertIn(source.decode(), program)
        self.assertTrue(program.endswith('END { printf("S24-DEV-OBSERVER-END\\n"); }\n'))
        calls = (self.r / 'calls').read_text().splitlines()
        trace = f'dtrace -q -x bufsize=16m -x switchrate=50hz -s {self.r}/deploy-observer-run.d 42'
        self.assertLess(calls.index(trace), calls.index('launch TMPS10071'))
        self.assertIn('observer-timeout -s INT -k 2 30 ', '\n'.join(calls))
        (self.r / 'calls').write_text('')
        result = self.deploy('deploy-def')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('previous deploy observer still running', result.stdout)
        self.assertEqual((self.r / 'calls').read_text(), '')
        result = self.guest_command('observer-source', 'reset', encoded)
        self.assertNotEqual(result.returncode, 0)
        (self.r / 'observer-release').touch()
        result = self.guest_command('observer-wait')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('observer-dtrace-status=124', result.stdout)
        for part in ('txt', 'err'):
            result = self.guest_command('observer-export', part)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            encoded = result.stdout.split('S24-DEV-OBSERVER-DATA-BEGIN\n')[1].split(
                'S24-DEV-OBSERVER-DATA-END')[0]
            self.assertEqual(gzip.decompress(base64.b64decode(encoded)),
                             (self.r / f'deploy-observer.{part}').read_bytes())

    def test_requested_observer_without_begin_fails_before_launch(self):
        for env in (dict(OBSERVER_FAIL='1'), dict(OBSERVER_BEGIN='0')):
            with self.subTest(env=env):
                (self.r / 'deploy-observer.d').write_text('BEGIN { jail = $1; }\n')
                (self.r / 'calls').write_text('')
                result = self.deploy(observer_seconds=1, **env)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('BEGIN marker missing', result.stdout)
                self.assertNotIn('launch TMPS10071', (self.r / 'calls').read_text())
                self.finish_observer()

    def test_observer_collection_wait_is_bounded_even_if_the_process_stalls(self):
        (self.r / 'deploy-observer.d').write_text('BEGIN { jail = $1; }\n')
        self.assertEqual(self.deploy(observer_seconds=1).returncode, 0)
        (self.r / 'deploy-observer.deadline').write_text(str(int(time.time()) - 1) + '\n')
        result = self.guest_command('observer-wait')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('did not end within its deadline', result.stdout)

    def test_observer_done_marker_does_not_hide_a_surviving_child(self):
        child = subprocess.Popen(['/bin/sleep', '30'])
        def reap():
            child.terminate()
            child.wait(timeout=5)
        self.addCleanup(reap)
        (self.r / 'deploy-observer.done').touch()
        (self.r / 'deploy-observer.child-pid').write_text(str(child.pid) + '\n')
        result = self.deploy()
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('previous deploy observer still running', result.stdout)
        self.assertFalse((self.r / 'calls').exists())

    def test_shutdown_diagnostics_capture_each_jail_process_and_bound_hung_walks(self):
        (self.bin / 'ps').write_text('''#!/bin/sh
case "$*" in
'-axlww -J sony') echo 'sony processes 123 124' ;;
'-ax -J sony -o pid=') printf '123\\n124\\n' ;;
'-ax -o jid= -o pid=') printf '42 123\\n42 124\\n99 125\\n' ;;
*) exit 90 ;;
esac
''')
        procstat = self.bin / 'procstat'
        procstat.write_text('''#!/bin/sh
[ "$1" = -kk ] || exit 91
echo "kernel stack pid=$2"
[ "${HANG_PID:-}" != "$2" ] || exec /bin/sleep 30
''')
        procstat.chmod(0o755)
        for hang, numeric in (('', False), ('124', False), ('', True)):
            with self.subTest(hang=hang, numeric=numeric):
                if numeric:
                    (self.r / 'dev-jid').write_text('42\n')
                result = subprocess.run(['sh', str(Path(harness.HERE, 'syscore_dev_guest.sh')),
                    'shutdown-diagnostics'], capture_output=True, text=True, timeout=5,
                    env=dict(os.environ, PATH=str(self.bin) + os.pathsep + os.environ['PATH'],
                             R=str(self.r), HANG_PID=hang))
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('=== shutdown jls ===', result.stdout)
                self.assertIn('sony processes 123 124', result.stdout)
                for pid in ('123', '124'):
                    self.assertIn(f'=== shutdown procstat -kk {pid} ===', result.stdout)
                    self.assertIn(f'kernel stack pid={pid}', result.stdout)
                self.assertIn('shutdown-diagnostics-complete', result.stdout)
                self.assertNotIn('=== shutdown procstat -kk 125 ===', result.stdout)
                if hang:
                    self.assertIn('probe incomplete: 3s watchdog', result.stdout)

    def test_stop_share_mount_launch_sequence_and_repeated_deployment(self):
        for generation in ('deploy-abc', 'deploy-def'):
            result = self.deploy(generation)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('dev-launched TMPS10071', result.stdout)
            self.assertIn('dev-trophy-policy TMPS10071 no trophy directory', result.stdout)
            self.assertEqual((self.r / 'dev-trophy-type.txt').read_text(), 'absent\n')
        calls = (self.r / 'calls').read_text().splitlines()
        stop = calls.index('stop TMPS10071')
        install = next(i for i, call in enumerate(calls) if 'mount -t p9fs -o ro devTMPS10071' in call)
        launch = calls.index('launch TMPS10071')
        self.assertLess(stop, install)
        self.assertLess(install, launch)
        self.assertFalse(any('mount -t nullfs' in call for call in calls))
        self.assertIn(f'umount {self.j}/system_ex/app/TMPS10071', calls)

    def test_prepare_stops_without_launch_and_launch_requires_matching_generation(self):
        result = self.guest_command('deploy-prepare', 'TMPS10071', 'deploy-abc')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('dev-stopped TMPS10071', result.stdout)
        self.assertNotIn('dev-launched', result.stdout)
        self.assertNotIn('launch TMPS10071', (self.r / 'calls').read_text())
        for title, generation in (('TMPS10072', 'deploy-abc'), ('TMPS10071', 'deploy-old')):
            result = self.guest_command('deploy-launch', title, generation)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('deploy preparation mismatch', result.stdout)
        result = self.guest_command('deploy-launch', 'TMPS10071', 'deploy-abc')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('dev-launched TMPS10071', result.stdout)
        self.assertEqual((self.r / 'dev-active-title').read_text(), 'TMPS10071\n')
        self.assertFalse((self.r / 'dev-prepared').exists())
        result = self.guest_command('deploy-launch', 'TMPS10071', 'deploy-abc')
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual((self.r / 'calls').read_text().splitlines().count('launch TMPS10071'), 1)

    def test_trophy_policy_mounts_after_verify_and_unmounts_first_on_redeploy(self):
        target = self.j / 'system_ex/app/TMPS10071'
        (target / 'sce_sys/trophy').mkdir()
        marker = self.r / 'dev-trophy-TMPS10071'
        for generation in ('deploy-abc', 'deploy-def'):
            with self.subTest(generation=generation):
                (self.r / 'calls').write_text('')
                result = self.deploy(generation)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('dev-trophy-policy TMPS10071 sce_sys/trophy hidden (ADR-016)', result.stdout)
                self.assertTrue(marker.is_file())
                self.assertEqual((self.r / 'dev-trophy-type.txt').read_text(), 'directory\n')
                calls = (self.r / 'calls').read_text().splitlines()
                install = calls.index(f'mount -t p9fs -o ro devTMPS10071 {target}')
                trophy = calls.index(f'mount -t nullfs -o ro /var/empty {target}/sce_sys/trophy')
                launch = calls.index('launch TMPS10071')
                self.assertLess(install, trophy)
                self.assertLess(trophy, launch)
                self.assertLess(result.stdout.index('dev-step verify entering'),
                                result.stdout.index('dev-step trophy-type entering'))
                self.assertLess(result.stdout.index('dev-step trophy-type entering'),
                                result.stdout.index('dev-step trophy entering'))
                self.assertLess(result.stdout.index('dev-step trophy entering'),
                                result.stdout.index('dev-installed TMPS10071'))
                if generation == 'deploy-def':
                    unmount_trophy = calls.index(f'umount {target}/sce_sys/trophy')
                    unmount = calls.index(f'umount {target}')
                    self.assertLess(calls.index('stop TMPS10071'), unmount_trophy)
                    self.assertLess(unmount_trophy, unmount)
                    self.assertLess(unmount, install)

    def test_stale_trophy_overmount_without_marker_is_unmounted_before_target(self):
        target = self.j / 'system_ex/app/TMPS10071'
        (target / 'sce_sys/trophy').mkdir()
        (self.r / 'dev-mounted-TMPS10071').touch()
        (self.r / 'mounts').write_text(f'/var/empty {target}/sce_sys/trophy nullfs ro 0 0\n')
        self.assertFalse((self.r / 'dev-trophy-TMPS10071').exists())
        result = self.deploy()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = (self.r / 'calls').read_text().splitlines()
        query = calls.index('mount -p')
        trophy = calls.index(f'umount {target}/sce_sys/trophy')
        unmount = calls.index(f'umount {target}')
        install = calls.index(f'mount -t p9fs -o ro devTMPS10071 {target}')
        self.assertLess(calls.index('stop TMPS10071'), query)
        self.assertLess(query, trophy)
        self.assertLess(trophy, unmount)
        self.assertLess(unmount, install)

    def test_trophy_marker_does_not_authorize_unmount_of_an_unmounted_path(self):
        target = self.j / 'system_ex/app/TMPS10071'
        marker = self.r / 'dev-trophy-TMPS10071'
        marker.touch()
        (self.r / 'dev-mounted-TMPS10071').touch()
        (self.r / 'mounts').write_text(
            f'/var/empty {target}/sce_sys/trophy-old nullfs ro 0 0\n'
            f'{target}/sce_sys/trophy /unrelated nullfs ro 0 0\n')
        result = self.deploy()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = (self.r / 'calls').read_text().splitlines()
        self.assertNotIn(f'umount {target}/sce_sys/trophy', calls)
        self.assertIn(f'umount {target}', calls)
        self.assertFalse(marker.exists())

    def test_trophy_mount_table_error_stops_before_changing_mounts(self):
        result = self.deploy(MOUNT_TABLE_RC='1')
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = (self.r / 'calls').read_text()
        self.assertIn('mount -p', calls)
        self.assertNotIn('umount ', calls)
        self.assertNotIn('mount -t ', calls)
        self.assertNotIn('launch TMPS10071', calls)

    def test_regular_trophy_file_launches_without_overmount(self):
        target = self.j / 'system_ex/app/TMPS10071'
        (target / 'sce_sys/trophy').write_text('authored fixture')
        result = self.deploy()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((self.r / 'dev-trophy-type.txt').read_text(), 'other\n')
        self.assertIn('dev-trophy-policy TMPS10071 trophy path is not a directory', result.stdout)
        calls = (self.r / 'calls').read_text()
        self.assertNotIn('mount -t nullfs', calls)
        self.assertIn('launch TMPS10071', calls)

    def test_trophy_lookup_errors_fail_closed_before_launch(self):
        for message in ('Permission denied', 'Operation not permitted',
                        'Input/output error', 'Not a directory'):
            with self.subTest(message=message):
                (self.r / 'calls').write_text('')
                result = self.deploy(TROPHY_LOOKUP_ERROR=message)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('dev step trophy-type failed', result.stdout)
                self.assertIn(message, result.stdout)
                self.assertNotIn('dev-trophy-policy', result.stdout)
                self.assertNotIn('dev-installed', result.stdout)
                calls = (self.r / 'calls').read_text()
                self.assertNotIn('mount -t nullfs', calls)
                self.assertNotIn('launch TMPS10071', calls)

    def test_failed_trophy_mount_never_launches_or_marks_trophies_hidden(self):
        target = self.j / 'system_ex/app/TMPS10071'
        (target / 'sce_sys/trophy').mkdir()
        result = self.deploy(TROPHY_MOUNT_RC='1')
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = (self.r / 'calls').read_text().splitlines()
        self.assertIn(f'mount -t nullfs -o ro /var/empty {target}/sce_sys/trophy', calls)
        self.assertNotIn('launch TMPS10071', calls)
        self.assertIn('dev step trophy failed', result.stdout)
        self.assertNotIn('dev-installed', result.stdout)
        self.assertNotIn('sce_sys/trophy hidden', result.stdout)
        self.assertFalse((self.r / 'dev-trophy-TMPS10071').exists())
        self.assertTrue((self.r / 'dev-mounted-TMPS10071').is_file())

    def test_trophy_symlinks_are_refused_before_overmount_or_launch(self):
        trophy = self.j / 'system_ex/app/TMPS10071/sce_sys/trophy'
        for destination in (self.root, self.root / 'missing'):
            with self.subTest(destination=destination):
                trophy.symlink_to(destination, target_is_directory=True)
                (self.r / 'calls').write_text('')
                result = self.deploy()
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('unsafe trophy path', result.stdout)
                calls = (self.r / 'calls').read_text()
                self.assertNotIn('mount -t nullfs', calls)
                self.assertNotIn('launch TMPS10071', calls)
                trophy.unlink()

    def test_failed_stop_or_old_helper_never_mounts_or_launches(self):
        for index, env in enumerate((dict(STOP_RC='6'), dict(OLD_HELPER='1'),
                                    dict(STOP_RC='124'), dict(STOP_RC='137'))):
            with self.subTest(env=env):
                (self.r / 'calls').write_text('')
                result = self.deploy(f'deploy-{index}', **env)
                self.assertNotEqual(result.returncode, 0)
                calls = (self.r / 'calls').read_text()
                self.assertNotIn('mount -t p9fs', calls)
                self.assertNotIn('launch TMPS10071', calls)
                self.assertIn('stop failed' if index < 2 else 'stop timed out', result.stdout)

    def test_refused_force_kill_uses_verified_pid_and_waits_for_lnc_before_remount(self):
        for generation in ('deploy-a', 'deploy-b', 'deploy-c'):
            (self.r / 'calls').write_text('')
            (self.r / 'dev-mounted-TMPS10071').touch()
            result = self.deploy(generation, FORCE_STATE='1')
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('DEV-TOOL SHORTCUT: prison0 SIGKILL title=TMPS10071 app_id=0x0000000060001907 pid=123', result.stdout)
            calls = (self.r / 'calls').read_text().splitlines()
            kill = calls.index('native-kill -KILL 123')
            absent = calls.index('absent TMPS10071')
            unmount = next(i for i, c in enumerate(calls) if c.startswith('umount '))
            launch = calls.index('launch TMPS10071')
            self.assertLess(kill, absent)
            self.assertLess(absent, unmount)
            self.assertLess(unmount, launch)
            self.assertEqual(sum(c.startswith('native-kill ') for c in calls), 1)

    def test_natural_exit_during_fallback_probe_verifies_absence_without_signal(self):
        result = self.deploy(FORCE_STATE='1', PROBE_ABSENT='1')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = (self.r / 'calls').read_text()
        self.assertIn('absent TMPS10071', calls)
        self.assertNotIn('native-kill', calls)

    def test_fallback_identity_or_absence_failure_never_changes_mount(self):
        for extra in (dict(PROBE_RC='6'), dict(PROBE_MISSING='1'), dict(PROBE_DUPLICATE='1'),
                      dict(PID_JID='99'), dict(PID_COMM='SceShellCore.elf'), dict(PID_YEAR='2027'),
                      dict(KILL_RC='1'), dict(ABSENT_RC='6'), dict(ABSENT_MARKER='0')):
            with self.subTest(extra=extra):
                (self.r / 'calls').write_text('')
                result = self.deploy(FORCE_STATE='1', **extra)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                calls = (self.r / 'calls').read_text()
                self.assertNotIn('mount ', calls)
                self.assertNotIn('launch TMPS10071', calls)
                if any(k.startswith(('PID_', 'PROBE_')) for k in extra):
                    self.assertNotIn('native-kill', calls)

    def test_hung_kicker_and_exit_before_hung_teardown_return_and_allow_retry(self):
        for extra, message in (({}, 'timed out'), (dict(EXIT_THEN_HANG='1'), 'exited nonzero')):
            with self.subTest(extra=extra):
                (self.r / 'calls').write_text('')
                result = self.deploy(HANG_STEP='stop', **extra)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stdout)
                self.assertNotIn('mount -t', (self.r / 'calls').read_text())
                self.assertEqual(self.deploy().returncode, 0)

    def test_each_hung_mount_or_launch_step_is_bounded(self):
        for name in ('unmount', 'mount', 'trophy-type', 'launch'):
            with self.subTest(name=name):
                (self.r / 'calls').write_text('')
                (self.r / 'dev-mounted-TMPS10071').touch()
                result = self.deploy(HANG_STEP=name)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f'dev step {name} timed out', result.stdout)
                self.assertNotIn('dev-launched', result.stdout)
                if name != 'launch':
                    self.assertNotIn('launch TMPS10071', (self.r / 'calls').read_text())

    def test_failed_mount_unmount_or_launch_is_not_reported_as_success(self):
        for index, env in enumerate((dict(MOUNT_RC='1'), dict(UMOUNT_RC='1'), dict(LAUNCH_RC='5'),
                                    dict(NO_EXIT_LOG='1'))):
            with self.subTest(env=env):
                (self.r / 'calls').write_text('')
                (self.r / 'dev-mounted-TMPS10071').touch()
                result = self.deploy(f'deploy-{index}', **env)
                self.assertNotEqual(result.returncode, 0)
                self.assertNotIn('dev-launched', result.stdout)
                calls = (self.r / 'calls').read_text()
                self.assertIn('stop TMPS10071', calls)
                if index < 2:
                    self.assertNotIn('launch TMPS10071', calls)

    def test_home_and_pad_ready_once_and_wait_only_bounds_readiness(self):
        guest = Path(harness.HERE, 'syscore_guest.sh').read_text()
        loop = guest.split('t=0\ndev_ready=0\n', 1)[1].split('alive=0;', 1)[0]
        home = self.root / 'terminal.txt'
        home.write_text(harness.HOME_MARKER)
        loop = loop.replace('/var/log/orbis-sony-console.log', str(home))
        # The marker alone is not readiness: the script prints it before its EXIT
        # trap writes the final neutral sample, and pad-script.rc appears after.
        (self.r / 'pad-script.txt').write_text('pad-script-complete\n')
        prefix = '''set -u
dev_ready=0; t=0; DEV=1; WAIT=1; PAD_SCRIPT=1; NP_SNAPSHOT=0; P=999
DEV_TITLES=TMPS10071
sh() { :; }; kldload() { :; }; snap() { :; }; kill() { return 0; }
sleep() { [ "$t" -lt 2 ] || touch "$R/dev.stop"; }
'''
        result = subprocess.run(['sh', '-c', prefix + loop],
            capture_output=True, text=True, timeout=5, env=dict(os.environ, R=str(self.r)))
        self.assertNotIn('S24-DEV-READY', result.stdout)
        (self.r / 'dev.stop').unlink(missing_ok=True)
        # Use an already-completed pad child; no real timers, jail or processes.
        (self.r / 'pad-script.rc').write_text('0\n')
        result = subprocess.run(['sh', '-c', prefix + loop + '\necho elapsed=$t'],
            capture_output=True, text=True, timeout=5, env=dict(os.environ, R=str(self.r)))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.count('S24-DEV-READY'), 1)
        self.assertIn('elapsed=3', result.stdout)
        (self.r / 'dev.stop').unlink()
        (self.r / 'pad-script.rc').unlink()
        (self.r / 'pad-script.txt').write_text('pad-step failed\n')
        result = subprocess.run(['sh', '-c', prefix + loop], capture_output=True, text=True,
            timeout=5, env=dict(os.environ, R=str(self.r)))
        self.assertIn('readiness timed out', result.stdout)
        self.assertNotIn('S24-DEV-READY', result.stdout)

    def test_dead_pad_worker_fails_before_readiness_budget_and_skips_diagnostics(self):
        guest = Path(harness.HERE, 'syscore_guest.sh').read_text()
        # Execute the real observation/failure/cleanup path, substituting only
        # host doubles for jail/sysctl/DTrace. Slow diagnostics must never run.
        script = guest.split('t=0\ndev_ready=0\n', 1)[1]
        (self.r / 'pad-script.txt').write_text('pad-login failed: deadline waiting for event-watch\n')
        (self.r / 'pad-script.rc').write_text('1\n')
        (self.r / 'dt.txt').write_text('trace\n')
        (self.r / 'dt.err').touch()
        prefix = r'''set -u
dev_ready=0; t=0; DEV=1; WAIT=900; PAD_SCRIPT=1; NP_SNAPSHOT=0; P=999
PAD_PID=998; PAD_NATIVE_TRACE=0; OBSERVER=0; LAUNCH_TITLE=; D=997
DEV_TITLES=TMPS10071
sh() { :; }; kill() { return 1; }; wait() { return 1; }; sleep() { :; }
snap() { echo BAD-DIAGNOSTIC; }; np_snapshot() { echo BAD-DIAGNOSTIC; }
pad_cleanup() { :; }; jpids() { :; }; jexec() { :; }; b64encode() { cat; }; gzip() { cat; }
'''
        result = subprocess.run(['sh', '-c', prefix + script], capture_output=True, text=True,
            timeout=3, env=dict(os.environ, R=str(self.r)))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('S24-DEV-FAILED pad worker failed', result.stdout)
        self.assertIn('waited=0', result.stdout)
        self.assertIn('=== teardown ===', result.stdout)
        self.assertIn('=== end ===', result.stdout)
        self.assertNotIn('BAD-DIAGNOSTIC', result.stdout)
        self.assertNotIn('S24-DEV-READY', result.stdout)

    def test_clean_dev_shutdown_skips_retrospective_diagnostics_but_completes_teardown(self):
        guest = Path(harness.HERE, 'syscore_guest.sh').read_text()
        script = guest.split('alive=0;', 1)[1]
        (self.r / 'dt.txt').write_text('trace\n')
        (self.r / 'dt.err').touch()
        prefix = r'''set -u
alive=0; t=1; DEV=1; dev_failed=0; PAD_SCRIPT=0; PAD_NATIVE_TRACE=0
OBSERVER=0; LAUNCH_TITLE=; P=999; D=997
kill() { return 1; }; wait() { return 0; }; sleep() { :; }
snap() { echo BAD-DIAGNOSTIC; }; np_snapshot() { echo BAD-DIAGNOSTIC; }
pad_cleanup() { :; }; jpids() { :; }; jexec() { :; }; b64encode() { cat; }; gzip() { cat; }
'''
        result = subprocess.run(['sh', '-c', prefix + script], capture_output=True, text=True,
            timeout=3, env=dict(os.environ, R=str(self.r)))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('S24-DEV-SHUTDOWN skipping final diagnostics and database export', result.stdout)
        self.assertIn('teardown-left=0', result.stdout)
        self.assertIn('teardown-status=0', result.stdout)
        self.assertIn('=== end ===', result.stdout)
        self.assertNotIn('BAD-DIAGNOSTIC', result.stdout)
        for section in ('final', 'stacks', 'cores', 'system-ex-app', 'app_db_base64'):
            self.assertNotIn(f'=== {section} ===', result.stdout)

    def test_user_app_location_and_empty_system_ex_mountpoint(self):
        system = self.j / 'system_ex/app/TMPS10071'
        shutil.rmtree(system)
        system.mkdir()  # Seeded empty by the storage preparation, no payload.
        self.assertEqual(self.deploy().returncode, 0)
        self.assertIn(f'mount -t p9fs -o ro devTMPS10071 {system}', (self.r / 'calls').read_text())
        (system / 'eboot.bin').unlink()
        user = self.j / 'user/app/TMPS10071'
        package(user, 'TMPS10071')
        (self.r / 'calls').write_text('')
        self.assertEqual(self.deploy().returncode, 0)
        self.assertIn(f'mount -t p9fs -o ro devTMPS10071 {user}', (self.r / 'calls').read_text())
        (system / 'eboot.bin').touch()
        (self.r / 'calls').write_text('')
        self.assertNotEqual(self.deploy().returncode, 0)
        self.assertNotIn('stop ', (self.r / 'calls').read_text())

    def test_bad_generation_and_unmanaged_title_fail_before_copy(self):
        for generation in ('deploy-../../escape', 'bad'):
            self.assertNotEqual(self.deploy(generation).returncode, 0)
        (self.r / 'dev-titles').write_text('TMPS10072\n')
        self.assertNotEqual(self.deploy().returncode, 0)
        self.assertFalse((self.r / 'calls').exists())


if __name__ == '__main__':
    unittest.main()
