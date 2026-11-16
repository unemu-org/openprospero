"""Host-only development-loop plumbing; no QEMU, guest or kernel builds."""
from argparse import Namespace
import contextlib
import io
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import Mock, patch

import build
import orbis_dev as dev
import run


class DevPlumbing(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='orbis-dev-host-')
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        source = self.root / 'source'
        source.mkdir()
        for name in ('tools', 'contracts', 'tests'):
            (source/name).symlink_to(Path(run.REPO, name), target_is_directory=True)
        self.enterContext(patch.object(run, 'REPO', str(source)))
        self.directory = self.root / 'dev'
        self.directory.mkdir()
        (self.directory / 'share').mkdir()
        dev.write_json(self.directory / 'state.json', dict(version=1, phase='ready',
                       session='test', owner='111 start', qemu_owner='222 start', environment={}))

    def test_command_parsing_and_required_selection(self):
        args = dev.parser().parse_args(['run', '--out', str(self.root),
                                       '--only', 'events', '--only', 'm3t2'])
        self.assertEqual(args.only, ['events', 'm3t2'])
        self.assertEqual(dev.parser().parse_args(['reload-kernel', '/tmp/orbis.ko']).module,
                         Path('/tmp/orbis.ko'))
        for argv in (['run'], ['run', '--no-image'], ['deploy']):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                dev.parser().parse_args(argv)
        with patch.object(sys, 'argv', ['run.py', 'dev', 'down']), patch.object(dev, 'main', return_value=7) as main:
            self.assertEqual(run.main(), 7)
            main.assert_called_once_with(['down'])

    def test_private_output_and_operation_lock(self):
        with self.assertRaisesRegex(ValueError, 'outside the repository'):
            dev.private_directory(Path(run.REPO, 'private-dev'))
        self.root.chmod(0o755)
        dev.private_directory(self.root)
        self.assertEqual(self.root.stat().st_mode & 0o777, 0o700)
        with dev.operation(self.directory):
            with self.assertRaisesRegex(ValueError, 'another dev command'):
                with dev.operation(self.directory):
                    self.fail('overlapping commands must not enter')
        with patch.object(dev, 'owner_alive', return_value=False):
            with self.assertRaisesRegex(ValueError, 'worker is gone'):
                dev.live_state(self.directory)
        dev.update(self.directory, phase='failed')
        with patch.object(dev, 'owner_alive', return_value=True):
            with self.assertRaisesRegex(ValueError, 'dev is failed'):
                dev.live_state(self.directory)

    def test_ro_export_and_shared_launcher_pinned_machine(self):
        args = dev.qemu_args(self.directory)
        self.assertIn('readonly=on', args[1])
        self.assertIn(str(self.directory / 'share'), args[1])
        self.assertIn('virtio-9p-pci,fsdev=f3dev,mount_tag=f3dev', args)
        fake = self.root / 'qemu-fake'
        fake.write_text('#!' + sys.executable + '\nimport json,sys\nprint(json.dumps(sys.argv[1:]))\n')
        fake.chmod(0o700)
        env = dict(os.environ, QEMU=str(fake), ACCEL='kvm',
                   IMAGE=str(self.root / 'base.qcow2'), RESULTS=str(self.root / 'results.log'))
        env.pop('RESULTS_CONTROL', None)
        env.pop('PERSIST', None)
        result = subprocess.run([str(Path(run.REPO, 'tools/qemu/run.sh')), *args],
                                env=env, capture_output=True, text=True, check=True)
        command = json.loads(result.stdout)
        self.assertEqual(command[command.index('-machine')+1], 'pc-q35-11.1')
        self.assertEqual(command[command.index('-accel')+1], 'kvm')
        self.assertIn('-snapshot', command)
        self.assertIn('-no-reboot', command)
        self.assertEqual(command[command.index('-smp')+1], env.get('SMP', '8'))
        self.assertIn('chardev:results', command)

    def test_new_channel_starts_after_old_results(self):
        result = self.root / 'results.log'
        result.write_bytes(b'old-frame\n')
        ch = run.Channel(str(result), None)
        self.addCleanup(ch.close)
        dev.reset_channel(ch)
        with result.open('ab') as output:
            output.write(b'new-frame\n')
        ch._read()
        self.assertEqual(ch.buf, b'new-frame\n')

    def test_selective_builder_uses_existing_recipes_without_unrelated_compiles(self):
        out = self.root / 'build'
        calls = []
        def compile_image(cc, lld, name, sources, objdir, defines=()):
            calls.append(name)
            path = Path(objdir, name)
            path.write_bytes(b'host double')
            return str(path)
        with patch.object(sys, 'argv', ['build.py', '--out', str(out), '--only', 'events']), \
             patch.object(build, 'llvm_bin', return_value='/unused'), \
             patch.object(build, 'build_image', side_effect=compile_image), \
             patch.object(build, 'build_native', side_effect=compile_image), \
             patch.object(build, 'run', side_effect=AssertionError('unexpected tool build')), \
             contextlib.redirect_stdout(io.StringIO()):
            build.main()
        self.assertEqual(calls, ['events'])
        self.assertEqual(json.loads((out / 'payloads.json').read_text())['payloads'], {})
        self.assertFalse((out / 'extra/root/orbis/syscalls').exists())
        for group, names in (('ipmi', ('ipmi_client', 'ipmi_server', 'ipmi_native', 'ipmi_step3_public')),
                             ('m3t2', ('thread_suspend', 'orbis-xlate')),
                             ('m3t3', ('orbis-xlate', 'm3t3_reaper')),
                             ('xlate', ('signal_frame_public', 'xlate_lk_empty'))):
            selection = build.BuildSelection([group])
            for name in names:
                with self.subTest(group=group, name=name):
                    self.assertTrue(selection.wanted(name))
            if group == 'm3t3':
                self.assertFalse(selection.wanted('thread_suspend'))

    def test_focused_builder_does_not_compile_m3_or_dynamic_families(self):
        for image in ('xlate_min', 'xlate_regs'):
            out = self.root / image
            calls = []
            def compile_image(cc, lld, name, sources, objdir, defines=()):
                calls.append(name)
                path = Path(objdir, name)
                path.write_bytes(b'authored fixture')
                return str(path)
            def tool(argv, **kwargs):
                self.assertEqual(Path(argv[0]).name, 'build.sh')
                self.assertIn('orbis-xlate', argv[0])
                Path(argv[-1]).write_bytes(b'authored translator')
            with patch.object(sys, 'argv', ['build.py', '--out', str(out), '--only', image]), \
                 patch.object(build, 'llvm_bin', return_value='/unused'), \
                 patch.object(build, 'build_image', side_effect=compile_image), \
                 patch.object(build, 'build_native', side_effect=AssertionError('unrelated native build')), \
                 patch.object(build, 'build_orbsdk_image', side_effect=AssertionError('unrelated SDK build')), \
                 patch.object(build, 'run', side_effect=tool), \
                 contextlib.redirect_stdout(io.StringIO()):
                build.main()
            self.assertEqual(calls, [image])

    def test_prepare_run_builds_selection_and_exports_only_fresh_payloads(self):
        out = self.root / 'runs' / 'run-test'
        out.mkdir(parents=True)
        a = Namespace(only=['events'], ps4abi='/private/sdk', m3t3_manifest=None,
                      m3t3_public_plan=None)
        def builder(argv, **kwargs):
            extra = out / 'extra/root/orbis'
            extra.mkdir(parents=True)
            (extra / 'events').write_bytes(b'own fixture')
            (out / 'payloads.json').write_text(json.dumps({'self': {'refused': {}}, 'payloads': {}}))
        with patch.object(dev.subprocess, 'run', side_effect=builder) as call:
            selected = dev.prepare_run(a, self.directory, out)
        self.assertEqual(selected, {'setup', 'events'})
        argv = call.call_args.args[0]
        self.assertEqual(argv[0], sys.executable)
        self.assertEqual(argv[-2:], ['--only', 'events'])
        self.assertNotIn('mkimage.sh', ' '.join(argv))
        exported = self.directory / 'share/run-test'
        with tarfile.open(exported / 'payloads.tar') as archive:
            self.assertIn('root/orbis/events', archive.getnames())
            self.assertIn('root/orbis/f3-steps', archive.getnames())
        self.assertFalse((exported / 'build.log').exists())
        self.assertEqual(json.loads((out / 'dev.json').read_text())['gate'], False)

    def test_focused_prepare_exports_only_selected_image_and_shared_plan(self):
        for image in ('xlate_min', 'xlate_regs'):
            out = self.root / image
            out.mkdir()
            a = Namespace(only=[image], ps4abi='/private/sdk', m3t3_manifest=None,
                          m3t3_public_plan=None)
            def builder(argv, **kwargs):
                extra = out / 'extra/root/orbis'
                extra.mkdir(parents=True)
                for name in (image, 'orbis-xlate'):
                    (extra / name).write_bytes(b'authored fixture')
                (out / 'payloads.json').write_text(json.dumps({'self': {'refused': {}}, 'payloads': {}}))
            with patch.object(dev.subprocess, 'run', side_effect=builder), \
                 patch.object(dev.harness.title_guest, 'stage') as stage:
                selected = dev.prepare_run(a, self.directory, out)
            stage.assert_not_called()
            self.assertEqual(selected.xlate_images, {image})
            metadata = json.loads((out / 'dev.json').read_text())
            self.assertEqual(metadata['xlate_images'], [image])
            with tarfile.open(self.directory / 'share' / image / 'payloads.tar') as archive:
                packed = archive.extractfile('root/orbis/f3-steps').read().decode()
            self.assertIn(dev.harness.make_plan(dev.load_manifest(out), selected).digest, packed)
            self.assertIn('for xl_fixture in ' + image + '; do', packed)
            self.assertNotIn('xl_run xlate_bench', packed)
            self.assertEqual('xl_run xlate_min selftest' in packed, image == 'xlate_min')

    def test_export_normalizes_metadata_and_staging_verifies_both_views(self):
        extra = self.root / 'extra'
        fixture = extra / 'root/orbis/fixture'
        fixture.parent.mkdir(parents=True, mode=0o700)
        fixture.write_bytes(b'authored fixture\x00\xff')
        fixture.chmod(0o700)
        target = self.directory / 'share/run-test'
        dev.export_payloads(extra, target)
        with tarfile.open(target / 'payloads.tar') as archive:
            for info in archive.getmembers():
                self.assertEqual((info.uid, info.gid, info.uname, info.gname), (0, 0, 'root', 'wheel'))
                self.assertEqual(info.mode, 0o755)
        self.assertIn('root/orbis/fixture', (target / 'payloads.sha256').read_text())
        command = dev.stage_command('run-test')
        self.assertIn('tar -xpf', command)
        self.assertIn('jexec sony /bin/sh', command)
        self.assertEqual(command.count('actual=$(sha256'), 2)
        subprocess.run(['sh', '-n'], input=command, text=True, check=True)

    def test_real_stage_command_detects_extraction_and_jail_view_mismatches(self):
        extra = self.root / 'extra'
        fixture = extra / 'root/orbis/fixture'
        fixture.parent.mkdir(parents=True)
        fixture.write_text('authored payload')
        target = self.directory / 'share/run-test'
        dev.export_payloads(extra, target)
        guest = self.root / 'guest'
        (guest / 'root').mkdir(parents=True)
        binpath = self.root / 'bin'
        binpath.mkdir()
        sha256 = binpath / 'sha256'
        sha256.write_text('#!' + sys.executable + '\nimport hashlib,sys\n'
                          'from pathlib import Path\n'
                          'print(hashlib.sha256(Path(sys.argv[2]).read_bytes()).hexdigest())\n')
        sha256.chmod(0o755)
        jexec = binpath / 'jexec'
        jexec.write_text('#!' + sys.executable + '\nimport os,sys\nfrom pathlib import Path\n'
                         'if os.environ.get("TAMPER_JAIL"): Path(os.environ["STAGED_FILE"]).write_text("wrong jail view")\n'
                         'os.execv(sys.argv[2], sys.argv[2:])\n')
        jexec.chmod(0o755)
        command = (dev.stage_command('run-test')
                   .replace('/mnt/f3dev', str(self.directory / 'share'))
                   .replace('/root', str(guest / 'root'))
                   .replace(' -C / ', f' -C {guest} ')
                   .replace('"/$path"', f'"{guest}/$path"')
                   .replace('/tmp/dt.', str(guest / 'dt.')))
        env = dict(os.environ, PATH=str(binpath) + os.pathsep + os.environ['PATH'],
                   STAGED_FILE=str(guest / 'root/orbis/fixture'))
        first = subprocess.run(['sh', '-c', command], env=env, capture_output=True, text=True)
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertEqual((guest / 'root/orbis/fixture').read_bytes(), fixture.read_bytes())
        bad_jail = subprocess.run(['sh', '-c', command], env=dict(env, TAMPER_JAIL='1'),
                                  capture_output=True, text=True)
        self.assertNotEqual(bad_jail.returncode, 0)
        self.assertIn('dev-stage-error=root/orbis/fixture', bad_jail.stdout)
        (target / 'payloads.sha256').write_text('0' * 64 + ' root/orbis/fixture\n')
        bad_copy = subprocess.run(['sh', '-c', command], env=env, capture_output=True, text=True)
        self.assertNotEqual(bad_copy.returncode, 0)
        self.assertIn('dev-stage-error=root/orbis/fixture', bad_copy.stdout)

    def test_real_restore_script_preserves_empty_and_multiline_values(self):
        # Execute the authored shell plumbing with an entirely host-local sysctl.
        # A multiline exec_manifest must be one quoted setting, never split lines.
        state = self.root / 'guest-state'
        values = self.root / 'values'
        values.mkdir()
        old = {'kern.coredump': '1', 'debug.sce_xlate.match': '',
               'debug.sce_xlate.exec_manifest': 'native-oracle\t/path/one\ntranslated\t/path/two\n'}
        for key, value in old.items():
            (values / key).write_text(value)
        sysctl = self.root / 'sysctl'
        sysctl.write_text('#!' + sys.executable + '\n' + '''import os,sys
from pathlib import Path
root=Path(os.environ['FAKE_SYSCTLS'])
if sys.argv[1]=='-n':
    p=root/sys.argv[2]
    if not p.exists(): sys.exit(1)
    sys.stdout.write(p.read_text()+'\\n')
else:
    key, value=sys.argv[1].split('=',1)
    (root/key).write_text(value)
''')
        sysctl.chmod(0o700)
        snapshot = dev.SNAPSHOT.replace('/tmp/f3-dev-state', str(state))
        restore = dev.RESTORE.replace('/tmp/f3-dev-state', str(state))
        # FreeBSD ps selectors are additive: -ax includes ephemeral host PIDs.
        prefix = ('pgrep() { return 1; }; ps() { '
                  'case " $* " in *" -ax "*) echo $$; echo 999;; *) echo 42;; esac; }; ')
        env = dict(os.environ, PATH=str(self.root)+os.pathsep+os.environ['PATH'], FAKE_SYSCTLS=str(values))
        first = subprocess.run(['sh', '-c', prefix + snapshot], env=env, capture_output=True, text=True, check=True)
        self.assertIn('dev-snapshot-rc=0', first.stdout)
        for key in old:
            (values / key).write_text('changed')
        result = subprocess.run(['sh', '-c', prefix + restore], env=env, capture_output=True, text=True, check=True)
        self.assertIn('dev-restore-rc=0', result.stdout, result.stderr)
        self.assertEqual({key: (values/key).read_text() for key in old}, old)
        (values / 'kern.coredump').unlink()
        result = subprocess.run(['sh', '-c', prefix + restore], env=env, capture_output=True, text=True, check=True)
        self.assertIn('dev-restore-rc=1', result.stdout)
        self.assertIn('dev-restore-error=read:kern.coredump', result.stdout)

    def run_images(self, failure=None, restore=True, selected='events'):
        out = self.root / ('run-' + selected)
        out.mkdir(exist_ok=True)
        (out / 'payloads.json').write_text(json.dumps({'self': {'refused': {}}, 'payloads': {}}))
        generation = self.root / 'boot'
        generation.mkdir(exist_ok=True)
        for name in ('console.log', 'results.log'):
            (generation / name).write_text('OLD EVIDENCE\n')
        channel = Mock(buf=b'OLD FRAME', receipts=[])
        seen = []
        real_checks = run.guest_checks
        def checks(r, manifest):
            if isinstance(r, run.Plan):
                return real_checks(r, manifest)
            self.assertIsInstance(r, run.Run)
            expected = run.Plan(r.selected)
            real_checks(expected, manifest)
            self.assertEqual(r.plan.commands, expected.commands)
            seen.append(r)
            for name in ('console.log', 'results.log'):
                with (generation / name).open('a') as log:
                    log.write('NEW EVIDENCE\n')
            if failure:
                raise failure
            r.n = len(r.plan.commands)
            r.check('same shared check', True)
        def control(c, ch, command, **kwargs):
            return ('dev-snapshot-rc=0' if command == dev.SNAPSHOT else
                    'dev-restore-rc=' + ('0' if restore else '1'))
        request = dict(out=str(out), only=[selected], ps4abi='/private/sdk')
        with patch.object(dev, 'checked_control', return_value='dev-stage-sha256=host+jail'), \
             patch.object(dev, 'control', side_effect=control), \
             patch.object(dev, 'end_shell'), patch.object(run.Run, 'start_session'), \
             patch.object(run, 'guest_checks', side_effect=checks), \
             contextlib.redirect_stdout(io.StringIO()):
            rc, healthy = dev.run_images(Mock(), channel, generation, self.directory, request)
        self.assertEqual((out / 'console.log').read_text(), 'NEW EVIDENCE\n')
        self.assertEqual((out / 'results.log').read_text(), 'NEW EVIDENCE\n')
        self.assertTrue((out / 'coverage.json').exists())
        self.assertTrue((out / 'checks.txt').exists())
        self.assertTrue((out / 'profile.json').exists())
        return rc, healthy, seen[0], out

    def test_dev_uses_shared_run_and_final_oracles_and_is_always_partial(self):
        rc, healthy, first, out = self.run_images()
        # Empty host double has no contract anchors, so shared coverage fails.
        self.assertEqual(rc, 1)
        self.assertTrue(healthy)
        self.assertFalse(json.loads((out / 'coverage.json').read_text())['full'])
        self.assertIn('PASS  same shared check', (out / 'checks.txt').read_text())
        _, _, second, _ = self.run_images()
        self.assertNotEqual(first.nonce, second.nonce)
        self.assertIsNot(first.passed, second.passed)
        r = run.Run(None, selected={'setup'})
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(run.finish_run(r, {}, [], run.Plan(), str(self.root), '/unused'), 5)

    def test_panic_lost_guest_stuck_leg_and_restore_failure_retire_session(self):
        for failure in (RuntimeError('guest panic'), EOFError('VM exited'), TimeoutError('leg stuck')):
            rc, healthy, r, out = self.run_images(failure)
            self.assertEqual(rc, 1)
            self.assertFalse(healthy)
            self.assertIn('FAIL  console session', (out / 'checks.txt').read_text())
            self.assertIn(str(failure), (out / 'session-error.txt').read_text())
        self.assertFalse(self.run_images(restore=False)[1])
        self.assertFalse(self.run_images(selected='modules')[1])

    def test_clean_and_forced_shutdown_are_recorded_and_bounded(self):
        for failure in (None, TimeoutError('shutdown stuck')):
            console, channel = Mock(), Mock()
            console.p.poll.return_value = None
            with patch.object(dev, 'poweroff', side_effect=failure) as poweroff, \
                 patch.object(dev, 'control', side_effect=TimeoutError('diagnostics stuck')) as control:
                clean = dev.shutdown(console, channel, self.root)
            self.assertEqual(clean, failure is None)
            self.assertIn('deadline', poweroff.call_args.kwargs)
            record = json.loads((self.root / 'shutdown.json').read_text())
            self.assertTrue(record['complete'])
            self.assertEqual(record['mode'], 'clean' if clean else 'forced')
            if not clean:
                self.assertEqual(control.call_args.kwargs['timeout'], dev.SHUTDOWN_DIAGNOSTIC_SECONDS)
                self.assertTrue((self.root / 'shutdown-diagnostics.txt').exists())
                console.send.assert_called_once_with('\x01x', timeout=1)

    def test_worker_reload_installs_verifies_shuts_down_and_boots_again(self):
        generation = self.root / 'boot'
        generation.mkdir()
        console, channel, log = Mock(), Mock(), Mock()
        reload_log, down_log = self.root / 'reload.log', self.root / 'down.log'
        reload_request = dict(id='reload', command='reload-kernel', log=str(reload_log),
                              module='module-abc.ko', sha256='a'*64)
        down_request = dict(id='down', command='down', log=str(down_log))
        dev.write_json(self.directory / 'request.json', reload_request)
        boots = []
        def boot(directory):
            boots.append(directory)
            if len(boots) == 2:
                dev.write_json(directory / 'request.json', down_request)
            return console, channel, log, generation
        with patch.object(dev, 'boot', side_effect=boot), \
             patch.object(dev.signal, 'signal'), \
             patch.object(dev, 'checked_control', return_value='dev-module-hash=' + 'a'*64) as install, \
             patch.object(dev, 'shutdown', side_effect=[False, True]) as shutdown:
            self.assertEqual(dev.worker(self.directory), 0)
        self.assertEqual(len(boots), 2)
        self.assertEqual(shutdown.call_count, 2)
        self.assertIn('/mnt/f3dev/module-abc.ko /boot/kernel/orbis.ko', install.call_args.args[2])
        self.assertIn('sync', install.call_args.args[2])
        self.assertIn('forced (diagnosed)', reload_log.read_text())
        self.assertEqual(dev.state_at(self.directory)['phase'], 'stopped')
        self.assertEqual(json.loads((self.directory / 'reply.json').read_text()), dict(id='down', rc=0))

    def test_worker_survives_two_runs_including_failed_checks_and_idle_gap(self):
        console, channel, log = Mock(), Mock(), Mock()
        console.p.poll.return_value = None
        requests = [dict(id=name, command='run' if name != 'down' else 'down',
                         log=str(self.root / (name + '.log')))
                    for name in ('min', 'regs', 'down')]
        dev.write_json(self.directory / 'request.json', requests[0])
        published = []
        real_write = dev.write_json
        def write(path, data):
            real_write(path, data)
            if path.name == 'reply.json':
                published.append(data)
        def idle(timeout):
            # Client sees a ready worker and submits its next operation later.
            self.assertEqual(dev.state_at(self.directory)['phase'], 'ready')
            real_write(self.directory / 'request.json', requests[len(published)])
        console.pump.side_effect = idle
        with patch.object(dev, 'boot', return_value=(console, channel, log, self.root)) as boot, \
             patch.object(dev.signal, 'signal'), patch.object(dev, 'write_json', side_effect=write), \
             patch.object(dev, 'run_images', side_effect=[(5, True), (1, True)]) as runs, \
             patch.object(dev, 'shutdown', return_value=True) as shutdown:
            self.assertEqual(dev.worker(self.directory), 0)
        self.assertEqual([x['rc'] for x in published], [5, 1, 0])
        self.assertEqual(runs.call_count, 2)
        self.assertEqual(console.pump.call_count, 2)
        boot.assert_called_once()
        shutdown.assert_called_once()

    def test_worker_records_retirement_and_unexpected_qemu_exit(self):
        for retired in (True, False):
            with self.subTest(retired=retired):
                console, channel, log = Mock(), Mock(), Mock()
                console.p.poll.return_value = 7
                console.p.returncode = 7
                request = dict(id='min', command='run', log=str(self.root / 'run.log'))
                if retired:
                    dev.write_json(self.directory / 'request.json', request)
                def images(*args):
                    dev.update(self.directory, stop_reason='reuse check failed; see restore.log')
                    return 1, False
                output = io.StringIO()
                with patch.object(dev, 'boot', return_value=(console, channel, log, self.root)), \
                     patch.object(dev.signal, 'signal'), patch.object(dev, 'run_images', side_effect=images), \
                     patch.object(dev, 'shutdown', return_value=True), \
                     contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
                    self.assertEqual(dev.worker(self.directory), 1)
                state = dev.state_at(self.directory)
                reason = 'reuse check failed' if retired else 'QEMU exited between dev operations (status 7)'
                self.assertIn(reason, state['stop_reason'])
                self.assertIn(reason, output.getvalue())
                with patch.object(dev, 'owner_alive', return_value=False):
                    with self.assertRaisesRegex(ValueError, reason.replace('(', r'\(').replace(')', r'\)')):
                        dev.live_state(self.directory)

    def test_up_records_selected_environment_and_creates_only_an_overlay(self):
        image = self.root / 'base.qcow2'
        image.write_bytes(b'host fixture')
        dev.update(self.directory, phase='stopped')
        child = Mock(pid=123)
        with patch.dict(os.environ, IMAGE=str(image), ACCEL='kvm', QEMU_MACHINE='pc-q35-11.0'), \
             patch.object(dev, 'owner_alive', return_value=False), \
             patch.object(dev.subprocess, 'run') as create, \
             patch.object(dev.subprocess, 'Popen', return_value=child) as spawn, \
             patch.object(dev, 'lstart', return_value='start'):
            self.assertIs(dev.up(Namespace(), self.directory), child)
        args = create.call_args.args[0]
        self.assertEqual(args[:3], ['qemu-img', 'create', '-f'])
        self.assertIn(str(image), args)
        self.assertNotEqual(args[-1], str(image))
        self.assertNotIn('mkimage', ' '.join(args))
        self.assertEqual(spawn.call_args.args[0][:3], [sys.executable, str(Path(run.HERE, 'run.py')), 'dev'])
        self.assertTrue(spawn.call_args.kwargs['start_new_session'])
        state = dev.state_at(self.directory)
        self.assertEqual(state['environment']['ACCEL'], 'kvm')
        self.assertEqual(state['environment']['QEMU_MACHINE'], 'pc-q35-11.0')
        self.assertEqual(state['owner'], '123 start')

    def test_orphan_down_signals_only_verified_qemu_and_records_forced_stop(self):
        generation = self.root / 'boot'
        generation.mkdir()
        state = dict(qemu_owner='222 start', boot_dir=str(generation))
        with patch.object(dev, 'owner_alive', side_effect=[True, False, False, False, False]), \
             patch.object(dev.os, 'kill') as kill, contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(dev.retire_orphan(self.directory, state), 0)
        kill.assert_called_once_with(222, dev.signal.SIGTERM)
        self.assertEqual(json.loads((generation / 'shutdown.json').read_text())['mode'], 'forced')
        self.assertEqual(dev.state_at(self.directory)['phase'], 'stopped')


if __name__ == '__main__':
    unittest.main()
