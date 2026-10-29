#!/usr/bin/env python3
"""Offline only: real phase controller + fake APIs; parser integrity/privacy."""
import importlib.util
import os
import re
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('s27parse', HERE / 'parse.py')
parser = importlib.util.module_from_spec(spec)
spec.loader.exec_module(parser)

class Probe(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix='s27-offline-')
        root = Path(cls.tmp.name)
        sdk = Path(os.environ.get('OO_PS4_TOOLCHAIN', Path.home() / '.local/opt/openorbis'))
        runtime = Path(os.environ.get('PS4ABI_CONSOLE_RUN', Path.home() / 'src/orbis-ports/ps4-abi-console-run')) / 'abi-core/runtime'
        inc = root / 'orbis'
        (inc / '_types').mkdir(parents=True)
        # Public SDK types only, copied into the temporary host include tree.
        for n in ('Pad.h', 'UserService.h', '_types/pad.h', '_types/user.h', '_types/errors.h'):
            shutil.copyfile(sdk / 'include/orbis' / n, inc / n)
        (inc / 'libkernel.h').write_text('')
        (inc / 'SystemService.h').write_text('int sceSystemServiceHideSplashScreen(void);\n')
        cls.exe = root / 'probe'
        subprocess.run(['clang', '-std=c11', '-D_DEFAULT_SOURCE', '-Wall', '-Wextra', '-Werror',
            '-I', str(root), '-I', str(HERE.parent / 'host'), '-I', str(runtime),
            str(HERE / 'offline.c'), '-o', str(cls.exe)], check=True)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def run_probe(self, mode='ok'):
        # No raw.c, SDK libraries, sockets, console or actual Orbis syscalls.
        return subprocess.check_output([str(self.exe), mode], text=True)

    def test_real_phases_and_private_summary(self):
        log = self.run_probe()
        report, invalid = parser.summarize(log)
        self.assertFalse(invalid, report)
        self.assertIn('candidate_added_bits=0x00004000', report)
        self.assertIn('mbus_signatures_and_local_subscription_unestablished', report)
        self.assertIn('19/19/1', report)  # carry + untouched raw errno
        self.assertNotIn('78563412', report)  # private user ID
        self.assertNotIn('305419896', report)
        self.assertNotRegex(report, r' data [0-9a-f]{16}')
        self.assertIn('reader_pause', report)

    def test_wrong_firmware_screen_or_init_runs_no_pad_calls(self):
        for mode in ('firmware', 'screen', 'init'):
            with self.subTest(mode=mode):
                log = self.run_probe(mode)
                self.assertNotIn('op scePadInit', log)
                self.assertNotIn('op hid_open', log)
                self.assertTrue(parser.summarize(log)[1])

    def test_guard_corruption_stops_and_retains_partial_evidence(self):
        log = self.run_probe('guard')
        self.assertIn('detail guard_corruption', log)
        self.assertNotIn('event complete', log)
        self.assertTrue(parser.summarize(log)[1])

    def test_absent_handle_uses_owner_file_and_never_reads_bad_handle(self):
        log = self.run_probe('nohandle')
        self.assertNotIn('op scePadReadState', log)
        self.assertNotIn('op scePadRead ', log)
        self.assertFalse(parser.summarize(log)[1])

    def test_hid_failure_requires_explicit_skip_for_every_snapshot(self):
        log = self.run_probe('nohid')
        self.assertNotIn('op hid_battery_id0', log)
        report, invalid = parser.summarize(log)
        self.assertFalse(invalid, report)
        damaged = '\n'.join(s for s in log.splitlines() if 'detail hid_fd_unavailable' not in s)
        self.assertTrue(parser.summarize(damaged)[1])

    def test_owner_wait_is_bounded(self):
        log = self.run_probe('timeout')
        self.assertIn('owner_arm_timeout', log)
        self.assertNotIn('event complete', log)

    def test_missing_end_or_operation_and_mixed_runs_are_invalid(self):
        log = self.run_probe()
        self.assertTrue(parser.summarize(log.replace('<118>run.end s27_pad_probe', ''))[1])
        self.assertTrue(parser.summarize(log + log)[1])
        lines = log.splitlines()
        lines.pop(next(i for i, s in enumerate(lines) if ' seq 10 ' in s))
        self.assertTrue(parser.summarize('\n'.join(lines))[1])

    def test_truncated_buffer_and_guard_failure_are_invalid(self):
        log = self.run_probe()
        self.assertTrue(parser.summarize(log.replace(' guard 1 data ', ' guard 0 data ', 1))[1])
        self.assertTrue(parser.summarize(log.replace(' data ', ' data 00', 1))[1])

    def test_finalization_status_controls_done_and_parser(self):
        self.assertIn('TEST_UI DONE', self.run_probe())
        for mode in ('finalize_fsync', 'finalize_close'):
            with self.subTest(mode=mode):
                log = self.run_probe(mode)
                self.assertIn('event complete', log)
                self.assertIn('TEST_UI INCOMPLETE', log)
                self.assertNotIn('TEST_UI DONE', log)
                self.assertNotIn('<118>run.end', log)
                report, invalid = parser.summarize(log)
                self.assertTrue(invalid)
                self.assertIn('finalization unconfirmed', report)

    def test_actual_package_stamp_accepted_old_label_rejected(self):
        log = self.run_probe()
        self.assertFalse(parser.summarize(log)[1])
        for label in ('OPS27PADPROBE0000', 'OPS27PADPROBE00', 'XOPS27PADPROBE000'):
            self.assertTrue(parser.summarize(log.replace('OPS27PADPROBE000', label))[1])

    def test_final_count_rejects_zero_operations_and_lost_cleanup_tail(self):
        log = self.run_probe()
        stripped = '\n'.join(s for s in log.splitlines() if ' op ' not in s)
        self.assertTrue(parser.summarize(stripped)[1])
        # Even a zero-valued checkpoint cannot bless an empty capture.
        stripped = re.sub(r'final_seq \d+ operation_count \d+', 'final_seq 0 operation_count 0', stripped)
        self.assertTrue(parser.summarize(stripped)[1])
        final_seq = int(re.search(r'final_seq (\d+)', log)[1])
        lost_tail = '\n'.join(s for s in log.splitlines() if f' seq {final_seq} ' not in s)
        self.assertTrue(parser.summarize(lost_tail)[1])
        # Cleanup is required independently of the advertised count.
        lost_tail = re.sub(r'final_seq \d+ operation_count \d+',
                          f'final_seq {final_seq-1} operation_count {final_seq-1}', lost_tail)
        self.assertTrue(parser.summarize(lost_tail)[1])

    @staticmethod
    def renumber(log):
        count = 0
        lines = []
        for line in log.splitlines():
            if ' op ' in line:
                count += 1
                line = re.sub(r' seq \d+ ', f' seq {count} ', line)
            lines.append(line)
        return re.sub(r'final_seq \d+ operation_count \d+',
                      f'final_seq {count} operation_count {count}', '\n'.join(lines))

    def test_each_phase_requires_measurements_and_window_boundaries(self):
        log = self.run_probe()
        for phase in parser.PHASES:
            stage = 'hold' if phase in parser.BUTTON_PHASES else 'observe'
            for fragment in (f'phase {phase} stage before', f'phase {phase} stage after',
                             f'phase {phase} stage {stage}', f'phase {phase} stage release'):
                with self.subTest(fragment=fragment):
                    # Preserve all checkpoints and repair counters: phase contract
                    # must still detect the missing observations.
                    damaged = '\n'.join(s for s in log.splitlines()
                                        if not (fragment in s and ' op ' in s))
                    self.assertTrue(parser.summarize(self.renumber(damaged))[1])
            for event in ('window_begin', 'window_end'):
                damaged = '\n'.join(s for s in log.splitlines()
                                    if not (f'phase {phase} stage {stage} event {event}' in s))
                self.assertTrue(parser.summarize(damaged)[1])

    def test_missing_scope_skips_and_false_handle_skip_rejected(self):
        log = self.run_probe()
        damaged = '\n'.join(s for s in log.splitlines() if 'event skip' not in s)
        self.assertTrue(parser.summarize(damaged)[1])
        lines = log.splitlines()
        i = next(i for i, s in enumerate(lines) if 'phase cross stage hold event window_begin' in s)
        fake = lines[i].split('event window_begin')[0] + 'event skip detail pad_handle_unavailable'
        lines.insert(i+1, fake)
        self.assertTrue(parser.summarize('\n'.join(lines))[1])

    def test_measurement_outside_window_and_short_pause_rejected(self):
        log = self.run_probe()
        lines = log.splitlines()
        i = next(i for i, s in enumerate(lines) if 'phase cross stage hold ' in s and ' op ' in s)
        lines[i] = re.sub(r'start_us \d+', 'start_us 0', lines[i])
        self.assertTrue(parser.summarize('\n'.join(lines))[1])
        self.assertTrue(parser.summarize(log.replace('stage reader_pause event window_begin',
                                                     'stage late_first event window_begin'))[1])

if __name__ == '__main__':
    unittest.main()
