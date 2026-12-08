"""Python/shell-only stalled-title diagnostics. No compiler, firmware or VM."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import MagicMock, patch

import syscore_dev as dev


class TitleWatchdog(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.log = self.root / 'opgpu-backend.log'
        self.log.write_bytes(b'opgpu: phase=context_create ctx=3 pid=100\n'
                             b'opgpu: phase=draw_batch ctx=3 draws=4\n')
        (self.root / 'state.json').write_text(json.dumps(dict(phase='ready')))
        self.watch = dev.TitleWatchdog(self.root)
        self.arm('deploy-one')

    def arm(self, generation):
        record = dict(generation=generation, run_dir=str(self.root),
                      offset=self.log.stat().st_size, deadline=120)
        (self.root / 'title-watch.json').write_text(json.dumps(record))

    def poll(self, now):
        with patch.object(dev.time, 'monotonic', return_value=now):
            self.watch.poll()

    def test_deadline_ignores_old_draws_and_other_contexts_and_captures_once(self):
        with self.log.open('ab') as stream:
            stream.write(b'opgpu: phase=draw_batch ctx=3 draws=10\n'
                         b'opgpu: phase=draw_batch ctx=2 draws=5\n'
                         b'opgpu: phase=draw_batch ctx=30 draws=1\n')
        with patch.object(dev, 'capture_stacks') as capture:
            self.poll(119)
            capture.assert_not_called()
            self.poll(120)
            self.poll(500)
            capture.assert_called_once()
            self.assertEqual(capture.call_args.kwargs, dict(reason='no-draw', on_idle=None))

    def test_partial_draw_line_is_retained_and_suppresses_capture_when_completed(self):
        with self.log.open('ab') as stream:
            stream.write(b'opgpu: phase=context_create ctx=4 pid=200\n'
                         b'opgpu: phase=draw_batch ctx=4')
        with patch.object(dev, 'capture_stacks') as capture:
            self.poll(10)
            with self.log.open('ab') as stream:
                stream.write(b' submit=1 draws=1\n')
            self.poll(120)
            self.poll(500)
            capture.assert_not_called()

    def test_only_positive_draw_counts_on_new_contexts_disarm(self):
        for count in (b'0', b'-1', b'bad', b'1oops', None):
            with self.subTest(count=count):
                self.arm('deploy-' + str(count))
                self.watch.next_poll = 0
                with self.log.open('ab') as stream:
                    stream.write(b'opgpu: phase=context_create ctx=4 pid=200\n'
                                 b'opgpu: phase=draw_batch ctx=4 submit=1' +
                                 (b' draws=' + count if count is not None else b'') + b'\n')
                with patch.object(dev, 'capture_stacks') as capture:
                    self.poll(120)
                    capture.assert_called_once()

    def test_redeploy_forgets_previous_contexts_and_accepts_arbitrary_new_id(self):
        with self.log.open('ab') as stream:
            stream.write(b'opgpu: phase=context_create ctx=4 pid=200\n')
        self.poll(10)
        self.arm('deploy-two')
        with self.log.open('ab') as stream:
            stream.write(b'opgpu: phase=draw_batch ctx=4 draws=9\n')
        with patch.object(dev, 'capture_stacks') as capture:
            self.poll(120)
            capture.assert_called_once()
        self.arm('deploy-three')
        with self.log.open('ab') as stream:
            stream.write(b'opgpu: phase=context_create ctx=17 pid=300\n'
                         b'opgpu: phase=draw_batch ctx=17 submit=1 draws=20 pipelines_created=2\n')
        with patch.object(dev, 'capture_stacks') as capture:
            self.poll(121)
            self.assertTrue(self.watch.done)
            capture.assert_not_called()

    def test_automatic_capture_drains_console_during_uart_send_and_quiet_receives(self):
        console = MagicMock(buf=b'', pos=0, lines=[])
        channel = MagicMock()
        terminal = MagicMock()
        serial = MagicMock()
        serial.__enter__.return_value = serial
        receives = iter([dev.socket.timeout(), b'thread 12 umtxn\n', dev.socket.timeout(),
                         b'\nDEV-fixture:0\n'])
        last_pumps = 0
        def receive(size):
            nonlocal last_pumps
            self.assertGreater(console.pump.call_count, last_pumps)
            last_pumps = console.pump.call_count
            # Capture must keep operation.lock while servicing the console.
            with self.assertRaisesRegex(ValueError, 'another dev command'):
                with dev.operation(self.root):
                    pass
            part = next(receives)
            if isinstance(part, BaseException):
                raise part
            if b'DEV-fixture' in part:
                console.buf += b'S24-GUEST-EXIT=0\n'
            return part
        serial.recv.side_effect = receive
        with patch.object(dev.socket, 'socket', return_value=serial), patch.object(
                dev.secrets, 'token_hex', return_value='fixture'), patch.object(dev.time, 'sleep'), \
                patch.object(dev.time, 'monotonic', return_value=120):
            dev.wait_for_exit(console, channel, terminal=terminal, watchdog=self.watch)
        self.assertEqual(serial.recv.call_count, 4)
        self.assertGreaterEqual(console.pump.call_count, serial.sendall.call_count + 4)
        self.assertEqual(channel.check_panic.call_count, console.pump.call_count)
        self.assertEqual(terminal.read.call_count, console.pump.call_count)
        self.assertIn('thread 12 umtxn', next(self.root.glob('stacks-no-draw-*.txt')).read_text())

    def test_redeploy_rearms_and_failed_capture_is_not_retried(self):
        with patch.object(dev, 'capture_stacks', side_effect=RuntimeError('incomplete')) as capture:
            with self.assertRaisesRegex(RuntimeError, 'incomplete'):
                self.poll(120)
            self.poll(200)
            self.arm('deploy-two')
            with self.assertRaises(RuntimeError):
                self.poll(201)
            self.assertEqual(capture.call_count, 2)

    def test_idle_socket_timeouts_do_not_extend_command_deadline(self):
        serial = MagicMock()
        serial.__enter__.return_value = serial
        now = 0
        def receive(size):
            nonlocal now
            now = 2
            raise dev.socket.timeout()
        serial.recv.side_effect = receive
        idle = MagicMock()
        with patch.object(dev.socket, 'socket', return_value=serial), patch.object(
                dev.time, 'monotonic', side_effect=lambda: now), patch.object(dev.time, 'sleep'):
            with self.assertRaisesRegex(TimeoutError, 'timed out after 1s'):
                dev.shell(self.root, 'stacks', timeout=1, on_idle=idle)
        serial.recv.assert_called_once()
        self.assertGreater(idle.call_count, 1)

    def test_busy_command_retries_later_and_shutdown_disarms(self):
        with patch.object(dev, 'capture_stacks') as capture:
            with dev.operation(self.root):
                self.poll(120)
            capture.assert_not_called()
            self.poll(121)
            capture.assert_called_once()
            self.arm('deploy-two')
            (self.root / 'state.json').write_text(json.dumps(dict(phase='stopping')))
            self.poll(122)
            capture.assert_called_once()

    def test_missing_log_and_removed_deployment(self):
        self.log.unlink()
        with patch.object(dev, 'capture_stacks') as capture:
            self.poll(120)
            capture.assert_called_once()
            (self.root / 'title-watch.json').unlink()
            self.poll(121)
            capture.assert_called_once()

    def test_on_demand_uses_existing_shell_and_keeps_private_evidence(self):
        with patch.object(dev, 'shell', return_value='thread 12 umtxn\n') as shell:
            dest, text = dev.capture_stacks(self.root, dict(run_dir=str(self.root)))
        self.assertIn('thread 12 umtxn', dest.read_text())
        self.assertEqual(text, 'thread 12 umtxn\n')
        self.assertEqual(shell.call_args.args, (self.root, 'sh /mnt/dev-guest.sh stacks'))
        self.assertLess(shell.call_args.kwargs['guest_timeout'], shell.call_args.kwargs['timeout'])
        with patch.object(dev, 'shell', side_effect=TimeoutError('partial threads')):
            with self.assertRaises(TimeoutError):
                dev.capture_stacks(self.root, dict(run_dir=str(self.root)), reason='no-draw')
        self.assertIn('partial threads', next(self.root.glob('stacks-no-draw-*.txt')).read_text())


class GuestStacks(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.bin = self.root / 'bin'
        self.bin.mkdir()
        self.script = Path(__file__).with_name('syscore_dev_guest.sh')
        self.jail = self.root / 'sony'
        (self.jail / 'lnc_kick').mkdir(parents=True)
        (self.root / 'dev-active-title').write_text('CUSA05952\n')
        (self.root / 'dev-titles').write_text('CUSA05952\n')
        (self.root / 'terminal').write_text('')
        commands = {
            'jls': 'echo 42',
            'sysctl': 'echo "${ARCH:-amd64}"',
            'dtrace': 'echo "dev-stacks guest-pc sampled pid=101 tid=100101 pc=0x1000"',
            'sleep': 'exec /bin/sleep 0.01',
            'timeout': '''echo "timeout $*" >> "$R/calls"
if [ "$1" = --foreground ]; then shift 4; else shift 3; fi
exec "$@"''',
            'ps': '''echo "ps $*" >> "$R/calls"
if [ "$1" = -ax ]; then
    [ "${INVENTORY_FAIL:-0}" = 0 ] || exit 5
    echo "${TITLE_JID:-42} ${TITLE_PID:-101} ${TITLE_COMM:-eboot.bin}"
    echo '42 102 eboot.bin'
    echo '99 103 eboot.bin'
    echo '42 104 SceShellCore.elf'
    echo '42 105 orbis-xlate'
else
    echo 'PID TID TDNAME STAT WCHAN LOCK'
    echo '101 100101 main S umtxn -'
    echo '101 100102 worker S kqread -'
fi''',
            'procstat': '''echo "procstat $*" >> "$R/calls"
if [ "$1" = -b ]; then
    case $2 in
    ${TITLE_PID:-101}) [ "${TITLE_EXITED:-0}" = 0 ] || exit 1
         echo "$2 ${TITLE_COMM:-eboot.bin} 1500000 ${TITLE_PATH:-/jails/sony/user/app/CUSA05952/eboot.bin}" ;;
    102) echo '102 eboot.bin 1500000 /jails/sony/system_ex/app/NPXS20001/eboot.bin' ;;
    104) echo '104 SceShellCore.elf 1500000 -' ;;
    105) echo "105 orbis-xlate 1500000 ${XLATE_PATH:-/root/orbis/orbis-xlate}" ;;
    *) exit 99 ;;
    esac
elif [ "$1" = -kk ]; then
    [ "${STACK_FAIL:-0}" = 0 ] || exit 124
    echo '101 100101 eboot.bin main mi_switch sleepq_wait _umtx_op'
    echo '101 100102 eboot.bin worker mi_switch kern_kevent'
else
    echo "procstat $* thread inventory / kqueue descriptors"
fi''',
        }
        for name, body in commands.items():
            path = self.bin / name
            path.write_text('#!/bin/sh\n' + body + '\n')
            path.chmod(0o755)

    def run_guest(self, action='stacks', **env):
        return subprocess.run(['sh', str(self.script), action], capture_output=True, text=True,
            timeout=5, env=dict(os.environ, PATH=str(self.bin) + os.pathsep + os.defpath,
                                R=str(self.root), J=str(self.jail),
                                PAD_TERMINAL=str(self.root / 'terminal'), **env))

    def service_log(self, text):
        (self.root / 'terminal').write_text(text)

    def test_exact_executable_and_jail_selection_without_argv_path(self):
        result = self.run_guest()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('dev-stacks target pid=101 title=CUSA05952', result.stdout)
        self.assertIn('100101', result.stdout)
        self.assertIn('100102', result.stdout)
        self.assertIn('umtxn', result.stdout)
        self.assertIn('kqread', result.stdout)
        calls = (self.root / 'calls').read_text()
        for mode in ('-kk', '-t', '-f'):
            self.assertIn(f'procstat {mode} 101', calls)
            self.assertNotIn(f'procstat {mode} 102', calls)
        self.assertNotIn('procstat -b 103', calls)
        self.assertIn('procstat -b 104', calls)
        self.assertNotIn('procstat -kk 104', calls)
        self.assertIn('-o pid,tid,tdname,state,wchan,lockname', calls)
        self.assertIn('guest-pc sampled pid=101 tid=100101', result.stdout)
        self.assertIn('unsampled sleepers', result.stdout)
        result = self.run_guest(ARCH='aarch64')
        self.assertIn('guest-pc unavailable', result.stdout)
        self.assertNotIn('guest-pc sampled', result.stdout)

    def test_service_pid_accepts_p9fs_dash_and_arbitrary_comm(self):
        for marker in ('[AppMgr Trace]: New Process, pid=0x65, created.',
                       '[Syscore App] new pid=0x65[Syscore App] attributeExe= 0'):
            with self.subTest(marker=marker):
                self.service_log('[Syscore App] createApp CUSA05952\n' + marker + '\n'
                                 '[AppMgr Trace]: New Process, pid=0x66, created.\n'
                                 '[Syscore App] EVFILT_PROC NOTE_EXIT received : pid=0x66\n')
                result = self.run_guest(TITLE_PATH='-', TITLE_COMM='ln4-title-worker')
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn('service-pid=101 (requires jail=42)', result.stdout)
                self.assertIn('dev-stacks target pid=101 title=CUSA05952', result.stdout)
                self.assertIn('101 ln4-title-worker 1500000 -', result.stdout)

    def test_service_pid_is_tried_before_path_fallback(self):
        self.service_log('[Syscore App] createApp CUSA05952\n'
                         '[AppMgr Trace]: New Process, pid=0x69, created.\n')
        result = self.run_guest(XLATE_PATH='-')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('dev-stacks target pid=105 title=CUSA05952', result.stdout)
        self.assertNotIn('procstat -b 101', (self.root / 'calls').read_text())
        result = self.run_guest()  # Contradictory service executable: use the path fallback.
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('dev-stacks target pid=101 title=CUSA05952', result.stdout)
        self.assertLess(result.stdout.index('=== dev-stacks executable pid=105'),
                        result.stdout.index('=== dev-stacks executable pid=101'))

    def test_service_pid_hex_conversion(self):
        self.service_log('[Syscore App] createApp CUSA05952\n'
                         '[AppMgr Trace]: New Process, pid=0xAbCd, created.\n')
        result = self.run_guest(TITLE_PID='43981', TITLE_PATH='-')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('dev-stacks target pid=43981 title=CUSA05952', result.stdout)

    def test_path_fallback_has_no_comm_or_title_policy(self):
        (self.root / 'dev-active-title').write_text('TMPS10071\n')
        result = self.run_guest(TITLE_COMM='custom-worker',
                                TITLE_PATH='/jails/sony/system_ex/app/TMPS10071/eboot.bin')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('dev-stacks target pid=101 title=TMPS10071', result.stdout)

    def test_failed_match_exports_inventory_and_every_executable_probe(self):
        result = self.run_guest(TITLE_PATH='-', TITLE_COMM='ln4-title-worker')
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('processes=0', result.stdout)
        self.assertIn('42 101 ln4-title-worker', result.stdout)
        self.assertIn('99 103 eboot.bin', result.stdout)
        for pid in (101, 102, 104, 105):
            self.assertIn(f'=== dev-stacks executable pid={pid} ===', result.stdout)
            self.assertIn(f'command: procstat -b {pid}\n', result.stdout)
        self.assertIn('/jails/sony/system_ex/app/NPXS20001/eboot.bin', result.stdout)
        for probe in self.root.glob('thread-stacks.*/bin-*'):
            self.assertIn(probe.read_text(), result.stdout)
        self.assertNotIn('dev-stacks target pid=', result.stdout)
        self.assertNotIn('procstat -kk', (self.root / 'calls').read_text())

    def test_log_pid_requires_live_jail_and_consistent_executable(self):
        self.service_log('[Syscore App] createApp CUSA05952\n'
                         '[AppMgr Trace]: New Process, pid=0x65, created.\n')
        for env in (dict(TITLE_JID='99', TITLE_PATH='-'),
                    dict(TITLE_PATH='/jails/sony/system_ex/app/NPXS20001/eboot.bin'),
                    dict(TITLE_EXITED='1')):
            with self.subTest(env=env):
                (self.root / 'calls').unlink(missing_ok=True)
                result = self.run_guest(**env)
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn('processes=0', result.stdout)
                self.assertNotIn('procstat -kk', (self.root / 'calls').read_text())
                if env.get('TITLE_JID') == '99':
                    self.assertNotIn('procstat -b 101', (self.root / 'calls').read_text())
                if env.get('TITLE_EXITED'):
                    self.assertIn('probe-status=1', result.stdout)

    def test_log_association_rejects_exited_old_and_other_launches(self):
        launch = ('[Syscore App] createApp CUSA05952\n'
                  '[AppMgr Trace]: New Process, pid=0x65, created.\n')
        for text in (launch + '[Syscore App] EVFILT_PROC NOTE_EXIT received : pid=0x65\n',
                     launch + '[Syscore App] createApp CUSA05952\n',
                     '[Syscore App] createApp CUSA059520\n'
                     '[AppMgr Trace]: New Process, pid=0x65, created.\n',
                     '[Syscore App] createApp CUSA05952\n'
                     '[Syscore App] createApp NPXS21010\n'
                     '[AppMgr Trace]: New Process, pid=0x65, created.\n'):
            with self.subTest(log=text):
                self.service_log(text)
                result = self.run_guest(TITLE_PATH='-')
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn('service-pid=unavailable', result.stdout)
                self.assertNotIn('dev-stacks target pid=', result.stdout)

    def test_latest_launch_replaces_old_pid_and_missing_log_allows_path_fallback(self):
        self.service_log('S24-TERMINAL [Syscore App] createApp CUSA05952\r\n'
                         'S24-TERMINAL [AppMgr Trace]: New Process, pid=0x69, created.\r\n'
                         'S24-TERMINAL [Syscore App] createApp CUSA05952\r\n'
                         'S24-TERMINAL [AppMgr Trace]: New Process, pid=0x65, created.\r\n')
        result = self.run_guest(TITLE_PATH='-')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('service-pid=101', result.stdout)
        (self.root / 'terminal').unlink()
        result = self.run_guest(TITLE_COMM='custom-worker')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('service-pid=unavailable', result.stdout)
        self.assertIn('dev-stacks target pid=101', result.stdout)

    def test_exited_title_bad_inventory_and_probe_timeout_are_visible(self):
        for env, marker, rc in ((dict(TITLE_EXITED='1'), 'processes=0', 1),
                                (dict(INVENTORY_FAIL='1'), 'incomplete inventory', 1),
                                (dict(STACK_FAIL='1'), 'probe-status=124', 0)):
            with self.subTest(env=env):
                result = self.run_guest(**env)
                self.assertEqual(result.returncode, rc, result.stdout + result.stderr)
                self.assertIn(marker, result.stdout)

    def test_no_launch_fails_without_inspecting_a_service(self):
        (self.root / 'dev-active-title').unlink()
        self.assertNotEqual(self.run_guest().returncode, 0)
        self.assertFalse((self.root / 'calls').exists())


if __name__ == '__main__':
    unittest.main()
