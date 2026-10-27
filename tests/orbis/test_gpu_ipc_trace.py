"""Host checks for trace selection, bounds and S24 flag wiring (no VM boot)."""
import tempfile
import os
import shutil
from pathlib import Path
import unittest
from unittest.mock import patch

import gpu_ipc_trace as trace
import build
import syscore_explore as s24


class GPUIPCTrace(unittest.TestCase):
    def test_admission_observer_is_bounded_and_opt_in(self):
        import syscore_trace
        script = trace.ADMISSION
        self.assertLess(script.index('admit_entries[cpu]++'),
                        script.index('copyin(self->admit_table'))
        self.assertLess(script.index('admit_tails[cpu]++'),
                        script.index('copyin(self->admit_tail'))
        self.assertIn('8192 / $1', script)
        self.assertIn('32768 / $1', script)
        self.assertIn('fbt::graphics_ioctl:entry', script)
        self.assertIn('this->admit_ib[3] - this->admit_tail_n', script)
        self.assertNotIn('"GnmCompositor"', script)
        self.assertEqual(syscore_trace.pointer_type_errors(
            syscore_trace.compose() + script), [])
        with tempfile.TemporaryDirectory() as tmp:
            syscore_trace.write_fragments(tmp)
            self.assertNotIn('gc-ib-tail', Path(tmp, 'gpu_trace.d').read_text())
            syscore_trace.write_fragments(tmp, admission_tails=True)
            self.assertIn('gc-ib-tail', Path(tmp, 'gpu_trace.d').read_text())
        from argparse import Namespace
        with self.assertRaisesRegex(ValueError, 'require --opgpu-no-draw'):
            s24.nodraw_config(Namespace(opgpu_capture_admission_tails=True))

    def test_gpu_summary_counts_records_without_double_counting_end_aggregates(self):
        lines = [
            '  1 90 Shell UI gpu-submit dev gc queue 3 count 2 submits 8 ibs 9 bytes 48 tid 100',
            '  2 90 Shell UI gpu-submit dev gc queue 3 count 1 submits 9 ibs 10 bytes 64 tid 100',
            '  2 90 Shell UI gpu-ib index 0 header 0xc0023f00 address 0x100 bytes 16 submit 9 tid 100',
            '  3 90 Shell UI gpu-flip port 2 index -1 mode 1 result 0 tid 100',
            '  4 90 Shell UI gpu-flip port 2 index 1 mode 1 result 25 tid 100',
            'gpu-submit-count pid 90 queue 3 count 2',
            'gpu-flip-count pid 90 port 2 result 0 count 1',
            'unrelated syscall output',
        ]
        for dev in ('gc', 'gbase', 'dce', 'uvd', 'vce'):
            for result in (0, 25):
                lines.append(f' 5 90 Shell UI gpu-ioctl dev {dev} request 0xc0048113 size 4 result {result} tid 100')
        summary = trace.summarize('\r\n'.join(lines))
        self.assertEqual(len(summary['requests']), 10)
        self.assertTrue(all(n == 1 for n in summary['requests'].values()))
        self.assertEqual(summary['submit_queues'], {'3': {'submits': 2, 'ibs': 3}})
        self.assertEqual(summary['ib_sizes'], {'16': 1})
        self.assertEqual(summary['flips'], {'0': 1, '25': 1})
        self.assertFalse(summary['ipc']['enabled'])

    def test_ipc_summary_matches_completion_identity_and_ignores_hex_and_noise(self):
        text = '''gnm-config record-bytes 8 connection-bytes 512 total-bytes 1024 events 2048 iov-max 16 cpus 8
  1 10 gnm_ipc_probe gnm-enter conn 139 tid 100 seq 123 op write requested 12 iovcnt 3
  2 10 gnm_ipc_probe gnm-data conn 139 tid 100 seq 123 op write iov 1 bytes 3 hex
         0: 00 01 02                                         ...
  3 10 gnm_ipc_probe gnm-io conn 139 tid 100 seq 123 op write requested 12 transferred 12 captured 8 result 0 iovcnt 3
  4 11 gnm_ipc_probe gnm-enter conn 139 tid 100 seq 124 op read requested 12 iovcnt 1
  5 11 gnm_ipc_probe gnm-io conn 139 tid 100 seq 124 op read requested 12 transferred 5 captured 5 result 0 iovcnt 1
  6 11 gnm_ipc_probe gnm-enter conn 140 tid 100 seq 125 op read requested 12 iovcnt 1
gnm-captured-cpu 7 bytes 13
  7 11 gnm_ipc_probe gnm-io conn bad truncated
'''
        summary = trace.summarize(text)
        self.assertEqual(summary['ipc'], dict(enabled=True, operations=2, captured_bytes=13,
            connections={'139': dict(operations=2, captured_bytes=13)}, pending_operations=1))
        self.assertEqual(summary['diagnostics'], [])

    def test_summary_retains_drops_faults_and_invalid_counts(self):
        summary = trace.summarize('''dtrace: buffer size lowered to 2m
dtrace: 12 drops on CPU 1
dtrace: error on enabled probe ID 1: invalid address
  1 10 UI gnm-io conn 1 tid 2 seq 3 op read requested 8 transferred 3 captured 9 result 0 iovcnt 1
''')
        self.assertEqual(len(summary['diagnostics']), 3)
        self.assertEqual(summary['ipc']['captured_bytes'], 0)
        self.assertEqual(summary['ipc']['operations'], 0)
        self.assertEqual(trace.summarize('')['requests'], {})

    def test_payload_validates_interpolated_limits(self):
        for key in ('record_bytes', 'connection_bytes', 'total_bytes', 'events'):
            for value in (0, -1, True, '64; exit(0)', 1 << 30):
                with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                    trace.payload_script(**{key: value})
        self.assertIn('alloca(256)', trace.payload_script(record_bytes=256))

    def test_actual_peer_stream_and_userspace_uio_are_required(self):
        script = trace.payload_script()
        for selection in ('->so_type == 1', '->dom_family == 1',
                          'self->gnm_unp->unp_conn', '->uio_segflg == 0'):
            self.assertIn(selection, script)
        self.assertEqual(script.count('== "/system_tmp/GnmCompositor"'), 2)
        self.assertIn('->so_gencnt', script)
        self.assertNotIn('fd_files', script)
        self.assertNotIn('copyinstr', script)

    def test_cli_default_enable_and_explicit_disable(self):
        with tempfile.TemporaryDirectory() as tmp:
            for flags, enabled in (([], True), (['--gnm-payload'], True),
                                   (['--no-gnm-payload'], False)):
                with patch.object(s24.sys, 'argv', ['s24', '--out', tmp, 'run',
                                                   '--label', 'test', *flags]), \
                        patch.object(s24, 'run', return_value=0) as run:
                    self.assertEqual(s24.main(), 0)
                    self.assertEqual(run.call_args.args[0].gnm_payload, enabled)

    def test_guest_loads_optional_fragment_before_start_and_passes_cpu_count(self):
        guest = Path(s24.HERE, 'syscore_guest.sh').read_text()
        self.assertIn('GNM_PAYLOAD=0', guest)
        self.assertIn('if [ "$GNM_PAYLOAD" = 1 ]; then\n    cat /mnt/gnm_trace.d', guest)
        self.assertLess(guest.index('cat /mnt/gpu_trace.d'), guest.index('dtrace -Z -s'))
        self.assertIn('-o $R/dt.txt "$ncpu"', guest)
        self.assertIn('ERROR: S24 observer did not start', guest)

    def test_own_native_fixture_builds_without_firmware(self):
        cc = os.environ.get('CC') or shutil.which('clang')
        lld = shutil.which('ld.lld') or '/opt/homebrew/opt/lld/bin/ld.lld'
        with tempfile.TemporaryDirectory(prefix='gnm-ipc-probe-') as directory:
            exe = build.build_native(cc, lld, 'gnm_ipc_probe', [str(Path(build.IMAGES, n))
                for n in ('native_crt.S', 'gnm_ipc_probe.c')], directory)
            self.assertEqual(Path(exe).read_bytes()[16:18], b'\x02\x00')


if __name__ == '__main__':
    unittest.main()
