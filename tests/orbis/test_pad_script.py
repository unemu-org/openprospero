"""Offline parsing, generated shell execution, failures and result correlation."""
import argparse
import base64
import gzip
import json
import os
import re
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import pad_script
import syscore_explore as s24
import syscore_trace
import syscore_dev
from smoke import Channel
import time


class PadScript(unittest.TestCase):
    @staticmethod
    def login_replay():
        # Keep the recorded fixture verbatim; add authored events for the new
        # gates, which the older, deliberately small excerpt does not include.
        mac = Path(s24.HERE, 'fixtures/pad_login_mac_loop2.txt').read_text().splitlines(True)
        return (''.join(mac[:3]) + 'Event OnControllerActivated\n' + ''.join(mac[3:16]) +
                'OnFocusActiveSceneChanged [TopMenuBG : Scene] -> [UserSelectScene : UserSelectScene]\n'
                'D/89671:0x1234:NEW_USER\nD/93790 start\n' + ''.join(mac[16:]))

    def test_capture_timing_places_recovery_acknowledgement_before_watcher(self):
        evidence = json.loads(Path(s24.HERE, 'fixtures/pad_login_mac_loop2_timing.json').read_text())
        events = {e['terminal_line']: e for e in evidence['terminal']}
        mac = Path(s24.HERE, 'fixtures/pad_login_mac_loop2.txt').read_text()
        for event in events.values():
            self.assertIn(event['text'], mac)
        # Compare producer/UI events on the same trace clock, not KLD uptime.
        inputs = evidence['inputs']
        self.assertLess(inputs[0]['trace_ms'], events[1823]['trace_ms'])
        for ps in (inputs[1], inputs[3]):
            self.assertIn('buttons 80000000', ps['journal'])
            self.assertLess(ps['trace_ms'], events[2281]['trace_ms'])
        cross = inputs[5]
        self.assertIn('actual_ms 210051', cross['journal'])
        self.assertIn('buttons 00004000', cross['journal'])
        self.assertLess(events[2281]['trace_ms'], cross['trace_ms'])
        self.assertEqual(events[2309]['trace_ms'] - cross['trace_ms'], 270)
        self.assertEqual(events[2401]['trace_ms'] - cross['trace_ms'], 1791)
        self.assertLess(events[2401]['trace_ms'], events[2433]['trace_ms'])

    def test_recorded_nmdm_stream_is_live_and_drives_login(self):
        # Recorded text plus explicitly authored new-gate events (see above).
        recorded = self.login_replay().encode()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, results = root / 'nmdm-console.log', root / 'results.log'
            source.touch()
            terminal = syscore_dev.TerminalStream(root / 'terminal.txt')
            self.addCleanup(terminal.close)
            channel = Channel(str(results), None)
            self.addCleanup(channel.close)
            with results.open('wb') as wire:
                forwarder = subprocess.Popen(['sh', str(Path(s24.HERE, 'syscore_dev_guest.sh')), 'terminal'],
                    stdout=wire, stderr=subprocess.STDOUT,
                    env=dict(os.environ, R=tmp, PAD_TERMINAL=str(source)))
                try:
                    # Replay a recorded stream after the forwarder starts,
                    # including a write split inside the first gate string.
                    split = recorded.index(b'EVENT_WATCH') + 4
                    with source.open('ab', buffering=0) as drain:
                        drain.write(recorded[:split])
                        terminal.read(channel)
                        drain.write(recorded[split:])
                    deadline = time.monotonic() + 4
                    while (root / 'terminal.txt').read_bytes() != recorded:
                        self.assertLess(time.monotonic(), deadline, results.read_bytes())
                        time.sleep(0.02)
                        terminal.read(channel)
                    self.assertIsNone(forwarder.poll())  # Artifact exists during the session.
                    result, writes = self.execute(pad_script.login_plan(20), terminal=source)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertEqual(result.stdout.count('pad-login observed'), 10)
                    self.assertEqual(len(writes), 6)  # Optional recovery/select slots skipped.
                finally:
                    forwarder.terminate()
                    forwarder.wait(timeout=3)
            self.assertFalse((root / 'dev-terminal.pipe').exists())

    def execute_login(self, delay=100, missing='none', fail='none', attempts=1,
                      budget=60, changed_focus=False, select_focus='', heartbeat=0,
                      heartbeat_at='before-watch', stack_rc=0):
        # Replay recorded excerpts plus authored new-gate events in response
        # to inputs. Clock/input/diagnostic commands are doubles; the exact
        # generated guest script runs.
        prologue = r'''
sysctl() {
    read clock < "$CLOCK"
    read phase due < "$PHASE"
    case "$2" in
    debug.s24_pad.control)
        clock=$((clock + 50)); echo "$clock" > "$CLOCK"
        if [ "$clock" -ge "$due" ]; then
            case "$phase" in
            ready)
                if [ "$MISSING" != ready ]; then
                    cat "$FIX/ready" >> "$PAD_TERMINAL"
                    echo 'modal 0' > "$PHASE"
                fi ;;
            watch)
                cat "$FIX/watch" >> "$PAD_TERMINAL"
                if [ "$MISSING" = user ]; then echo 'watch-ready 0' > "$PHASE"
                else echo "user $((clock + DELAY))" > "$PHASE"; fi ;;
            user)
                cat "$FIX/user" >> "$PAD_TERMINAL"
                if [ "$SELECT_FOCUS" = neutral ]; then
                    echo "focus-away $((clock + 500))" > "$PHASE"
                else echo 'user-ready 0' > "$PHASE"; fi ;;
            focus-away)
                cat "$FIX/other-focus" >> "$PAD_TERMINAL"
                echo 'other 0' > "$PHASE" ;;
            account)
                cat "$FIX/account" >> "$PAD_TERMINAL"
                echo 'account-ready 0' > "$PHASE" ;;
            home)
                cat "$FIX/home" >> "$PAD_TERMINAL"
                echo 'home-ready 0' > "$PHASE" ;;
            esac
        fi
        echo "42:0:00000000:$clock" ;;
    debug.s24_pad.control=42:*)
        echo "$2" >> "$WRITES"
        case "$2" in *"$FAIL") return 7 ;; esac
        case "$2" in
        *:80000000) return 91 ;;
        *:00004000)
            case "$phase" in
            modal)
                if [ "$MISSING" != watch ]; then
                    cat "$FIX/closed" >> "$PAD_TERMINAL"
                    if [ "$HEARTBEAT" -ge 16000 ] && [ "$HEARTBEAT_AT" = before-watch ]; then
                        echo 'hung 0' > "$PHASE"
                    else echo "watch $((clock + DELAY))" > "$PHASE"; fi
                elif [ "$CHANGED_FOCUS" = 1 ]; then
                    cat "$FIX/closed" >> "$PAD_TERMINAL"
                    echo 'other 0' > "$PHASE"
                fi ;;
            user-ready)
                read count < "$COUNT"; count=$((count + 1)); echo "$count" > "$COUNT"
                if [ "$SELECT_FOCUS" = after-press ]; then
                    cat "$FIX/other-focus" >> "$PAD_TERMINAL"
                elif [ "$MISSING" != selected ] && [ "$count" -ge "$ATTEMPTS" ]; then
                    cat "$FIX/selected" >> "$PAD_TERMINAL"
                    echo "account $((clock + DELAY))" > "$PHASE"
                fi ;;
            left-released) echo "home $((clock + DELAY))" > "$PHASE" ;;
            *) return 92 ;;
            esac ;;
        *:00000080) [ "$phase" = account-ready ] || return 93; echo 'left-held 0' > "$PHASE" ;;
        *:00000000)
            # Attachment is permitted only after ShellUI's successful notify.
            [ "$phase" != ready ] || [ "$2" = debug.s24_pad.control=42:0:00000000 ] || return 95
            [ "$phase" != left-held ] || echo 'left-released 0' > "$PHASE" ;;
        esac ;;
    *) return 94 ;;
    esac
}
sleep() { :; }
ps() {
    echo '42 101 eboot.bin eboot.bin'
    echo '42 102 SceShellCore.elf /system/sys/SceShellCore.elf'
    echo '42 103 eboot.bin /user/app/OTHER0001/eboot.bin'
    echo '99 104 eboot.bin /system_ex/app/NPXS20001/eboot.bin'
}
timeout() { echo "timeout $*" >&2; shift 3; "$@"; }
procstat() {
    if [ "$1" = -b ]; then
        case $2 in
        101) echo '101 eboot.bin 1500000 /jails/sony/system_ex/app/NPXS20001/eboot.bin' ;;
        *) echo "$2 eboot.bin 1500000 /user/app/OTHER0001/eboot.bin" ;;
        esac
    else echo "procstat $*"; return "$STACK_RC"; fi
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'clock').write_text('1000\n')
            (root / 'phase').write_text(f'ready {1000 + delay}\n')
            (root / 'count').write_text('0\n')
            mac = Path(s24.HERE, 'fixtures/pad_login_mac_loop2.txt').read_text().splitlines(True)
            legion = Path(s24.HERE, 'fixtures/pad_login_legion_dev4.txt').read_text()
            watch = mac[10:13] if missing == 'event-watch' else mac[10:14]
            activation = '' if missing == 'activation' else 'Event OnControllerActivated\n'
            focus = ('OnFocusActiveSceneChanged [TopMenuBG : Scene] '
                     '-> [UserSelectScene : UserSelectScene]\n')
            other = ('OnFocusActiveSceneChanged [UserSelectScene : UserSelectScene] '
                     '-> [SimpleMenuScene : SimpleMenuScene]\n')
            item = '' if missing == 'item-focus' else 'D/89671:0x1234:NEW_USER\n'
            lost = f'No heart beat of Shell UI has been observed for {heartbeat} msec\n'
            parts = dict(ready=legion, closed=''.join(mac[8:10]), watch=''.join(watch),
                         user=''.join(mac[14:16]) + focus + item,
                         selected='D/93790 start\n', account=''.join(mac[16:18]),
                         **{'other-focus': other},
                         home=''.join(mac[18:19] if missing == 'home' else mac[18:]))
            parts['ready'] += activation
            if heartbeat and heartbeat_at == 'before-watch':
                parts['closed'] += lost
            if heartbeat and heartbeat_at == 'after-watch':
                parts['watch'] += lost
            if missing == 'item-focus':
                parts['watch'] += 'D/89671:0x1234:NEW_USER\n'
            if select_focus == 'before-press':
                parts['user'] += other
            for name, text in parts.items():
                (root / name).write_text(text)
            # Stale markers may not satisfy the new login after readiness.
            (root / 'terminal').write_text('Event OnControllerActivated\n' + focus + 'D/89671:0x1234\n' +
                                          'D/93790 start\n' + lost + ''.join(mac[15:]))
            steps = pad_script.login_plan(budget)
            result = subprocess.run(['sh', '-c', prologue + pad_script.guest_script(steps)],
                env=dict(os.environ, CLOCK=str(root / 'clock'), PHASE=str(root / 'phase'),
                         PAD_TERMINAL=str(root / 'terminal'), WRITES=str(root / 'writes'),
                         COUNT=str(root / 'count'), FIX=tmp, ATTEMPTS=str(attempts),
                         PAD_START='1000', JID='42', DELAY=str(delay), MISSING=missing, FAIL=fail,
                         CHANGED_FOCUS=str(int(changed_focus)), SELECT_FOCUS=select_focus,
                         HEARTBEAT=str(heartbeat), HEARTBEAT_AT=heartbeat_at, STACK_RC=str(stack_rc)),
                capture_output=True, text=True, timeout=10)
            writes = (root / 'writes').read_text().splitlines()
            return result, writes, pad_script.summarize(
                steps, result.stdout + f'pad-script-worker-rc={result.returncode}\n', '')

    def test_login_follows_recorded_recovery_then_watch_then_user_at_both_speeds(self):
        for delay in (100, 2000):
            with self.subTest(delay=delay):
                result, writes, summary = self.execute_login(delay)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertTrue(summary['complete'])
                self.assertEqual([s['status'] for s in summary['steps']],
                                 ['applied'] * 3 + ['skipped'] * 4 + ['applied'] * 2 +
                                 ['skipped'] * 4 + ['applied'] * 4)
                self.assertEqual([w.rsplit(':', 1)[-1] for w in writes],
                                 ['00000000', '00004000', '00000000',
                                  '00004000', '00000000', '00000080',
                                  '00000000', '00004000', '00000000', '00000000'])
                observed = [line.split()[2] for line in result.stdout.splitlines()
                            if line.startswith('pad-login observed')]
                self.assertEqual(observed, ['shellui-ready', 'recovery-dialog', 'watch-start',
                    'event-watch', 'user-panel', 'user-focus', 'user-selected', 'account-confirm', 'account-ready',
                    'logged-in', 'home-focus'])

    def test_legion_modal_without_watch_is_acknowledged_with_bounded_retries(self):
        result, writes, summary = self.execute_login(missing='watch')
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('recovery acknowledgement retries exhausted', result.stdout)
        self.assertEqual(sum(w.endswith(':00004000') for w in writes), 3)
        self.assertFalse(any(w.endswith(':80000000') for w in writes))
        self.assertFalse(summary['complete'])
        self.assertTrue(writes[-1].endswith(':00000000'))

    def test_changed_focus_revokes_recovery_cross_permission(self):
        result, writes, summary = self.execute_login(missing='watch', changed_focus=True, budget=20)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('deadline waiting for watch-start', result.stdout)
        self.assertEqual(sum(w.endswith(':00004000') for w in writes), 1)
        self.assertFalse(summary['complete'])

    def test_slow_watcher_after_modal_closes_and_slow_user_panel(self):
        result, writes, summary = self.execute_login(delay=7000)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue(summary['complete'])
        self.assertEqual(sum(w.endswith(':00004000') for w in writes), 3)
        self.assertFalse(any(w.endswith(':80000000') for w in writes))

    def test_watch_start_without_thread_readiness_never_permits_ps(self):
        result, writes, summary = self.execute_login(missing='event-watch', budget=20)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('observed watch-start', result.stdout)
        self.assertIn('deadline waiting for event-watch', result.stdout)
        self.assertFalse(any(w.endswith(':80000000') for w in writes))
        self.assertFalse(summary['complete'])

    def test_unrecognized_modal_never_authorizes_a_cross(self):
        with tempfile.TemporaryDirectory() as tmp:
            terminal = Path(tmp, 'terminal')
            terminal.write_text('sceLoginMgrServerNotifyShellUIState():0x00000000\n'
                'OnFocusActiveSceneChanged [OtherScene : Scene] -> [Parent_Noname : FrameModalScene]\n')
            result, writes = self.execute(pad_script.login_plan(2), terminal=terminal)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('deadline waiting for watch-start', result.stdout)
        self.assertEqual(writes, ['debug.s24_pad.control=42:1:00000000'] * 2)

    def test_dropped_select_is_retried_only_after_focus_and_neutral_interval(self):
        result, writes, summary = self.execute_login(attempts=2)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertFalse(any(w.endswith(':80000000') for w in writes))
        self.assertEqual(sum(w.endswith(':00004000') for w in writes), 4)
        selects = [s for s in summary['steps'] if s.get('role') == 'select']
        self.assertEqual([s['status'] for s in selects], ['applied'] * 4 + ['skipped'] * 2)
        for step in selects[:4]:
            self.assertIn(f'pad-step {step["index"]} ', result.stdout)
            line = next(line for line in result.stdout.splitlines()
                        if line.startswith(f'pad-step {step["index"]} '))
            self.assertTrue(line.endswith(f'attempt {step["attempt"]}'), line)
        for press, release in zip(selects[::2][:2], [summary['steps'][2], selects[1]]):
            self.assertGreaterEqual(press['uptime_ms'] - release['uptime_ms'], 1000)
        self.assertGreaterEqual(selects[2]['uptime_ms'] - selects[1]['uptime_ms'],
                                pad_script.LOGIN_RETRY_MS)
        self.assertIn('pad-step-skipped 11 attempt 3', result.stdout)
        self.assertTrue(summary['complete'])

    def test_select_retries_are_bounded_and_account_wait_requires_selection(self):
        result, writes, summary = self.execute_login(missing='selected')
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('user select retries exhausted', result.stdout)
        self.assertEqual(sum(w.endswith(':00004000') for w in writes), 4)
        self.assertNotIn('waiting account-confirm', result.stdout)
        self.assertFalse(summary['complete'])

    def test_focus_left_user_select_fails_with_scene_and_no_further_cross(self):
        for focus, crosses in (('before-press', 1), ('neutral', 1), ('after-press', 2)):
            with self.subTest(focus=focus):
                result, writes, summary = self.execute_login(select_focus=focus)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn('user select focus moved to [SimpleMenuScene : SimpleMenuScene]', result.stdout)
                self.assertEqual(sum(w.endswith(':00004000') for w in writes), crosses)
                self.assertFalse(any(w.endswith(':00000080') for w in writes))
                self.assertFalse(summary['complete'])

    def test_controller_activation_is_required_without_sending_ps(self):
        result, writes, summary = self.execute_login(missing='activation', budget=20)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('controller not activated', result.stdout)
        self.assertEqual(sum(w.endswith(':00004000') for w in writes), 1)
        self.assertFalse(any(s['button'] == 'ps' for s in pad_script.login_plan(60)))
        self.assertFalse(any(w.endswith(':80000000') for w in writes))
        self.assertFalse(summary['complete'])
        result, writes, summary = self.execute_login(missing='user')
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('deadline waiting for user-panel', result.stdout)
        self.assertFalse(any(w.endswith(':80000000') for w in writes))
        self.assertFalse(summary['complete'])

    def test_item_focus_must_follow_user_panel(self):
        result, writes, summary = self.execute_login(missing='item-focus', budget=20)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('deadline waiting for user-focus', result.stdout)
        self.assertEqual(sum(w.endswith(':00004000') for w in writes), 1)
        self.assertFalse(summary['complete'])

    def test_heartbeat_loss_fails_early_and_captures_only_target_jail_stacks(self):
        for heartbeat in (16000, 32000):
            with self.subTest(heartbeat=heartbeat):
                result, writes, summary = self.execute_login(heartbeat=heartbeat, budget=900)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn('pad-login failed: ShellUI heartbeat lost before watch-start', result.stdout)
                self.assertIn('timeout -k 2 10 procstat -kk 101 102', result.stdout)
                self.assertIn('procstat -kk 101 102', result.stdout)
                self.assertNotIn('procstat -kk 101 102 103', result.stdout)
                self.assertEqual(sum(w.endswith(':00004000') for w in writes), 1)
                self.assertTrue(writes[-1].endswith(':00000000'))
                self.assertLess(max(map(int, re.findall(r'uptime_ms ([0-9]+)', result.stdout))), 10000)
                self.assertFalse(summary['complete'])
        result, _, summary = self.execute_login(heartbeat=15999)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertTrue(summary['complete'])

    def test_heartbeat_is_scoped_to_ready_before_watch_and_diagnostic_failure_is_reported(self):
        for at in ('stale', 'after-watch'):
            with self.subTest(at=at):
                result, _, summary = self.execute_login(heartbeat=16000, heartbeat_at=at)
                self.assertEqual(result.returncode, 0, result.stdout)
                self.assertTrue(summary['complete'])
                self.assertNotIn('procstat', result.stdout)
        result, _, summary = self.execute_login(heartbeat=16000, stack_rc=7)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('heartbeat procstat-rc=7', result.stdout)
        self.assertIn('pad-login failed: ShellUI heartbeat lost before watch-start', result.stdout)
        self.assertFalse(summary['complete'])

    def test_login_shared_deadline_missing_marker_and_input_failure(self):
        self.assertEqual(pad_script.login_plan(900)[0]['budget_ms'], 900000)
        self.assertEqual(pad_script.login_plan(10)[0]['budget_ms'], 10000)
        result, writes = self.execute(pad_script.login_plan(1), terminal='/no-such-terminal-log')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('deadline waiting for shellui-ready after terminal line 0', result.stdout)
        self.assertEqual(writes, ['debug.s24_pad.control=42:0:00000000'])
        for missing, stage in (('watch', 'watch-start'), ('home', 'home-focus')):
            result, writes, summary = self.execute_login(missing=missing, budget=10)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertFalse(summary['complete'])
            self.assertIn(f'deadline waiting for {stage}', result.stdout)
            # Every retry and gate uses the original launch deadline.
            self.assertTrue(all(int(ms) < 11000 for ms in
                                re.findall(r'uptime_ms ([0-9]+)', result.stdout)))
            self.assertTrue(writes[-1].endswith(':00000000'))
        result, writes, summary = self.execute_login(fail='00000080')
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(summary['steps'][13]['status'], 'failed')
        self.assertFalse(summary['complete'])
        self.assertTrue(writes[-1].endswith(':00000000'))

    def test_configured_login_budget_allows_mac_tcg_at_450_seconds(self):
        with tempfile.TemporaryDirectory() as tmp:
            terminal = Path(tmp, 'terminal')
            terminal.write_text(self.login_replay())
            result, writes = self.execute(pad_script.login_plan(900), terminal=terminal, elapsed_ms=450000)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('pad-script-complete', result.stdout)
            result, _ = self.execute(pad_script.login_plan(240), terminal=terminal, elapsed_ms=450000)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('deadline', result.stdout)

    def test_skipped_optional_slots_preserve_dense_producer_correlation(self):
        steps = pad_script.login_plan(60)
        output = ('pad-step 0 scheduled_ms 0 actual_ms 0 uptime_ms 1000 attached 1 buttons 00000000 rc 0\n'
                  'pad-step-skipped 1 attempt 1\npad-step-skipped 13\n'
                  'pad-step 7 scheduled_ms 0 actual_ms 100 uptime_ms 1100 attached 1 buttons 00004000 rc 0 attempt 1\n')
        trace = ('pad-script-set index 0 trace_ms 20 attached 1 buttons 00000000 error 0\n'
                 'pad-script-set index 1 trace_ms 120 attached 1 buttons 00004000 error 0\n')
        summary = pad_script.summarize(steps, output, trace)
        self.assertEqual(summary['steps'][1]['status'], 'skipped')
        self.assertEqual(summary['steps'][13]['status'], 'unobserved')
        self.assertEqual(summary['steps'][7]['trace_ms'], 120)

    def test_dev_login_defaults_and_explicit_timed_script_compatibility(self):
        with tempfile.TemporaryDirectory() as tmp:
            module = Path(tmp, 's24_pad_test.ko')
            module.write_bytes(b'authored module')
            args = argparse.Namespace(wait=20, pad_module=module, pad_script=None, dev_cmd='up')
            self.assertEqual(s24.pad_config(args)[0]['mode'], 'login')
            args.pad_script = '0:attach'
            self.assertNotIn('mode', s24.pad_config(args)[0])
            args.pad_login = True
            with self.assertRaisesRegex(ValueError, 'mutually exclusive'):
                s24.pad_config(args)
            args.pad_script, args.pad_module = None, None
            with self.assertRaisesRegex(ValueError, '--pad-module'):
                s24.pad_config(args)
            argv = ['syscore', '--out', tmp, 'dev', 'up', '--label', 'login',
                    '--pad-login', '--pad-module', str(module)]
            with patch.object(s24.sys, 'argv', argv), patch.object(s24, 'launch_requester_config'), patch(
                    'syscore_dev.validate_up'), patch('syscore_dev.main', return_value=0) as main:
                self.assertEqual(s24.main(), 0)
            self.assertTrue(main.call_args.args[0].pad_login)

    def test_masks_composition_release_and_reconnect(self):
        text = ("0:attach,1:press:ps,1:press:cross,1.250:release:ps,"
                "2:press:circle,3:press:up,4:press:right,5:press:down,"
                "6:press:left,7:detach,8:attach")
        steps = pad_script.parse(text, 10)
        self.assertEqual([s['buttons'] for s in steps],
                         [0, 0x80000000, 0x80004000, 0x4000, 0x6000,
                          0x6010, 0x6030, 0x6070, 0x60f0, 0, 0])
        self.assertEqual(steps[3]['scheduled_ms'], 1250)
        self.assertFalse(steps[-2]['attached'])
        self.assertTrue(steps[-1]['attached'])
        self.assertEqual(pad_script.parse(None, 10), [])

    def test_invalid_input_is_rejected_before_guest_execution(self):
        for text in ('', '0:press:ps', '0:attach,1:press:square',
                     '0:attach,1:press', '0:attach:ps', '0:release:cross',
                     '1:attach,0:detach', '-1:attach', 'nan:attach',
                     '0.0001:attach', '10:attach', '0:attach,',
                     '0:attach,1:detach,2:press:ps', '0:attach;id',
                     '0:attach,1:press:$(id)', ','.join(['0:attach'] * 1025)):
            with self.subTest(text=text), self.assertRaises(ValueError):
                pad_script.parse(text, 10)
        self.assertEqual(len(pad_script.parse(','.join(['0:attach'] * 1024), 1)), 1024)

    def test_scale_preserves_default_and_stretches_launch_offsets_and_pulses(self):
        script = '60:attach,130:press:ps,132:release:ps,170:press:ps,172:release:ps'
        original = pad_script.parse(script, 600)
        self.assertEqual(original, pad_script.parse(script, 600, scale='1'))
        stretched = pad_script.parse(script, 600, scale='2.5')
        self.assertEqual([s['scheduled_ms'] for s in stretched],
                         [150000, 325000, 330000, 425000, 430000])
        self.assertEqual([s['buttons'] for s in stretched], [s['buttons'] for s in original])
        # Extended S28 plans and their scaled variants require explicit budgets.
        long = '60:attach,820:press:cross,821:release:cross'
        with self.assertRaisesRegex(ValueError, 'at most 600'):
            pad_script.parse(long, 1800, scale=2)
        self.assertEqual(pad_script.parse(long, 1800, scale=2, max_seconds=1700)[-1]['scheduled_ms'],
                         1642000)
        with self.assertRaisesRegex(ValueError, 'less than --wait'):
            pad_script.parse(long, 1642, scale=2, max_seconds=1700)

    def test_scale_and_duration_validation(self):
        for scale in ('0', '-1', 'nan', 'inf', '-inf', 'bad'):
            with self.subTest(scale=scale), self.assertRaisesRegex(ValueError, 'finite and positive'):
                pad_script.parse('0:attach', 60, scale=scale)
        for limit in (0, -1, 86401, 2.5):
            with self.subTest(limit=limit), self.assertRaisesRegex(ValueError, '1..86400'):
                pad_script.parse('0:attach', 60, max_seconds=limit)
        for options in (dict(scale=2), dict(max_seconds=1200)):
            with self.assertRaisesRegex(ValueError, 'requires --pad-script'):
                pad_script.parse(None, 60, **options)
        with self.assertRaisesRegex(ValueError, 'at most 600'):
            pad_script.parse('0:attach,1:detach', 60, scale='1e999999')
        steps = pad_script.parse('0:attach,0.001:detach', 1, scale='0.5')
        self.assertEqual([s['scheduled_ms'] for s in steps], [0, 1])
        with self.assertRaisesRegex(ValueError, 'ordered before scaling'):
            pad_script.parse('0.002:attach,0.001:detach', 1, scale='0.01')

    def test_script_must_finish_neutral_within_600_seconds(self):
        for text in ('0:attach,1:press:cross',
                     '0:attach,0:press:cross,0:press:circle,1:release:cross'):
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, 'end neutral.*release.*detach'):
                pad_script.parse(text, 10)
        for text in ('0:attach,601:detach', '600.001:attach'):
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, 'at most 600 seconds'):
                pad_script.parse(text, 1000)
        for end in ('600:detach', '600:release:cross'):
            steps = pad_script.parse('0:attach,1:press:cross,' + end, 601)
            self.assertEqual(steps[-1]['buttons'], 0)

    def test_unsupported_buttons_refused_for_press_and_release(self):
        for button in ('triangle', 'options'):
            self.assertIn(button, pad_script.BUTTONS)  # Retain names for future kernel support.
            for action in ('press', 'release'):
                with self.subTest(button=button, action=action), self.assertRaisesRegex(
                        ValueError, f'{button} .*unsupported.*EINVAL.*supported buttons'):
                    pad_script.parse(f'0:attach,0:{action}:{button}', 1)
        self.assertNotIn('triangle', pad_script.supported_buttons())
        self.assertNotIn('options', pad_script.supported_buttons())

    def execute(self, steps, fail='none', terminal='', elapsed_ms=0):
        # Fake only the native sysctl/clock and sleep. Execute the exact generated
        # guest script, with a clock advancing across subprocesses in a file.
        prologue = r'''
