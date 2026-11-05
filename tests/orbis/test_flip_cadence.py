# SPDX-License-Identifier: BSD-2-Clause
"""Host-only cadence regressions using an authored backend log."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import flip_cadence


LOG = """console: booting
opgpu: phase=submit ctx=7 submit=1 flip_token=0 t_us=0 execute_us=100 result=ok
[backend] opgpu: phase=flip ctx=7 port=0 index=0 mode=1 submit=1 t_us=100000 flip_us=16000 result=ok
opgpu: phase=submit ctx=7 submit=2 flip_token=42 t_us=200000 execute_us=300 result=ok
opgpu: phase=flip ctx=2 port=1 index=0 mode=3 submit=0 t_us=250000 flip_us=2 result=ok
opgpu: phase=flip ctx=7 port=0 index=1 mode=1 submit=2 t_us=300000 flip_us=12000 result=ok
opgpu: phase=draw_batch ctx=7 submit=2 execute_us=999
opgpu: phase=flip ctx=2 port=1 index=1 mode=3 submit=0 t_us=500000 flip_us=3 result=ok
opgpu: phase=flip ctx=7 port=0 index=2 mode=1 submit=2 t_us=600000 flip_us=1 result=error
opgpu: phase=flip ctx=7 port=0 index=3 mode=1 submit=2 t_us=700000 flip_us=16000 result=ok
opgpu: phase=submit ctx=7 submit=3 flip_token=0 t_us=900000 execute_us=700 result=error
opgpu: phase=submit ctx=7 submit=4 flip_token=0 t_us=1000000 execute_us=500 result=ok
console: done
"""


class Cadence(unittest.TestCase):
    def summary(self, log=LOG, **kwargs):
        return flip_cadence.summarize(log.splitlines(), **kwargs)

    def test_common_window_and_contexts(self):
        other, title = self.summary()
        self.assertEqual(other, dict(ctx=2, from_us=0, to_us=1000000, flips=2,
            flips_per_second=2.0, median_flip_interval_us=250000,
            p90_flip_interval_us=250000, median_execute_us=None, errors=0))
        self.assertEqual(title, dict(ctx=7, from_us=0, to_us=1000000, flips=3,
            flips_per_second=3.0, median_flip_interval_us=300000,
            p90_flip_interval_us=400000, median_execute_us=400.0, errors=2))

    def test_inclusive_window_and_ctx_filter(self):
        row, = self.summary(from_us=100000, to_us=700000, ctx=7)
        self.assertEqual(row['flips'], 3)
        self.assertEqual(row['flips_per_second'], 5.0)
        self.assertEqual(row['median_execute_us'], 300)
        self.assertEqual(row['errors'], 1)
        self.assertEqual(self.summary(ctx=7), [self.summary()[1]])

    def test_one_sided_bounds(self):
        row, = self.summary(from_us=800000)
        self.assertEqual((row['from_us'], row['to_us']), (800000, 1000000))
        self.assertEqual((row['flips'], row['errors'], row['median_execute_us']), (0, 1, 600))
        self.assertIsNone(row['median_flip_interval_us'])
        self.assertIsNone(row['p90_flip_interval_us'])
        row, = self.summary(to_us=100000)
        self.assertEqual((row['from_us'], row['to_us'], row['flips']), (0, 100000, 1))

    def test_single_timestamp_has_no_rate_or_intervals(self):
        row, = self.summary(from_us=100000, to_us=100000)
        self.assertEqual(row['flips'], 1)
        for field in ('flips_per_second', 'median_flip_interval_us',
                      'p90_flip_interval_us', 'median_execute_us'):
            self.assertIsNone(row[field])

    def test_nearest_rank_p90_and_timestamp_order(self):
        self.assertEqual(self.summary('\n'.join(reversed(LOG.splitlines()))), self.summary())
        # Use ten intervals to distinguish nearest rank from interpolation.
        times = [0]
        for interval in range(1, 11):
            times.append(times[-1] + interval)
        log = '\n'.join(f'opgpu: phase=flip ctx=1 port=0 index=0 mode=3 '
                        f'submit=0 t_us={t} flip_us=0 result=ok' for t in times)
        row, = self.summary(log)
        self.assertEqual(row['median_flip_interval_us'], 5.5)
        self.assertEqual(row['p90_flip_interval_us'], 9)

    def test_empty_missing_context_and_outside_window(self):
        for log, kwargs in (('', {}), ('unrelated console log', {}),
                            (LOG, dict(ctx=999)), (LOG, dict(from_us=2000000)),
                            (LOG, dict(from_us=1, to_us=2))):
            with self.subTest(log=log, kwargs=kwargs):
                self.assertEqual(self.summary(log, **kwargs), [])

    def test_malformed_cadence_lines_are_ignored(self):
        line = LOG.splitlines()[1]
        for malformed in (line.replace('t_us=0', 't_us=-1'),
                          line.replace('execute_us=100', 'execute_us=oops'),
                          line.replace('result=ok', 'result=okay'),
                          line.replace('flip_token=0 ', ''), line[:-3]):
            with self.subTest(line=malformed):
                self.assertEqual(self.summary(malformed), [])

    def test_invalid_windows(self):
        for kwargs in (dict(from_us=-1), dict(to_us=-1), dict(from_us=2, to_us=1)):
            with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                self.summary(**kwargs)

    def test_bad_numbers_between_valid_records_are_ignored(self):
        submit, flip = LOG.splitlines()[1:3]
        bad = []
        for line, fields in (
                (submit, dict(ctx=32, submit=64, flip_token=64, t_us=128, execute_us=128)),
                (flip, dict(ctx=32, port=32, index=32, mode=32, submit=64,
                            t_us=128, flip_us=128))):
            for field, bits in fields.items():
                for value in ('9' * 5000, str(1 << bits), '0' * 5000, '١'):
                    malformed = flip_cadence.re.sub(rf'\b{field}=[0-9]+',
                                                    f'{field}={value}', line)
                    with self.subTest(field=field, value=value[:40]):
                        self.assertEqual(self.summary(malformed), [])
                    bad.append(malformed)
        valid = [submit, flip]
        self.assertEqual(self.summary('\n'.join([submit, *bad, flip])),
                         self.summary('\n'.join(valid)))

    def test_maximum_field_values_are_accepted(self):
        line = (f'opgpu: phase=submit ctx={2**32 - 1} submit={2**64 - 1} '
                f'flip_token={2**64 - 1} t_us={2**128 - 1} '
                f'execute_us={2**128 - 1} result=ok')
        row, = self.summary(line)
        self.assertEqual(row['ctx'], 2**32 - 1)
        self.assertEqual(row['from_us'], 2**128 - 1)
        self.assertEqual(row['median_execute_us'], 2**128 - 1)

    def test_cli_on_console_log(self):
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory, 'console.log')
            log.write_text(LOG)
            command = [sys.executable, '-B', str(Path(flip_cadence.__file__)), str(log)]
            result = subprocess.run(command + ['--from-us', '100000', '--to-us',
                '700000', '--ctx', '7'], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('ctx=7 from_us=100000 to_us=700000 flips=3 flips_per_second=5.000', result.stdout)
            self.assertIn('median_flip_interval_us=300000.000 p90_flip_interval_us=400000', result.stdout)
            self.assertIn('median_execute_us=300 errors=1', result.stdout)
            empty = subprocess.run(command + ['--ctx', '99'], capture_output=True, text=True)
            self.assertEqual(empty.returncode, 0, empty.stderr)
            self.assertIn('No cadence records', empty.stdout)
            for options in (['--from-us', '-1'], ['--from-us', '5', '--to-us', '4']):
                bad = subprocess.run(command + options, capture_output=True, text=True)
                self.assertEqual(bad.returncode, 2)
            missing = subprocess.run(command[:-1] + [str(Path(directory, 'missing.log'))],
                                     capture_output=True, text=True)
            self.assertEqual(missing.returncode, 2)
            self.assertIn('No such file', missing.stderr)


if __name__ == '__main__':
    unittest.main()
