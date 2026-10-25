"""EVF trace parser and guest evidence checks, without a VM."""
import subprocess
import unittest

import evf_guest
import evf_trace
import run


def line(phase='return', op=542, pattern=1, mode=0x21, timeout=1,
         before=5, after=4, result=5, error=0, valid=1, id=7, tid=21):
    return (f'    12 10 evf evf {phase} {op} tid {tid} id {id} name "OpGuestEvf" '
            f'pattern 0x{pattern:x} mode 0x{mode:x} timeout {timeout} '
            f'before 0x{before:x} after 0x{after:x} result 0x{result:x} '
            f'errno {error} state_valid 1 result_valid {valid}\n')


def evidence():
    return ''.join([
        line('change', 544, 0x800000000000000d, 0, 0, 0, 0x800000000000000d, 0, 0, 0),
        line('change', 545, 5, 0, 0, 0x800000000000000d, 5, 0, 0, 0),
        line('enter', 542, 1, 0x21, 1, 5, 5, 0, 0, 0),
        line(),
        line('return', 542, 4, 0x12, 1, 4, 0, 4),
        line('return', 543, 4, 2, 0, 0, 0, 0, 16),
        line('return', 542, 0x100, 2, 1, 0x15, 0x15, 0x15, 60),
        line('enter', 542, 8, 2, 1, 0, 0, 0, 0, 0, id=8),
        line('change', 544, 8, 0, 0, 0, 8, 0, 0, 0, id=8, tid=20),
        line('return', 542, 8, 2, 1, 8, 8, 8, id=8),
        'evf-trace-load-rc=0\nevf-trace-local-rc=0\nevf-trace-worker-rc=0\n'
        'evf-trace-rc=0\nevf-rc=0\n',
    ])


class EVFTrace(unittest.TestCase):
    def test_parser_preserves_u64_and_identity_and_rejects_partial_lines(self):
        row = evf_trace.records(line(pattern=0xffffffffffffffff))[0]
        self.assertEqual(row['pattern'], 0xffffffffffffffff)
        self.assertEqual((row['pid'], row['tid'], row['id'], row['name']),
                         (10, 21, 7, 'OpGuestEvf'))
        for bad in (line().rstrip()[:-1], 'prefix ' + line(), line().replace('0x5', '0xG'),
                    line().replace('timeout 1', 'timeout 2')):
            self.assertEqual(evf_trace.records(bad), [])

    def test_filter_defaults_and_explicit_unfiltered_opt_in(self):
        script = evf_trace.script()
        self.assertIn('stringof(arg1) == "SceBootStatusFlags"', script)
        self.assertIn('stringof(arg1) == "SceAvSettingEvf"', script)
        self.assertIn('((uint64_t *)arg2)[0] < 544', script)
        self.assertIn('((uint64_t *)arg2)[5] != ((uint64_t *)arg2)[6]', script)
        self.assertIn('/(1) && 1/', evf_trace.script(('*',), all_ops=True))
        self.assertNotIn('this->v[5] !=', evf_trace.script(('OpGuestEvf',), all_ops=True))
        for bad in ('', 'a' * 32, 'a" || 1', "a'", 'a\nb', 'a*', '$(id)'):
            with self.assertRaises(ValueError):
                evf_trace.script((bad,))

    def test_guest_oracle_requires_each_snapshot_and_successful_status(self):
        good = evidence()
        self.assertTrue(evf_guest.trace_ok(good, run.rc_of))
        for row in good.splitlines(keepends=True):
            self.assertFalse(evf_guest.trace_ok(good.replace(row, '', 1), run.rc_of), row)
        for bad in (good + 'dtrace: 1 drop\n', good + 'FAIL late\n',
                    good.replace('after 0x4', 'after 0x5'),
                    good.replace('result_valid 1', 'result_valid 0'),
                    good.replace('state_valid 1', 'state_valid 0'),
                    good.replace('errno 60', 'errno 0'),
                    good.replace('evf-trace-rc=0', 'evf-trace-rc=1')):
            self.assertFalse(evf_guest.trace_ok(bad, run.rc_of))

    def test_guest_shell_is_bounded_and_stops_its_tracer(self):
        cmd = evf_guest.trace_command('jexec sony')
        subprocess.run(['sh', '-n'], input=cmd, text=True, check=True)
        self.assertIn('kill -TERM "$d"; wait "$d"', cmd)
        self.assertIn('trap cleanup', cmd)
        self.assertIn('timeout -k 2 10 ./evf local', cmd)
        self.assertIn('ps -H -o wchan=', cmd)


if __name__ == '__main__':
    unittest.main()