sysctl() {
    case "$2" in
    debug.s24_pad.control)
        read clock < "$CLOCK"
        echo "$((clock + 50))" > "$CLOCK"
        echo "42:0:00000000:$clock" ;;
    debug.s24_pad.control=42:*)
        echo "$2" >> "$WRITES"
        case "$2" in *"$FAIL") return 7 ;; esac ;;
    *) return 9 ;;
    esac
}
sleep() { :; }
'''
        with tempfile.TemporaryDirectory() as tmp:
            clock, writes = Path(tmp, 'clock'), Path(tmp, 'writes')
            clock.write_text(f'{1000 + elapsed_ms}\n')
            result = subprocess.run(['sh', '-c', prologue + pad_script.guest_script(steps)],
                                    env=dict(os.environ, CLOCK=str(clock), WRITES=str(writes),
                                             PAD_START='1000', JID='42', FAIL=fail,
                                             PAD_TERMINAL=str(terminal)),
                                    capture_output=True, text=True, timeout=5)
            return result, writes.read_text().splitlines() if writes.exists() else []

    def test_generated_shell_applies_absolute_deadlines_and_combined_state(self):
        steps = pad_script.parse('0:attach,0.125:press:ps,0.25:press:cross,0.4:release:ps,0.5:detach', 2)
        result, writes = self.execute(steps)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(writes, ['debug.s24_pad.control=42:1:00000000',
                                 'debug.s24_pad.control=42:1:80000000',
                                 'debug.s24_pad.control=42:1:80004000',
                                 'debug.s24_pad.control=42:1:00004000',
                                 'debug.s24_pad.control=42:0:00000000'])
        summary = pad_script.summarize(steps, result.stdout + 'pad-script-worker-rc=0\n',
                                       'S24-PAD-CLOCK uptime_ms 900\n')
        self.assertTrue(summary['complete'])
        for step in summary['steps']:
            self.assertEqual(step['status'], 'applied')
            self.assertGreaterEqual(step['actual_ms'], step['scheduled_ms'])
            self.assertLess(step['actual_ms'] - step['scheduled_ms'], 50)
            self.assertIsNone(step['trace_ms'])

    def test_generated_shell_uses_scaled_deadlines_from_the_same_launch_origin(self):
        steps = pad_script.parse('0.1:attach,0.2:press:ps,0.3:release:ps', 2, scale=3)
        result, writes = self.execute(steps)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(writes), 3)
        summary = pad_script.summarize(steps, result.stdout + 'pad-script-worker-rc=0\n', '')
        self.assertEqual(summary['session_origin_ms'], 1000)
        self.assertEqual([s['scheduled_ms'] for s in summary['steps']], [300, 600, 900])
        for step in summary['steps']:
            self.assertEqual(step['actual_ms'], step['scheduled_ms'])

    def test_failure_stops_execution_and_preserves_unobserved_steps(self):
        steps = pad_script.parse('0:attach,0.1:press:ps,0.2:release:ps', 1)
        result, writes = self.execute(steps, fail='80000000')
        self.assertEqual(result.returncode, 1)
        self.assertEqual(len(writes), 2)
        summary = pad_script.summarize(steps, result.stdout, '')
        self.assertFalse(summary['complete'])
        self.assertIsNone(summary['trace_origin_ms'])
        self.assertEqual([s['status'] for s in summary['steps']],
                         ['applied', 'failed', 'unobserved'])
        self.assertEqual(summary['steps'][1]['rc'], 7)
        self.assertIsNone(summary['steps'][0]['trace_ms'])
        self.assertEqual(pad_script.summarize(steps, '', '')['steps'][0]['status'], 'unobserved')

    def test_result_transport_preserves_hyphenated_pad_section_and_correlation(self):
        steps = pad_script.parse('0:attach,0.125:press:ps,0.25:release:ps', 1)
        result, _ = self.execute(steps)
        self.assertEqual(result.returncode, 0, result.stderr)
        journal = result.stdout + 'pad-script-worker-rc=0\n'
        trace = 'S24-PAD-CLOCK uptime_ms 900\n'
        wire = base64.b64encode(gzip.compress(trace.encode())).decode()
        transcript = ('=== setup ===\nsetup\n=== stacks ===\nstack\n'
                      '=== pad-script ===\n' + journal +
                      '=== stdout ===\nsony-output\n=== teardown ===\n'
                      'teardown-left=0\nteardown-status=0\n'
                      '=== trace_gzip_base64 ===\n' + wire +
                      '\n=== trace_stderr ===\n=== end ===\n')
        sections = s24.result_sections(transcript)
        self.assertEqual(sections['pad-script'], journal)
        self.assertEqual(sections['stacks'], 'stack\n')
        self.assertEqual(sections['stdout'], 'sony-output\n')
        self.assertEqual(sections['trace'], trace)
        summary = pad_script.summarize(steps, sections['pad-script'], sections['trace'])
        self.assertTrue(summary['complete'])
        self.assertEqual([step['status'] for step in summary['steps']], ['applied'] * 3)
        self.assertEqual(s24.guest_status(0, transcript), 'ok')
        # Even a corrupt trace must retain the journal for a diagnostic export.
        broken = transcript.replace(wire, 'broken-base64')
        self.assertEqual(s24.result_sections(broken, decode_trace=False)['pad-script'], journal)

    def test_trace_clock_requires_matching_producer_instead_of_subtracting_epochs(self):
        steps = pad_script.parse('0:attach,0.125:press:ps,0.25:release:ps', 1)
        result, _ = self.execute(steps)
        journal = result.stdout + 'pad-script-worker-rc=0\n'
        trace = ('S24-PAD-CLOCK uptime_ms 42047\n'
                 'pad-script-set index 0 trace_ms 600 attached 1 buttons 00000000 error 0\n'
                 'pad-script-set index 1 trace_ms 725 attached 1 buttons 80000000 error 0\n'
                 'pad-script-set index 2 trace_ms 850 attached 1 buttons 00000000 error 22\n')
        summary = pad_script.summarize(steps, journal, trace)
        self.assertEqual([s['trace_ms'] for s in summary['steps']], [600, 725, 850])
        self.assertEqual(summary['steps'][2]['status'], 'failed')
        mismatch = trace.replace('80000000 error 0', '00004000 error 0')
        self.assertIsNone(pad_script.summarize(steps, journal, mismatch)['steps'][1]['trace_ms'])
        self.assertIn('((struct prison *)arg0)->pr_id == $2', pad_script.trace_script())
        self.assertIn('s24_pad_seen < 1024', pad_script.trace_script())
        composed = syscore_trace.compose(pad=True)
        self.assertIn('pad-script-set index', composed)
        self.assertEqual(syscore_trace.pointer_type_errors(composed), [])

    def test_cli_requires_module_and_preserves_script(self):
        with tempfile.TemporaryDirectory() as tmp:
            module = Path(tmp, 's24_pad_test.ko')
            module.write_bytes(b'authored test fixture')
            args = argparse.Namespace(wait=2, pad_script='0:attach', pad_module=module)
            self.assertEqual(s24.pad_config(args)[0]['action'], 'attach')
            for script, path in [(None, module), ('0:attach', None),
                                 ('0:attach', module.with_name('missing.ko'))]:
                with self.assertRaises(ValueError):
                    s24.pad_config(argparse.Namespace(wait=2, pad_script=script, pad_module=path))
            argv = ['syscore_explore.py', '--out', tmp, 'run', '--label', 'pad',
                    '--pad-script', '0:attach', '--pad-module', str(module)]
            with patch.object(s24.sys, 'argv', argv), patch.object(s24, 'run', return_value=0) as run:
                self.assertEqual(s24.main(), 0)
            self.assertEqual(run.call_args.args[0].pad_script, '0:attach')

    def test_guest_loads_before_launch_and_unloads_after_observation(self):
        guest = Path(s24.HERE, 'syscore_guest.sh').read_text()
        self.assertLess(guest.index('JID=$(jls'), guest.index('kldload /mnt/s24_pad_test.ko'))
        self.assertLess(guest.index('kldload /mnt/s24_pad_test.ko'), guest.index('jexec -d $W sony $PROG'))
        self.assertLess(guest.index('PAD_START=${pad_clock##*:}'), guest.index('jexec -d $W sony $PROG'))
        self.assertIn('trap \'lnc_cleanup; observer_cleanup; pad_native_cleanup; pad_cleanup\' EXIT', guest)
        self.assertLess(guest.index('kill $D; wait $D'), guest.index('pad_cleanup || exit 1'))
        self.assertIn('pad-script', s24.SECTIONS)
        subprocess.run(['sh', '-n', '-c', pad_script.guest_script(pad_script.parse('0:attach', 1))], check=True)
