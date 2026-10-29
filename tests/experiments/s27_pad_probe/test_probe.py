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
        self.assertFalse(invalid, report[-6000:])
        self.assertIn('candidate_added_bits=0x00004000', report)
        self.assertIn('hid_samples/samples', report)
        self.assertIn('[10751,10752)', report)
        self.assertIn('IPMI notifications received: 1', report)
        for name in parser.EXPORTS:
            self.assertIn(name + '=1', report)
        for secret in ('78563412', '305419896', '8877665544332211', str(0x8877665544332211),
                       ' pad_handle ', ' raw_handle ', ' address ', ' data '):
            self.assertNotIn(secret, report)
        self.assertIn('TEST_UI DONE', log)
        self.assertNotIn('op scePadRead ', log)
        self.assertNotIn('hid_battery', log)
        self.assertNotIn('usb_path', log)

    def test_setup_failures_and_owner_timeout(self):
        for mode in ('firmware', 'screen', 'init', 'timeout'):
            with self.subTest(mode=mode):
                log = self.run_probe(mode)
                self.assertNotIn('event complete', log)
                self.assertTrue(parser.summarize(log)[1])
                if mode != 'timeout':
                    self.assertNotIn('op scePadInit', log)

    def test_every_guarded_path_stops_before_another_api(self):
        for mode in ('guard', 'guard_register', 'guard_unregister', 'guard_sample_outer',
                     'guard_samples', 'guard_scalar_a', 'guard_scalar_b', 'guard_info',
                     'guard_calibration', 'guard_controller_info', 'guard_idle', 'guard_key',
                     'guard_enumeration', 'guard_enum_count', 'guard_enum_aux', 'guard_condition',
                     'guard_convert2', 'guard_convert', 'guard_convert_bus', 'guard_public_info',
                     'guard_mbus_info', 'guard_notification'):
            with self.subTest(mode=mode):
                log = self.run_probe(mode)
                self.assertIn('detail guard_corruption', log)
                self.assertNotIn('event complete', log)
                tail = log.split('detail guard_corruption', 1)[1]
                self.assertNotIn('TEST_UI', tail)
                self.assertNotIn(' op ', tail)
                self.assertNotIn('event enter', tail)
                self.assertTrue(parser.summarize(log)[1])

    def test_runtime_export_absence_is_recorded_and_never_called(self):
        for name in parser.EXPORTS:
            with self.subTest(name=name):
                log = self.run_probe('absent:' + name)
                self.assertIn('name ' + name + ' present 0', log)
                self.assertNotIn(' op ' + name + ' ', log)
                if name in ('sceMbusGetDeviceInfo_', 'sceMbusConvertToLocalDeviceId'):
                    self.assertIn(' op mbus_info ', log)
                    self.assertIn(' op sceMbusGetDeviceInfoByCondition_ ', log)
                report, invalid = parser.summarize(log)
                self.assertFalse(invalid, report[-5000:])
        self.assertFalse(parser.summarize(self.run_probe('absent'))[1])

    def test_denials_errors_and_owned_resources(self):
        for mode in ('nohandle', 'nohid', 'noregister', 'mbus_denied', 'mbus_init_error',
                     'subscription_error', 'receive_error', 'raw_error', 'ioctl_error',
                     'enumeration_error', 'enumeration_empty', 'enumeration_ambiguous',
                     'conversion_error', 'conversion_sentinel', 'sentinel', 'key_error'):
            with self.subTest(mode=mode):
                log = self.run_probe(mode)
                report, invalid = parser.summarize(log)
                self.assertFalse(invalid, report[-5000:])
                if mode in ('nohandle', 'sentinel', 'key_error'):
                    self.assertNotIn(' op hid_info ', log)
                    self.assertNotIn(' op hid_calibration ', log)
                if mode == 'nohandle':
                    self.assertNotIn(' op scePadReadState ', log)
                if mode == 'mbus_denied':
                    self.assertNotIn(' op mbus_info ', log)
                    self.assertNotIn(' op mbus_close ', log)
                if mode == 'noregister':
                    self.assertNotIn(' op hid_samples ', log)
                    self.assertNotIn(' op hid_unregister ', log)
                if mode in ('conversion_error', 'conversion_sentinel', 'enumeration_ambiguous'):
                    self.assertNotIn(' op mbus_info ', log)

    def test_allocation_and_unexpected_handle_fail_closed(self):
        for mode in ('allocation_error', 'raw_handle_range', 'subscription_range'):
            with self.subTest(mode=mode):
                log = self.run_probe(mode)
                self.assertIn('event abort', log)
                self.assertNotIn('event complete', log)
                self.assertNotIn('op hid_samples ', log)
                self.assertTrue(parser.summarize(log)[1])

    def test_private_values_stay_withheld_in_malformed_records(self):
        log = self.run_probe('absent')
        damaged = log.replace('t_us 1000000', 't_us private-secret-id', 1)
        report, invalid = parser.summarize(damaged)
        self.assertTrue(invalid)
        self.assertNotIn('private-secret-id', report)

    def test_unknown_skip_details_and_export_values_are_withheld(self):
        log = self.run_probe('absent')
        for old, new in (
                ('detail mbus_init_export_absent', 'detail private-secret-id'),
                ('name sceMbusInit', 'name private-secret-id'),
                ('present 0', 'present private-secret-id'),
                ('present 0', 'present 2'),
                ('present 0', 'present 01')):
            with self.subTest(field=old, value=new):
                damaged = log.replace(old, new, 1)
                self.assertNotEqual(damaged, log)
                report, invalid = parser.summarize(damaged)
                self.assertTrue(invalid)
                self.assertIn('private values withheld', report)
                self.assertNotIn('private-secret-id', report)
                if new.startswith('present '):
                    self.assertNotIn('sceMbusInit=', report)

    def test_known_skip_details_and_export_values_remain_visible(self):
        report, invalid = parser.summarize(self.run_probe('absent'))
        self.assertFalse(invalid, report[-5000:])
        self.assertIn('  mbus_init_export_absent', report)
        for name in parser.EXPORTS:
            self.assertIn(name + '=0', report)

    def test_other_rendered_text_is_validated_before_summary(self):
        log = self.run_probe()
        for old in ('phase setup', 'stage setup', 'op scePadInit',
                    'before 0', 'after 1'):
            with self.subTest(field=old):
                damaged = log.replace(old, old.split()[0] + ' private-secret-id', 1)
                self.assertNotEqual(damaged, log)
                report, invalid = parser.summarize(damaged)
                self.assertTrue(invalid)
                self.assertNotIn('private-secret-id', report)
        log = self.run_probe('guard')
        report, invalid = parser.summarize(log.replace('detail guard_corruption',
                                                     'detail private-secret-id', 1))
        self.assertTrue(invalid)
        self.assertNotIn('private-secret-id', report)

    def test_finalization_status_controls_done_and_parser(self):
        for mode in ('finalize_fsync', 'finalize_close'):
            with self.subTest(mode=mode):
                log = self.run_probe(mode)
                self.assertIn('event complete', log)
                self.assertIn('TEST_UI INCOMPLETE', log)
                self.assertNotIn('TEST_UI DONE', log)
                report, invalid = parser.summarize(log)
                self.assertTrue(invalid)
                self.assertIn('finalization unconfirmed', report)

    def test_missing_end_mixed_runs_or_operations_rejected(self):
        log = self.run_probe()
        for damaged in (log.replace('<118>run.end s27_pad_probe', ''), log + log,
                        '\n'.join(s for s in log.splitlines() if ' seq 10 ' not in s),
                        log.replace(' data ', ' data 00', 1),
                        log.replace(' guard 1 data ', ' guard 0 data ', 1),
                        log.replace('OPS27PADPROBE000', 'OPS27PADPROBE0000')):
            self.assertTrue(parser.summarize(damaged)[1])

    def test_capture_integrity_survives_repaired_global_counters(self):
        log = self.run_probe()
        for fragment in ('target hid_samples role samples when after',
                         'target hid_samples role scalar_b when before',
                         'target sceMbusGetDeviceInfo_ role info when after',
                         'op hid_calibration ', 'op hid_unregister ', 'op sceMbusEventDestroy '):
            with self.subTest(fragment=fragment):
                lines = log.splitlines()
                lines.pop(next(i for i, line in enumerate(lines) if fragment in line))
                self.assertTrue(parser.summarize(self.renumber('\n'.join(lines)))[1])
        self.assertTrue(parser.summarize(log.replace('offset 192 total 10752', 'offset 0 total 10752', 1))[1])
        self.assertTrue(parser.summarize(log.replace('total 10752', 'total 120', 1))[1])
        self.assertTrue(parser.summarize(log.replace('capacity 16384', 'capacity 512', 1))[1])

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

    def test_measurement_outside_window_rejected(self):
        log = self.run_probe()
        lines = log.splitlines()
        i = next(i for i, s in enumerate(lines) if 'phase cross stage hold ' in s and ' op ' in s)
        lines[i] = re.sub(r'start_us \d+', 'start_us 0', lines[i])
        self.assertTrue(parser.summarize('\n'.join(lines))[1])

if __name__ == '__main__':
    unittest.main()
