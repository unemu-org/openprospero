#!/usr/bin/env python3
"""Host-only transport and lifecycle tests; no SSH, firmware, QEMU or build."""
import contextlib
import io
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, patch

import gate_remote as gate


class Verdicts(unittest.TestCase):
    def test_full_failed_and_skipped_runs(self):
        for text, status in (('INFO hello\n12/12 checks passed\n', 0),
                             ('11/12 checks passed\n', 1),
                             ('12/12 checks passed, 2 SKIPPED (not a full pass)\n', 5)):
            self.assertEqual(gate.parse_verdict(text, status), text.splitlines()[-1])

    def test_fail_closed_on_stale_partial_missing_or_inconsistent_results(self):
        for text, status in (('', 0), ('1/1 checks passed\n1/1 checks passed\n', 0),
                             ('1/1 checks passed (PARTIAL; not a merge gate)\n', 5),
                             ('2/1 checks passed\n', 0), ('0/0 checks passed\n', 0),
                             ('0/1 checks passed\n', 0), ('1/1 checks passed\n', 1),
                             ('1/1 checks passed, 1 SKIPPED (not a full pass)\n', 0)):
            with self.subTest(text=text, status=status), self.assertRaises(ValueError):
                gate.parse_verdict(text, status)


class ArgumentsAndCommands(unittest.TestCase):
    def test_invalid_args_never_reach_subprocess(self):
        with patch.object(gate.subprocess, 'run') as run, contextlib.redirect_stderr(io.StringIO()):
            for args in (['--host', '-bad'], ['--host', 'host:dir', '--dry-run'],
                         ['--host', 'x;touch x', '--dry-run'],
                         ['--host', 'bc250', '--dry-run', '--run-id', '../bad'],
                         ['--host', 'bc250', '--dry-run', '--timeout', '0'],
                         ['--cleanup', '/tmp/run', '--dry-run']):
                with self.subTest(args=args), self.assertRaises(SystemExit):
                    gate.main(args)
            run.assert_not_called()

    def test_dry_run_does_no_io_and_shows_board_only_build(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), \
             patch.object(gate.subprocess, 'run', side_effect=AssertionError('subprocess')), \
             patch.object(gate.subprocess, 'check_output', side_effect=AssertionError('subprocess')), \
             patch.object(Path, 'write_bytes', side_effect=AssertionError('write')), \
             patch.object(Path, 'write_text', side_effect=AssertionError('write')):
            self.assertEqual(gate.main(['--host', 'bc250', '--dry-run', '--run-id', 'host-test',
                                       '--out', '/tmp/not prepared']), 0)
        text = output.getvalue()
        for phase in ('reserve', 'source', 'checkout', 'start', 'poll', 'cleanup', 'fetch'):
            self.assertIn('REMOTE ' + phase, text)
        self.assertIn('KillMode=control-group', text)
        self.assertIn('ExecStopPost=', text)
        self.assertIn('BOARD: source ~/op-gate/env.sh; tools/check.sh all', text)
        self.assertNotIn('LOCAL build', text)
        self.assertNotIn('REMOTE image:', text)

    def test_remote_shells_are_explicit_bash_and_syntactically_valid(self):
        cmds = gate.commands('bc250', 'host-test', Path('/tmp/space dir'), 'a'*40, '1', 60)
        for name in ('reserve', 'checkout', 'start', 'poll', 'cleanup'):
            with self.subTest(command=name):
                self.assertEqual(cmds[name][:len(gate.SSH) + 1], gate.SSH + ['bc250'])
                shell, flag, script = shlex.split(cmds[name][-1])
                self.assertEqual((shell, flag), ('bash', '-c'))
                subprocess.run(['bash', '-n'], input=script, text=True, check=True)
        self.assertLess(list(cmds).index('checkout'), list(cmds).index('start'))
        self.assertLess(list(cmds).index('cleanup'), list(cmds).index('fetch'))
        rsync_path = next(s.split('=', 1)[1] for s in gate.RSYNC if s.startswith('--rsync-path='))
        self.assertEqual(shlex.split(rsync_path), ['bash', '-c', 'exec rsync "$@"', 'bash'])

    def test_cold_consent_is_only_forwarded_when_explicit(self):
        for allowed in (False, True):
            args = gate.parser().parse_args(['--host', 'bc250'] + (['--allow-cold'] if allowed else []))
            self.assertEqual(args.allow_cold, allowed)
            cmds = gate.commands('bc250', 'cold-test', Path('/tmp/cold-test'), 'a'*40, '1', 60, allowed)
            script = shlex.split(cmds['start'][-1])[2]
            self.assertEqual('--allow-cold' in script, allowed)
            subprocess.run(['bash', '-n'], input=script, text=True, check=True)

    def test_check_entry_point_delegates_before_any_local_step_or_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root/'tools').mkdir()
            shutil.copyfile(gate.REPO/'tools/check.sh', root/'tools/check.sh')
            (root/'tools/gate_remote.py').write_text('import sys; print(sys.argv[1:]); sys.exit(4)')
            lock = root/'obj/image.lock'
            lock.parent.mkdir()
            lock.write_text('leave intact')
            result = subprocess.run(['sh', str(root/'tools/check.sh'), 'all', '--vm-host', 'bc250',
                                     '--allow-dirty'], env=dict(os.environ, MAKEOBJDIRPREFIX=str(root/'obj')),
                                    text=True, capture_output=True)
            self.assertEqual(result.returncode, 4, result.stderr)
            self.assertIn("['--host', 'bc250', '--allow-dirty']", result.stdout)
            self.assertEqual(lock.read_text(), 'leave intact')
            self.assertEqual(list((root/'obj').iterdir()), [lock])
            for host in ('', '-x', 'bc250;bad'):
                result = subprocess.run(['sh', str(root/'tools/check.sh'), 'all', '--vm-host', host],
                                        text=True, capture_output=True)
                self.assertEqual(result.returncode, 2, result.stderr)


