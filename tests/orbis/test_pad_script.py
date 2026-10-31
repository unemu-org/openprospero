"""Offline parsing, generated shell execution, failures and result correlation."""
import argparse
import base64
import gzip
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import pad_script
import syscore_explore as s24
import syscore_trace


class PadScript(unittest.TestCase):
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

    def test_triangle_and_options_masks(self):
        steps = pad_script.parse('0:attach,0:press:triangle,0:press:options,0:release:triangle', 1)
        self.assertEqual([s['buttons'] for s in steps], [0, 0x1000, 0x1008, 0x8])

    def execute(self, steps, fail='none'):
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
            clock.write_text('1000\n')
            result = subprocess.run(['sh', '-c', prologue + pad_script.guest_script(steps)],
                                    env=dict(os.environ, CLOCK=str(clock), WRITES=str(writes),
                                             PAD_START='1000', JID='42', FAIL=fail),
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
