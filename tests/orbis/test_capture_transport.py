"""Host-only compression, serial/packed harness and observer replay regressions.

Set M3T_CAPTURE_REPLAY to a private xlate-checks.log to replay its first complete
M3t-2 capture. No saved evidence is copied into the checkout or test output.
"""
import base64
import contextlib
import gzip
import hashlib
import io
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import capture_transport as transport
import m3t2_observer
import m3t3_observer
import run
import smoke
from test_run import N, NoisyConsole, chan, frame


def envelope(raw=None, *, compressed=None):
    if compressed is None:
        compressed = gzip.compress(raw, compresslevel=1, mtime=0)
    encoded = base64.b64encode(compressed).decode('ascii')
    return (transport.MAGIC + '\nbegin-base64 600 capture.gz\n' +
            '\n'.join(encoded[i:i+76] for i in range(0, len(encoded), 76)) +
            '\n====\n' + transport.END + '\n')


class CaptureTransport(unittest.TestCase):
    def runner(self, reply, group):
        directory = tempfile.TemporaryDirectory(prefix='capture-host-')
        self.addCleanup(directory.cleanup)
        path = str(Path(directory.name, 'results.log'))
        console = NoisyConsole(path, reply)
        channel = smoke.Channel(path, console)
        self.addCleanup(channel.close)
        runner = run.Run(console, channel)
        runner.group(group)
        return runner, console

    def shell_command(self, cmd, directory):
        # Exercise the real producer without leaving guest-style files in host /tmp.
        return transport.command(cmd).replace('/tmp/f3-capture.', str(directory) + '/f3-capture.')

    def test_real_size_synthetic_round_trip(self):
        # 256 MiB covers M2R1's largest individual capture (255 MB). Include
        # stderr diagnostics and binary/CR bytes: decoding itself is lossless.
        row = b'm3t2 synthetic 1 9 20 1 100 entry blob=' + b'00' * 1280 + b'\n'
        raw = (row * (256 * 1024 * 1024 // len(row)) +
               b'dtrace: 42 drops on CPU 0\ndtrace: error on enabled probe\n\r\x00\xff\n')
        decoded = transport.decode(envelope(raw))
        self.assertTrue(decoded == raw, 'large capture changed in transport')

    def test_corruption_truncation_concatenation_and_trailing_bytes_fail(self):
        raw = b'M3T2-CAPTURE authored\ndtrace: drops\nM3T2-END 0 0 0\n'
        compressed = gzip.compress(raw, compresslevel=1, mtime=0)
        corrupt = bytearray(compressed)
        corrupt[-8] ^= 1  # CRC, including when all text could be inflated
        bads = [compressed[:1], compressed[:-1], compressed[:-8], bytes(corrupt),
                compressed + b'\x00', compressed + b'trailing', compressed * 2]
        for data in bads:
            with self.subTest(size=len(data)), self.assertRaisesRegex(transport.CaptureError, 'gzip'):
                transport.decode(envelope(compressed=data))

    def test_strict_envelope_and_base64_no_raw_fallback(self):
        wire = envelope(b'capture\n')
        bads = ['', 'raw uncompressed capture\n', wire[:-1], wire + '\n', wire + wire,
                wire.replace(transport.MAGIC + '\n', '', 1),
                wire.replace(transport.END, 'wrong seal'), wire.replace('====\n', ''),
                wire.replace('600 capture.gz', '644 other.gz'),
                wire.replace('\nH4', '\n!4'), wire.replace('\nH4', '\n H4'),
                wire.replace('\n====', '=\n====')]
        for index, bad in enumerate(bads):
            with self.subTest(index=index), self.assertRaises(transport.CaptureError):
                transport.decode(bad)

    def test_real_base_tools_capture_stdout_stderr_failed_command_and_cleanup(self):
        raw = b'header\ndtrace: drops on CPU 0\ntrailer\n'
        with tempfile.TemporaryDirectory(prefix='capture-shell-') as directory:
            cmd = "printf 'header\\n'; printf 'dtrace: drops on CPU 0\\n' >&2; printf 'trailer\\n'; exit 1"
            result = subprocess.run(['sh', '-c', self.shell_command(cmd, directory)],
                                    capture_output=True, check=True)
            self.assertEqual(result.stderr, b'')
            self.assertEqual(transport.decode(result.stdout.decode()), raw)
            self.assertEqual(list(Path(directory).iterdir()), [])

    def test_failed_gzip_or_b64encode_never_seals_even_after_output(self):
        for tool in ('gzip', 'b64encode'):
            with self.subTest(tool=tool), tempfile.TemporaryDirectory(prefix='capture-fail-') as directory:
                stub = Path(directory, tool)
                stub.write_text('#!/bin/sh\nprintf "partial\\n"\nexit 1\n')
                stub.chmod(0o755)
                result = subprocess.run(['sh', '-c', self.shell_command('echo authored', directory)],
                                        env={**os.environ, 'PATH': directory + ':' + os.environ['PATH']},
                                        capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertNotIn(transport.END, result.stdout)
                with self.assertRaisesRegex(transport.CaptureError, 'envelope'):
                    transport.decode(result.stdout)
                self.assertEqual(list(Path(directory).iterdir()), [stub])

    def test_both_groups_decode_before_verdict_private_detail_and_scope_oracle(self):
        raw = b'header\r\ndtrace: drops on CPU 0\ninvalid-utf8=\xff\n' + \
              b'dynlib vmlib authored refused pid 123 comm fixture\ntrailer'
        historical = run.step_frame(chan(frame(0, raw.decode('utf-8', 'replace'))), 0, N)
        for group in ('m3t2', 'm3t3'):
            with self.subTest(group=group):
                runner, console = self.runner(envelope(raw), group)
                got = runner.sh('echo authored', timeout=5)
                self.assertEqual(got, historical)
                self.assertIn('gzip -1 -n -c', console.sent[0])
                self.assertEqual(runner.capture_scope_lines,
                                 ['dynlib vmlib authored refused pid 123 comm fixture'])
                with tempfile.TemporaryDirectory() as directory, contextlib.redirect_stdout(io.StringIO()):
                    runner.out = directory
                    runner.check('capture', False, 'fixed reason', private_detail=got)
                    detail = Path(directory, 'xlate-checks.log')
                    self.assertEqual(detail.read_text(), 'FAIL  capture\n' + got + '\n\n')
                    self.assertEqual(detail.stat().st_mode & 0o777, 0o600)

    def test_bad_stream_fails_session_before_any_observer_can_see_partial_text(self):
        compressed = gzip.compress(b'ok   forged\nM3T2-END 0 0 0\n')[:-1]
        for group in ('m3t2', 'm3t3'):
            with self.subTest(group=group):
                runner, _ = self.runner(envelope(compressed=compressed), group)
                with self.assertRaisesRegex(transport.CaptureError, 'capture transport FAIL'):
                    runner.sh('echo authored', timeout=5)
                self.assertFalse(runner.passed)
                self.assertFalse(runner.capture_scope_lines)

    def test_compression_cannot_hide_a_session_marker(self):
        for group in ('m3t2', 'm3t3'):
            with self.subTest(group=group):
                runner, _ = self.runner(envelope(f'F3-{N}-READY\n'.encode()), group)
                runner.nonce = N
                with self.assertRaisesRegex(RuntimeError, 'session marker'):
                    runner.sh('echo authored', timeout=5)

    def test_packed_plan_version_rejects_precompression_images(self):
        for group in ('m3t2', 'm3t3', 'setup'):
            with self.subTest(group=group):
                plan = run.Plan()
                plan.group(group)
                plan.sh('echo authored')
                legacy = hashlib.sha256(run.json.dumps(plan.packed_commands).encode()).hexdigest()[:24]
                self.assertEqual(plan.digest == legacy, group == 'setup')

    def test_packed_dispatch_and_typed_steps_use_identical_compression(self):
        with tempfile.TemporaryDirectory(prefix='capture-packed-') as directory:
            plan = run.Plan()
            plan.group('m3t2')
            plan.sh("printf 'authored\\n'; printf 'dtrace: drops\\n' >&2")
            plan.group('m3t3')
            plan.sh("printf 'second\\n'")
            packed = plan.pack(directory)
            subprocess.run(['sh', '-n', str(packed)], check=True)
            script = packed.read_text().replace('@NONCE@', N).replace(
                '/tmp/f3-capture.', directory + '/f3-capture.')
            result = subprocess.run(['sh'], input=script + '\nf3 0\nf3 1\n', text=True,
                                    capture_output=True, check=True, timeout=10)
            for index, raw in enumerate((b'authored\ndtrace: drops\n', b'second\n')):
                body = run.step_frame(chan(result.stdout), index, N)
                self.assertEqual(transport.decode(body), raw)
                self.assertIn(run.framed_command(plan.commands[index][0], index, N, capture=True),
                              packed.read_text().replace('@NONCE@', N))

    def test_simplify_gaps_are_separate_from_executed_core_failures(self):
        for staged in (False, True):
            with self.subTest(staged=staged):
                runner = run.Run(None, selected={'m3t2'})
                with patch.object(runner, 'sh', return_value='') as shell, \
                        patch.object(m3t2_observer, 'verdict', return_value=m3t2_observer.CoreResult(False, 'observer result')), \
                        contextlib.redirect_stdout(io.StringIO()):
                    run.guest_checks(runner, {'title': {'staged': staged}})
                results = {name: (ok, why) for name, ok, why in runner.results}
                deferred = dict(runner.deferred)
                expected = set()
                for image in m3t2_observer.AUTOMATIC_IMAGES:
                    base = image.removesuffix('_public')
                    tiers = ['native', 'interpreter', 'block', 'region']
                    tiers += (['chain'] if base == 'xlate_suspend_exact' else
                              ['helper'] if base == 'xlate_suspend_rep' else
                              ['compile-deferral'] if base == 'xlate_suspend_compile' else [])
                    for tier in tiers:
                        name = f'S32 M3t-2: {image} {tier} observer/verdict'
                        if tier not in m3t2_observer.CORE_TIERS:
                            why = m3t2_observer.SIMPLIFY_GAP
                        elif base == 'xlate_suspend_exact' and tier == 'block':
                            why = 'NOT EXERCISED: DTrace drops on compiled exact tiers (op-xe1.26.6.3.1)'
                        elif image.endswith('_public') and not staged:
                            why = 'NOT EXERCISED: public wrapper requires staged firmware'
                        else:
                            why = 'observer result'
                            expected.add((image, tier))
                        if why == 'observer result':
                            self.assertEqual(results[name], (False, why))
                            self.assertNotIn(name, deferred)
                        else:
                            self.assertEqual(deferred[name], why)
                            self.assertNotIn(name, results)
                self.assertEqual(deferred['S32 M3t-2: full original suite'], m3t2_observer.DEPENDENCY)
                calls = [call.args[0] for call in shell.call_args_list if 'm2_main ' in call.args[0]]
                self.assertEqual(len(calls), len(expected))
                for image, tier in expected:
                    self.assertTrue(any('m2_main ' + image + ' ' + tier + '\n' in c for c in calls))

    def test_observer_verdicts_and_drop_diagnostics_unchanged_after_transport(self):
        from test_m3t2_observer import Stream
        from test_m3t3_observer import dedicated
        text = Stream().text()
        for diagnostic in ('', 'dtrace: 42 drops on CPU 0\n', 'dtrace: error on enabled probe\n'):
            before_end, end = text.rsplit('M3T2-END', 1)
            raw = before_end + diagnostic + 'M3T2-END' + end
            restored = transport.decode(envelope(raw.encode())).decode()
            original = m3t2_observer.verdict(raw, 'thread_suspend')
            self.assertEqual(m3t2_observer.verdict(restored, 'thread_suspend'), original)
            if diagnostic:
                self.assertFalse(original[0])
                self.assertIn('DTrace drops/errors', original[1])
        replay = dedicated()
        for diagnostic in ('', 'dtrace: 42 drops on CPU 0\n', 'dtrace: error on enabled probe\n'):
            before_end, end = replay.dump().rsplit('M3T3-END', 1)
            raw = before_end + diagnostic + 'M3T3-END' + end
            restored = transport.decode(envelope(raw.encode())).decode()
            verdict = lambda text: m3t3_observer.verdict(
                text, replay.h['image'], replay.expected(), cell_name='held632')
            self.assertEqual(verdict(restored), verdict(raw))
            self.assertEqual(verdict(restored)[0], not bool(diagnostic))

    @unittest.skipUnless(os.environ.get('M3T_CAPTURE_REPLAY'), 'set M3T_CAPTURE_REPLAY to private saved log')
    def test_saved_capture_replay(self):
        rows = []
        with Path(os.environ['M3T_CAPTURE_REPLAY']).open('rb') as log:
            for line in log:
                if line.startswith(b'M3T2-CAPTURE '):
                    rows = [line]
                elif rows:
                    rows.append(line)
                    if line.startswith(b'M3T2-END '):
                        break
        self.assertTrue(rows and rows[-1].startswith(b'M3T2-END '), 'no complete private capture')
        raw = b''.join(rows)
        restored = transport.decode(envelope(raw))
        self.assertTrue(restored == raw, 'private capture changed in transport')
        image = rows[0].decode().split()[4]
        old_private, new_private = [], []
        old = m3t2_observer.verdict(raw.decode(), image, private_details=old_private)
        new = m3t2_observer.verdict(restored.decode(), image, private_details=new_private)
        self.assertTrue(new == old, 'private replay verdict changed')
        self.assertTrue(new_private == old_private, 'private replay diagnostics changed')


if __name__ == '__main__':
    unittest.main()
