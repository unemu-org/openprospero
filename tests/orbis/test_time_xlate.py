"""Authored time REPORT records; no guest workload or firmware."""
import json
from pathlib import Path
import re
import tempfile
import unittest

import memory_xlate as mem
import time_xlate as timing
from test_memory_xlate import row


def sample(pid=10, token=1, sequence=1, scale=1):
    return ''.join(row(pid=pid, field=f, value=f * scale, sequence=sequence,
                       lifetime_token=token, kind=timing.REPORT_TIME) for f in timing.FIELDS)


class TimeXlate(unittest.TestCase):
    def test_abi_and_complete_flat_sample(self):
        header = (Path(__file__).resolve().parents[2] / 'kernel/sys/compat/sce/sce_xi.h').read_text()
        self.assertRegex(header, rf'#define XI_REPORT_TIME {timing.REPORT_TIME}\b')
        fields = {int(value): name.lower() for name, value in re.findall(
            r'XI_TIME_([A-Z_]+) = (\d+)', header)}
        self.assertEqual(fields, timing.FIELDS)
        process = timing.summarize(sample())['processes']['10']
        self.assertEqual(process['last_full_sample']['fields'],
                         {name: i for i, name in fields.items()})

    def test_fetch_breakdown_is_appended_and_printed_without_extrapolation(self):
        expected = ('fetch_hits_calls', 'fetch_hits_samples', 'fetch_hits_sample_ns',
                    'fetch_misses', 'fetch_approval_ns', 'fetch_lift_ns',
                    'fetch_miss_approval_ns', 'fetch_miss_lift_ns', 'fetch_miss_other_ns')
        self.assertEqual({i: timing.FIELDS[i] for i in range(33, 42)},
                         dict(enumerate(expected, 33)))
        result = timing.summarize(sample())
        fields = result['processes']['10']['last_full_sample']['fields']
        self.assertEqual([fields[name] for name in expected], list(range(33, 42)))
        text = timing.table(result)
        self.assertIn('FETCH_HITS FETCH_MISSES', text)
        self.assertIn('33 36 37 38 39 40 41', text)
        self.assertIn('not averages', result['scope'])

    def test_interleaving_and_shared_mem_identity(self):
        from test_memory_xlate import sample as memory_sample
        trace = ''.join(a + b for a, b in zip(sample().splitlines(True),
                                              sample(pid=20, scale=2).splitlines(True)))
        trace += memory_sample()
        result = timing.summarize(trace)
        self.assertEqual(result['processes']['20']['max']['compiled_ns'], 4)
        a = result['processes']['10']['last_full_sample']
        b = mem.summarize(trace)['processes']['10']['last_full_sample']
        self.assertEqual((a['lifetime_token'], a['sequence']),
                         (b['lifetime_token'], b['sequence']))

    def test_lifetime_loss_conflicts_and_last_complete(self):
        trace = sample(sequence=2, scale=2) + sample(sequence=1, scale=3)
        trace += row(kind=60, field=1, value=900, sequence=3)
        trace += sample(sequence=4) + row(kind=60, field=1, value=99, sequence=4)
        process = timing.summarize(trace)['processes']['10']
        self.assertEqual(process['last_full_sample']['sequence'], 2)
        self.assertEqual(process['max']['interpreter_ns'], 900)
        self.assertEqual([x['sequence'] for x in process['incomplete_samples']], [3, 4])
        trace += row(kind=60, lifetime_token=2, field=1, value=0)
        process = timing.summarize(trace)['processes']['10']
        self.assertIsNone(process['last_full_sample'])
        self.assertEqual(process['lifetimes']['1']['last_full_sample']['sequence'], 2)

    def test_uint64_max_is_measured_and_zero_is_not_unknown(self):
        trace = sample(scale=0) + row(kind=60, field=18, value=mem.UNKNOWN, sequence=2)
        result = timing.summarize(trace)['processes']['10']
        self.assertTrue(all(value == 0 for value in result['last_full_sample']['fields'].values()))
        self.assertEqual(result['max'][timing.FIELDS[18]], mem.UNKNOWN)

    def test_summary_outputs_and_normal_trace_admission(self):
        import xlate_trace
        self.assertIn(timing.REPORT_TIME, xlate_trace.NORMAL_REPORTS)
        with tempfile.TemporaryDirectory() as tmp:
            text = timing.write_summary(sample(), tmp)
            result = json.loads((Path(tmp) / 'time-xlate.json').read_text())
        self.assertEqual(result['report_kind'], 60)
        self.assertIn('elapsed ns', text)
        self.assertIn('10 fixture 1', text)
        self.assertIn('overlapping subsets', result['scope'])
        self.assertIn('no translator time', timing.table(timing.summarize('')))


if __name__ == '__main__':
    unittest.main()
