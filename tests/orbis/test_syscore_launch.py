"""Development LNC requester configuration, staging, scheduling and cleanup; no S24 run."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import syscore_explore as harness


class LaunchConfig(unittest.TestCase):
    def test_defaults_and_cli_staging_snapshot(self):
        self.assertIsNone(harness.launch_requester_config(argparse.Namespace()))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "own ' requester.bin"
            data = bytes.fromhex('4f153d1d') + b'authored fixture'
            source.write_bytes(data)
            argv = ['syscore', '--out', tmp, 'run', '--label', 'test',
                    '--launch-title', 'TMPS10070', '--launch-at', '100', '--lnc-kick', str(source)]
            with patch.object(harness.sys, 'argv', argv), patch.object(harness, 'run', return_value=0) as run:
                self.assertEqual(harness.main(), 0)
            config = harness.launch_requester_config(run.call_args.args[0])
            source.write_bytes(b'changed since validated')
            iso = root / 'iso'
            iso.mkdir()
            self.assertEqual(harness.stage_launch_requester(None, iso), '')
            self.assertEqual(list(iso.iterdir()), [])
            self.assertEqual(harness.stage_launch_requester(config, iso),
                             'LAUNCH_TITLE=TMPS10070\nLAUNCH_AT=100\n')
            self.assertEqual((iso/'lnc_kick/eboot.bin').read_bytes(), data)
            self.assertEqual((iso/'lnc_kick/title_id').read_bytes(), b'TMPS10070\n')

    def test_validation_and_no_title_app_is_allowed_for_installed_targets(self):
        with self.assertRaisesRegex(ValueError, 'requires --launch-title'):
            harness.launch_requester_config(argparse.Namespace(launch_at=10))
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp, 'eboot.bin')
            p.write_bytes(bytes.fromhex('4f153d1d') + b'authored fixture')
            good = dict(launch_title='TMPS10070', launch_at=0, lnc_kick=p, launch='mini')
            self.assertEqual(harness.launch_requester_config(argparse.Namespace(**good))['at'], 0)
            for change in (dict(launch_title='BAD'), dict(launch_title='TMPS10070;id'),
                           dict(launch_title='TMPS10070\n'), dict(launch_at=None),
                           dict(launch_at=-1), dict(launch_at=86401), dict(launch='direct'),
                           dict(lnc_kick=None), dict(lnc_kick=Path(tmp)),
                           dict(lnc_kick=Path(tmp, 'absent'))):
                with self.subTest(change=change), self.assertRaises(ValueError):
                    harness.launch_requester_config(argparse.Namespace(**(good | change)))
            for data in (b'', b'\x7fELF', bytes.fromhex('4f153d1d') + bytes(16*1024*1024)):
                p.write_bytes(data)
                with self.assertRaises(ValueError):
                    harness.launch_requester_config(argparse.Namespace(**good))

    def test_exit_status_export_and_failure_cannot_be_hidden_by_clean_teardown(self):
        prefix = '=== teardown ===\nteardown-left=0\nteardown-status=0\n'
        ok = '=== lnc_kick ===\nlnc-kick-exit-status=0\nlnc-kick-worker-status=0 phase=complete\n'
        self.assertEqual(harness.guest_status(0, prefix), 'ok')
        self.assertIn('requester', harness.guest_status(0, prefix, launch_required=True))
        self.assertEqual(harness.guest_status(0, prefix+ok, launch_required=True), 'ok')
        for bad in (ok.replace('exit-status=0', 'exit-status=5'),
                    ok.replace('phase=complete', 'phase=calling'),
                    ok.replace('lnc-kick-exit-status=0\n', ''),
                    ok + 'lnc-kick-exit-status=0\n'):
            with self.subTest(bad=bad):
                self.assertIn('requester', harness.guest_status(0, prefix+bad, launch_required=True))
        sections = harness.result_sections(prefix+ok)
        self.assertEqual(harness.launch_requester_result(sections['lnc_kick']),
                         dict(exit_status=0, complete=True))
        self.assertIn('lnc_kick', harness.SECTIONS)


class LaunchShell(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.bin = self.root/'bin'
        self.bin.mkdir()
        self.app = self.root/'system_ex/app/TMPS10070/eboot.bin'
        self.app.parent.mkdir(parents=True)
        self.app.write_text('authored installed fixture')
        guest = Path(harness.HERE, 'syscore_guest.sh').read_text()
        self.helpers = guest.split('# Begin optional launch requester helpers.\n', 1)[1].split(
            '# End optional launch requester helpers.', 1)[0]
        self.command('timeout', 'shift 2\nshift\nexec "$@"\n')
        self.command('dtrace', 'echo "$CLOCK"\nexit "$CLOCK_RC"\n')
        self.command('sleep', 'echo "sleep $*" >> "$TEST_ROOT/commands"\n/bin/sleep 0.01\n')
        self.command('jexec', '''echo "jexec $*" >> "$TEST_ROOT/commands"
echo LNCKICK called-original-IPC
echo "$$" > "$TEST_ROOT/child-pid"
if [ "$LONG" = 1 ]; then exec /bin/sleep 60; fi
exit "$CALL_RC"
''')

    def command(self, name, script):
        p = self.bin/name
        p.write_text('#!/bin/sh\n'+script)
        p.chmod(0o755)

    def execute(self, body=None, **env):
        script = ('set -u\nR=$TEST_ROOT\nJ=$TEST_ROOT\nLAUNCH_TITLE=TMPS10070\nLAUNCH_AT=12\n' +
                  self.helpers + '\n' + (body or '''lnc_worker > "$R/lnc_kick.txt" 2>&1 & LNC_PID=$!
wait "$LNC_PID" || :
LNC_PID=
cat "$R/lnc_kick.txt"
'''))
        return subprocess.run(['sh', '-c', script], capture_output=True, text=True, timeout=8,
            env=dict(os.environ, PATH=str(self.bin)+os.pathsep+os.environ['PATH'], TEST_ROOT=str(self.root),
                     **(dict(CLOCK='10', CLOCK_RC='0', CALL_RC='0', LONG='0') | env)))

    def test_schedules_monotonically_and_only_executes_requester_in_sony(self):
        result = self.execute()
        self.assertEqual(result.returncode, 0, result.stderr)
        commands = (self.root/'commands').read_text()
        self.assertEqual(commands.count('sleep 1\n'), 2)
        self.assertIn('jexec -d /lnc_kick sony /lnc_kick/eboot.bin\n', commands)
        self.assertNotIn('TMPS10070/eboot', commands)
        self.assertIn('LNCKICK called-original-IPC', result.stdout)
        self.assertIn('lnc-kick-exit-status=0', result.stdout)
        self.assertIn('lnc-kick-worker-status=0 phase=complete', result.stdout)

    def test_late_start_no_sleep_and_exit_status_including_timeout_is_recorded(self):
        for code in ('0', '5', '124', '137'):
            with self.subTest(code=code):
                result = self.execute(CLOCK='50', CALL_RC=code)
                self.assertNotIn('sleep 1\n', (self.root/'commands').read_text())
                self.assertIn('lnc-kick-exit-status='+code, result.stdout)
                self.assertEqual('phase=complete' in result.stdout, code == '0')

    def test_installed_title_required_at_activation_and_user_provider_supported(self):
        self.app.unlink()
        result = self.execute()
        self.assertIn('lnc-kick-target-missing', result.stdout)
        self.assertNotIn('lnc-kick-exit-status=', result.stdout)
        self.assertNotIn('jexec', (self.root/'commands').read_text())
        user_app = self.root/'user/app/TMPS10070/eboot.bin'
        user_app.parent.mkdir(parents=True)
        user_app.write_text('authored fixture')
        self.assertIn('phase=complete', self.execute().stdout)

    def test_bad_clock_fails_before_any_request(self):
        for env in (dict(CLOCK='bad'), dict(CLOCK_RC='1')):
            with self.subTest(env=env):
                result = self.execute(**env)
                self.assertIn('lnc-kick-worker-status=1 phase=clock', result.stdout)
                self.assertFalse((self.root/'commands').exists())

    def test_cleanup_reaps_active_request_and_preserves_partial_output(self):
        result = self.execute('''lnc_worker > "$R/lnc_kick.txt" 2>&1 & LNC_PID=$!
i=0
while [ ! -f "$R/child-pid" ] && [ "$i" -lt 200 ]; do /bin/sleep 0.01; i=$((i+1)); done
[ -f "$R/child-pid" ] || exit 3
lnc_cleanup
cat "$R/lnc_kick.txt"
if kill -0 "$(cat "$R/child-pid")" 2>/dev/null; then exit 4; fi
''', LONG='1')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('LNCKICK called-original-IPC', result.stdout)
        self.assertIn('lnc-kick-interrupted', result.stdout)
        self.assertIn('lnc-kick-worker-status=1 phase=calling', result.stdout)
        self.assertNotIn('phase=complete', result.stdout)

    def test_completed_worker_is_not_signalled_again(self):
        result = self.execute('''lnc_worker > "$R/lnc_kick.txt" 2>&1 & LNC_PID=$!
wait "$LNC_PID" || :
kill() { echo UNEXPECTED-SIGNAL; return 0; }
lnc_cleanup
cat "$R/lnc_kick.txt"
''')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn('UNEXPECTED-SIGNAL', result.stdout)
        self.assertIn('phase=complete', result.stdout)


if __name__ == '__main__':
    unittest.main()
