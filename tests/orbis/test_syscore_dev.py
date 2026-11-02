"""Light host-only persistent S24 lifecycle tests; never start QEMU or firmware."""
import argparse
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import MagicMock, patch

import syscore_dev as dev
import syscore_explore as harness
from test_syscore_storage import package
from smoke import Channel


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
        self.kick = self.root / 'eboot.bin'
        self.kick.write_bytes(bytes.fromhex('4f153d1d') +
                              b'authored dev stop complete\0sceLncUtilForceKillApp\0dev stop state retry\0'
                              b'dev fallback probe v1\0dev wait-absent complete\0')
        self.state = dict(version=2, owner='10 start', qemu_owner='20 start', phase='ready',
                          run_dir=str(self.root / 'runs/dev1'), apps={'TMPS10071': str(self.app)})
        (self.directory / 'state.json').write_text(json.dumps(self.state))
        self.args = argparse.Namespace(out=str(self.root), app_dir=self.app)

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
        self.assertEqual(shell.call_count, 1)
        command = shell.call_args.args[1]
        self.assertTrue(command.startswith('sh /mnt/dev-guest.sh deploy TMPS10071 deploy-'))
        self.assertNotIn('eboot.bin', command)
        generation = next(self.directory.glob('deploy-*'))
        self.assertEqual(sorted(p.name for p in generation.iterdir()), ['result.txt', 'source.json'])

    def test_deploy_refuses_new_ids_or_paths_and_records_guest_failure(self):
        with patch.object(harness, 'owner_alive', return_value=True), patch.object(
                dev, 'shell', side_effect=RuntimeError('mount failed')) as shell:
            with self.assertRaisesRegex(RuntimeError, 'mount failed'):
                dev.deploy(self.args, harness)
            self.assertIn('mount failed', next(self.directory.glob('deploy-*/result.txt')).read_text())
            for title in ('TMPS10071', 'TMPS10072'):
                self.args.app_dir = package(self.root / title, title)
                shell.reset_mock()
                with self.assertRaisesRegex(ValueError, 'registration'):
                    dev.deploy(self.args, harness)
                shell.assert_not_called()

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
            self.assertEqual(command, 'touch /tmp/s24/dev.stop')
            alive.update({'10 start': False, '20 start': False})
            dev.update_state(directory, phase='stopped')
        with patch.object(harness, 'owner_alive', side_effect=lambda owner: alive[owner]), patch.object(
                dev, 'shell', side_effect=stop):
            self.assertEqual(dev.down(self.args, harness), 0)
        self.assertFalse(self.directory.exists())
        self.assertEqual(len(list(self.root.glob('dev-ended-*/state.json'))), 1)
        self.assertEqual(dev.down(self.args, harness), 0)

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
            if command == 'touch /tmp/s24/dev.stop':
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
            shell.assert_called_once_with(self.directory, 'touch /tmp/s24/dev.stop', timeout=10)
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
            self.assertEqual(command, 'touch /tmp/s24/dev.stop')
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
            'ps': '''if [ "$1" = -ax ]; then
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
            'timeout': '[ "$1" = --foreground ] || exit 99; shift 4; exec "$@"',
            'sleep': 'exec /bin/sleep 0.01',
            'mount': '''echo "mount $*" >> "$R/calls"
[ "${HANG_STEP:-}" != mount ] || exec /bin/sleep 30
[ "${MOUNT_RC:-0}" = 0 ] || exit "$MOUNT_RC"
for target do :; done
mkdir -p "$target/sce_sys"
touch "$target/eboot.bin" "$target/sce_sys/param.sfo"''',
            'umount': '''echo "umount $*" >> "$R/calls"
[ "${HANG_STEP:-}" != unmount ] || exec /bin/sleep 30
exit "${UMOUNT_RC:-0}"''',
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

    def deploy(self, generation='deploy-abc', **env):
        return subprocess.run(['sh', str(Path(harness.HERE, 'syscore_dev_guest.sh')),
                               'deploy', 'TMPS10071', generation], capture_output=True, text=True,
            timeout=5, env=dict(os.environ, PATH=str(self.bin)+os.pathsep+os.environ['PATH'],
                               R=str(self.r), J=str(self.j), **env))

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
        calls = (self.r / 'calls').read_text().splitlines()
        stop = calls.index('stop TMPS10071')
        install = next(i for i, call in enumerate(calls) if 'mount -t p9fs -o ro devTMPS10071' in call)
        launch = calls.index('launch TMPS10071')
        self.assertLess(stop, install)
        self.assertLess(install, launch)
        self.assertIn(f'umount {self.j}/system_ex/app/TMPS10071', calls)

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
        for name in ('unmount', 'mount', 'launch'):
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
        # Use an already-completed pad child; no real timers, jail or processes.
        (self.r / 'pad-script.txt').write_text('pad-script-complete\n')
        prefix = '''set -u
dev_ready=0; t=0; DEV=1; WAIT=1; PAD_SCRIPT=1; NP_SNAPSHOT=0; P=999
DEV_TITLES=TMPS10071
sh() { :; }; kldload() { :; }; snap() { :; }; kill() { return 0; }
sleep() { [ "$t" -lt 2 ] || touch "$R/dev.stop"; }
'''
        result = subprocess.run(['sh', '-c', prefix + loop + '\necho elapsed=$t'],
            capture_output=True, text=True, timeout=5, env=dict(os.environ, R=str(self.r)))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.count('S24-DEV-READY'), 1)
        self.assertIn('elapsed=3', result.stdout)
        (self.r / 'dev.stop').unlink()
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