class Inputs(unittest.TestCase):
    def test_cpu_uses_all_masks_and_the_embedded_identity_and_topology(self):
        cpu, smp = gate.cpu_profile(gate.REPO)
        base = (gate.REPO/'tools/qemu/amd64-cpu.txt').read_text().strip()
        self.assertTrue(cpu.startswith(base + ','))
        self.assertTrue(cpu.endswith(',enforce'))
        self.assertEqual(smp, '8,sockets=1,cores=8,threads=1')
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ('tools/qemu/amd64-cpu.txt', 'runtime/orbis-xlate/profiles/reference.meta'):
                target = root/name
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(gate.REPO/name, target)
            (root/'tools/qemu/amd64-cpu.txt').write_text('host')
            with self.assertRaisesRegex(ValueError, 'masks'):
                gate.cpu_profile(root)

    def test_dirty_and_untracked_sources_require_explicit_head_only_override(self):
        for dirty in (' M tools/check.sh\n', '?? untracked\n'):
            with patch.object(gate.subprocess, 'check_output', side_effect=['a'*40, dirty]), \
                 self.assertRaisesRegex(ValueError, 'dirty source tree'):
                gate.source_commit(gate.REPO)
            with patch.object(gate.subprocess, 'check_output', side_effect=['a'*40, dirty]), \
                 contextlib.redirect_stderr(io.StringIO()) as warning:
                self.assertEqual(gate.source_commit(gate.REPO, True), 'a'*40)
                self.assertIn('local changes are excluded', warning.getvalue())

    def test_bundle_contains_head_and_rejects_a_racing_head_change(self):
        # A local bundle of existing history. No commit is created, no remote used.
        commit = subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip()
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/'source.bundle'
            gate.write_bundle(path, commit)
            heads = subprocess.check_output(['git', 'bundle', 'list-heads', str(path)], text=True)
            self.assertEqual(heads.strip(), commit + ' HEAD')
            with patch.object(gate.subprocess, 'run'), \
                 patch.object(gate.subprocess, 'check_output', return_value='b'*40 + ' HEAD'), \
                 self.assertRaisesRegex(ValueError, 'HEAD changed'):
                gate.write_bundle(path, 'a'*40)

    def test_bundle_checkout_uses_fixed_path_and_refuses_another_lock_owner(self):
        commit = subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip()
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp).resolve()
            run = home/'op-gate/test-checkout'
            run.mkdir(parents=True)
            lock = run.parent/'vm.lock'
            lock.mkdir()
            (lock/'owner').write_text(run.name)
            # This exercises existing history; preserve a configured environment
            # even if HEAD predates the new template under development.
            (run.parent/'env.sh').write_text('preserved configuration')
            # HEAD deliberately excludes this uncommitted change. Model the
            # already-installed per-run helper used on subsequent checkouts.
            (run/'helper').mkdir()
            for name in ('gate_remote.py', 'dev_remote.py', 'qemu_uclamp.py'):
                shutil.copyfile(gate.REPO/'tools'/name, run/'helper'/name)
            gate.write_bundle(run/'source.bundle', commit)
            script = 'set -euo pipefail\nowner=test-checkout\nr="$HOME/op-gate/$owner"\n' + gate.checkout_script(commit)
            env = dict(os.environ, HOME=str(home))
            result = subprocess.run(['bash', '-c', script], env=env, text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            repo = home/'op-gate/src'
            head = subprocess.check_output(['git', '-C', str(repo), 'rev-parse', 'HEAD'], text=True).strip()
            self.assertEqual(head, commit)
            self.assertNotEqual(subprocess.run(['git', '-C', str(repo), 'symbolic-ref', '-q', 'HEAD'],
                                              capture_output=True).returncode, 0)
            self.assertTrue((repo/'contracts/orbis/syscalls.toml').is_file())
            self.assertTrue((repo/'tools/build/patches/README').is_file())
            (repo/'removed-source').write_text('stale')
            self.assertEqual(subprocess.run(['bash', '-c', script], env=env, capture_output=True).returncode, 0)
            self.assertFalse((repo/'removed-source').exists())
            self.assertEqual((run.parent/'env.sh').read_text(), 'preserved configuration')
            (lock/'owner').write_text('someone-else')
            (repo/'leave-intact').write_text('owned by next run')
            self.assertNotEqual(subprocess.run(['bash', '-c', script], env=env, capture_output=True).returncode, 0)
            self.assertTrue((repo/'leave-intact').exists())

    def test_initial_checkout_installs_self_contained_launch_helpers(self):
        # Exercise the generated shell with authored source files and a Git
        # stand-in: no commit needed to test an uncommitted new helper module.
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp).resolve()
            base = home/'op-gate'
            run = base/'test'
            repo = base/'src'
            (base/'vm.lock').mkdir(parents=True)
            (base/'vm.lock/owner').write_text('test')
            (base/'env.sh').write_text('preserved')
            run.mkdir()
            (repo/'.git').mkdir(parents=True)
            (repo/'tools').mkdir()
            for name in ('gate_remote.py', 'dev_remote.py', 'qemu_uclamp.py'):
                shutil.copyfile(gate.REPO/'tools'/name, repo/'tools'/name)
            bindir = home/'bin'
            bindir.mkdir()
            git = bindir/'git'
            git.write_text('#!/bin/sh\ncase "$*" in *rev-parse*) echo ' + 'a'*40 + ';; esac\n')
            git.chmod(0o755)
            script = 'set -euo pipefail\nowner=test\nr="$HOME/op-gate/test"\n' + gate.checkout_script('a'*40)
            subprocess.run(['bash', '-c', script],
                env=dict(os.environ, HOME=str(home), PATH=str(bindir) + ':' + os.environ['PATH']),
                text=True, capture_output=True, check=True)
            result = subprocess.run([os.sys.executable, '-B', '-c', 'import gate_remote, dev_remote'],
                                    cwd=run/'helper', text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_environment_is_loaded_from_one_board_file_without_mac_overrides(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(Path, 'home', return_value=Path(tmp)):
            config = Path(tmp)/'op-gate/env.sh'
            config.parent.mkdir()
            config.write_text('export ACCEL=kvm\nexport FREEBSD_SRC="$HOME/fixed-src"\nexport OPGPU_FLOAT=fast\n'
                              'export OP_QEMU_UCLAMP_MIN=0\n')
            # Execute only a local Bash+Python environment probe, never the board.
            script = 'import json,os; print(json.dumps(dict(os.environ)))'
            original = gate.subprocess.check_output
            def probe(command, **kw):
                command[2] = command[2].replace('/usr/bin/python3', shlex.quote(os.sys.executable))
                return original(command, **kw)
            with patch.object(gate.subprocess, 'check_output', side_effect=probe):
                env = gate.board_environment()
            self.assertEqual(env['ACCEL'], 'kvm')
            self.assertEqual(env['OPGPU_FLOAT'], 'fast')  # shared loader also serves dev_remote
            self.assertEqual(env['OP_QEMU_UCLAMP_MIN'], '0')
            self.assertEqual(env['PYTHONDONTWRITEBYTECODE'], '1')
            config.write_text('export ACCEL=tcg\n')
            with patch.object(gate.subprocess, 'check_output', side_effect=probe), \
                 self.assertRaisesRegex(ValueError, 'ACCEL=kvm'):
                gate.board_environment()

    def test_board_qemu_uses_pin_and_rejects_drift_before_build(self):
        with patch.object(gate.os, 'access', return_value=True):
            for version, valid in (('11.1.4', True), ('11.1.40', False), ('11.1.2', False)):
                with patch.object(gate.subprocess, 'check_output', side_effect=[
                        'QEMU emulator version ' + version + '\n', 'v11.1.4\n']):
                    if valid:
                        gate.check_board(gate.REPO, {'QEMU':'/fixture/qemu'})
                    else:
                        with self.assertRaisesRegex(ValueError, 'must be 11.1.4'):
                            gate.check_board(gate.REPO, {'QEMU':'/fixture/qemu'})


class Lifecycle(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.home = Path(self.tmp.name).resolve()
        self.run = self.home/'op-gate/test-run'
        (self.run/'inputs/check/orbis').mkdir(parents=True)
        (self.run.parent/'vm.lock').mkdir()
        (self.run.parent/'vm.lock/owner').write_text('test-run\n')
        self.home_patch = patch.object(Path, 'home', return_value=self.home)
        self.home_patch.start()
        self.addCleanup(self.home_patch.stop)

    def test_cleanup_removes_private_inputs_preserves_step_logs_and_status(self):
        (self.run/'inputs/check/orbis/console.log').write_text('console evidence')
        (self.run/'inputs/check/orbis/private-input').write_bytes(b'fake-input')
        (self.run/'inputs/check/orbis/mkimage.log').write_text('==> image makefs done in 8 s\n')
        (self.run/'inputs/check/pins.log').write_text('pin evidence')
        (self.run/'inputs/check/timings.tsv').write_text('step timings')
        (self.run/'runner-status').write_text('5\n')
        with patch.object(gate, 'stop_vm') as stop:
            gate.cleanup_run(self.run)
            stop.assert_called_once_with(self.run)
        self.assertFalse((self.run/'inputs').exists())
        self.assertFalse((self.run.parent/'vm.lock').exists())
        self.assertEqual((self.run/'logs/orbis/console.log').read_text(), 'console evidence')
        self.assertEqual((self.run/'logs/orbis/mkimage.log').read_text(), '==> image makefs done in 8 s\n')
        self.assertEqual((self.run/'logs/pins.log').read_text(), 'pin evidence')
        self.assertEqual((self.run/'logs/timings.tsv').read_text(), 'step timings')
        self.assertEqual((self.run/'exit-status').read_text(), '5\n')
        gate.cleanup_run(self.run)

    def test_cleanup_never_releases_another_owners_lock(self):
        (self.run/'exit-status').write_text('1\n')
        owner = self.run.parent/'vm.lock/owner'
        owner.write_text('next-run\n')
        with patch.object(gate, 'stop_vm') as stop:
            gate.cleanup_run(self.run)
            stop.assert_not_called()
        self.assertEqual(owner.read_text(), 'next-run\n')

    def test_cleanup_failure_keeps_reservation_and_never_reports_completion(self):
        with patch.object(gate, 'stop_vm', side_effect=RuntimeError('identity changed')):
            with self.assertRaises(RuntimeError):
                gate.cleanup_run(self.run)
        self.assertTrue((self.run.parent/'vm.lock').exists())
        self.assertFalse((self.run/'exit-status').exists())

    def test_process_group_identity_is_checked_before_signals(self):
        (self.run/'vm.pgid').write_text('12345')
        proc = Path('/proc/999')
        for argv, owned in ((b'other\0unrelated', False),
                            (b'bash\0' + os.fsencode(self.run.parent/'src/tools/check.sh'), True)):
            with self.subTest(owned=owned), \
                 patch.object(Path, 'iterdir', return_value=iter([proc])), \
                 patch.object(Path, 'read_bytes', return_value=argv), \
                 patch.object(gate.os, 'getpgid', return_value=12345), \
                 patch.object(gate.os, 'killpg') as kill, patch.object(gate.time, 'sleep'):
                if owned:
                    gate.stop_vm(self.run)
                    self.assertEqual(kill.call_args_list[0].args, (12345, gate.signal.SIGTERM))
                    self.assertEqual(kill.call_args_list[-1].args, (12345, gate.signal.SIGKILL))
                else:
                    with self.assertRaisesRegex(RuntimeError, 'identity changed'):
                        gate.stop_vm(self.run)
                    kill.assert_not_called()

    def test_worker_runs_full_native_gate_with_fixed_build_environment(self):
        args = gate.parser().parse_args(['--worker', str(self.run), '--title-required', '1', '--allow-cold'])
        process = MagicMock(pid=12345)
        process.__enter__.return_value = process
        process.wait.return_value = 4
        with patch.object(gate, 'board_environment', return_value={'ACCEL':'kvm', 'MAKEOBJDIRPREFIX':'/fixed/obj',
                                                                 'OPGPU_FLOAT':'fast', 'OP_QEMU_UCLAMP_MIN':'512'}), \
             patch.object(gate, 'check_board', return_value='QEMU emulator version 11.1.4'), \
             patch.object(gate.subprocess, 'Popen', return_value=process) as launch, \
             patch.object(gate.qemu_uclamp, 'watch') as watch, \
             patch.object(gate, 'cpu_profile', return_value=('model,enforce', '8')), \
             patch.object(gate, 'stop_vm'), patch.object(gate.signal, 'signal'):
            self.assertEqual(gate.worker(args), 4)
        self.assertEqual(launch.call_args.args[0], ['bash', str(self.run.parent/'src/tools/check.sh'), 'all'])
        env = launch.call_args.kwargs['env']
        self.assertEqual(env['OPGPU_FLOAT'], 'exact')
        self.assertEqual(env['OP_ALLOW_COLD'], '1')
        self.assertEqual(env['MAKEOBJDIRPREFIX'], '/fixed/obj')
        self.assertEqual(env['OP_TITLE_REQUIRED'], '1')
        self.assertEqual(env['OP_QEMU_UCLAMP_MIN'], '512')
        self.assertIs(watch.call_args.args[0], env)
        self.assertEqual(watch.call_args.args[1], 'op-gate-test-run.service')
        self.assertEqual(watch.call_args.args[2].name, str(self.run/'check.log'))
        self.assertEqual((self.run/'exit-status').read_text(), '4\n')


class Orchestration(unittest.TestCase):
    def test_reservation_refusal_starts_no_bundle_or_transfer(self):
        with tempfile.TemporaryDirectory() as tmp:
            a = gate.parser().parse_args(['--host', 'bc250', '--out', str(Path(tmp)/'fresh')])
            with patch.object(gate, 'source_commit', return_value='a'*40), \
                 patch.object(gate, 'write_bundle') as bundle, \
                 patch.object(gate.subprocess, 'run', return_value=SimpleNamespace(returncode=3)) as run:
                self.assertEqual(gate.send(a), 3)
                self.assertEqual(run.call_count, 1)
                bundle.assert_not_called()

    def test_status_propagation_and_cleanup_after_transfer_failure(self):
        for status in (0, 1, 3, 4, 5, 143, 'upload-failure'):
            with self.subTest(status=status), tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp).resolve()/'fresh'
                a = gate.parser().parse_args(['--host', 'bc250', '--run-id', 'test', '--out', str(out)])
                cmds = gate.commands(a.host, a.run_id, out, 'a'*40, a.title_required, a.timeout)
                calls = []
                def execute(command, **kwargs):
                    name = next(n for n, c in cmds.items() if c == command)
                    calls.append(name)
                    if name == 'source' and status == 'upload-failure':
                        raise subprocess.CalledProcessError(1, command)
                    if name == 'fetch':
                        (out/'check.log').write_text('check (all): board summary\n')
                        (out/'exit-status').write_text(str(status))
                    return SimpleNamespace(returncode=0)
                with patch.object(gate, 'source_commit', return_value='a'*40), \
                     patch.object(gate, 'write_bundle'), patch.object(gate.subprocess, 'run', side_effect=execute), \
                     patch.object(gate.subprocess, 'check_output', side_effect=['RUNNING\n', str(status)]), \
                     patch.object(gate.time, 'sleep'), contextlib.redirect_stdout(io.StringIO()):
                    if status == 'upload-failure':
                        with self.assertRaisesRegex(RuntimeError, 'interrupted'):
                            gate.send(a)
                        self.assertNotIn('start', calls)
                    else:
                        self.assertEqual(gate.send(a), status)
                        self.assertLess(calls.index('checkout'), calls.index('start'))
                    self.assertEqual(calls[-2:], ['cleanup', 'fetch'])


if __name__ == '__main__':
    unittest.main()
