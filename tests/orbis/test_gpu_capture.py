"""Host parser bounds and preservation checks for S24 binary artifacts."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import gpu_capture as capture
import gpu_ipc_trace as trace
import syscore_explore as s24


def ib(n=4, size=4, seq=123):
    return (f' 1 90 Shell UI ib-capture tid 100 seq {seq} queue 3 index 0 '
            f'address 0x200000000 size {size} captured {n} flip-seq 5 '
            'flip-token-out 0x1234 flip-token-known 0 flip-token 0x0\n')


class GPUCapture(unittest.TestCase):
    def test_entry_tail_is_distinct_from_admitted_tail_and_marks_prefix_limit(self):
        tail = (' 10 90 app gc-entry-tail tid 100 seq 123 index 5 header 0xc0023f00 '
                'address 0x1000100900 size 4 offset 0 captured 4\n'
                ' 0: 00 00 00 80\n')
        records, errors = capture.parse(tail)
        self.assertEqual(errors, [])
        self.assertEqual(records[0]['kind'], 'gc_entry_tail')
        self.assertTrue(records[0]['complete'])
        self.assertEqual(capture.parse(tail.replace('index 5', 'index 16'))[0], [])
        with tempfile.TemporaryDirectory() as tmp:
            capture.write_artifacts(tail, tmp, s24.REPO)
            meta = json.loads(Path(tmp, 'gpu-captures.json').read_text())['records'][0]
            self.assertEqual(meta['capture_source'], 'cpu-before-graphics-lock')

    def test_admission_table_and_tail_preserve_stage_and_partial_drops(self):
        table = (' 10 90 app gc-descriptors tid 100 seq 123 request 0xc0108102 '
                 'queue 3 count 1 address 0x800001000 captured 16\n')
        tail = (' 11 90 app gc-ib-tail tid 100 seq 123 index 0 header 0xc0023f00 '
                'address 0x1000100900 size 2680 offset 2616 captured 64\n')
        text = table + ' 0: 00 3f 02 c0 00 09 10 00 10 70 00 00 9e 02 70 00\n'
        text += tail + ' 0: 00 10 00 c0\n'
        text += 'dtrace: 1 drops on CPU 0\n'
        records, errors = capture.parse(text)
        self.assertEqual([r['kind'] for r in records], ['gc_descriptors', 'gc_tail'])
        self.assertEqual(records[0]['time_ms'], 10)
        self.assertEqual(records[0]['data'][8:12], bytes.fromhex('10700000'))
        self.assertTrue(records[0]['complete'])
        self.assertFalse(records[1]['complete'])
        self.assertEqual(records[1]['recovered'], 4)
        self.assertEqual(len(errors), 2)
        with tempfile.TemporaryDirectory() as tmp:
            capture.write_artifacts(text, tmp, s24.REPO)
            meta = json.loads(Path(tmp, 'gpu-captures.json').read_text())['records']
            self.assertEqual(meta[0]['capture_source'], 'cpu-before-graphics-lock')
            self.assertEqual(meta[1]['capture_source'], 'cpu-after-descriptor-copy-before-export')
            self.assertFalse(meta[1]['complete'])
        for invalid in (tail.replace('offset 2616', 'offset 2612'),
                        tail.replace('captured 64', 'captured 65'),
                        table.replace('captured 16', 'captured 32')):
            with self.subTest(invalid=invalid):
                self.assertEqual(capture.parse(invalid)[0], [])
                self.assertIn('over-budget', capture.parse(invalid)[1][0])

    def test_tracemem_header_ascii_and_crlf(self):
        text = ib() + '\n             0  1  2  3  4  5  6  7  8  9  a  b  c  d  e  f  0123456789abcdef\n'
        text += '         0: 00 01 ff 02                                      deadbeef\n'
        records, errors = capture.parse(text.replace('\n', '\r\n'))
        self.assertEqual(records[0]['data'], bytes([0, 1, 255, 2]))
        self.assertTrue(records[0]['complete'])
        self.assertEqual(records[0]['queue'], 3)
        self.assertEqual(records[0]['address'], 0x200000000)
        self.assertEqual(errors, [])

    def test_missing_suffix_wrong_offsets_and_unrelated_dumps(self):
        text = ib(8, 8) + ' 0: 01 02 03 04  ....\n 8: 05 06 07 08  ....\n'
        text += ' 1 10 Other gnm-data hex\n 0: aa bb cc dd\n'
        records, errors = capture.parse(text)
        self.assertEqual(records[0]['data'], bytes([1, 2, 3, 4]))
        self.assertFalse(records[0]['complete'])
        self.assertEqual(len(errors), 2)
        records, errors = capture.parse(ib() + 'dtrace: error invalid address\n 0: aa bb cc dd\n')
        self.assertEqual(records[0]['data'], b'')
        self.assertEqual(len(errors), 2)

    def test_per_ib_run_and_event_limits_including_fault_reservations(self):
        records, errors = capture.parse(ib(65537, 65537))
        self.assertEqual(records, [])
        self.assertEqual(len(errors), 1)
        records, errors = capture.parse(''.join(ib(65536, 65536, i) for i in range(9)))
        self.assertEqual(len(records), 8)
        self.assertTrue(any('over-budget' in e for e in errors))
        records, errors = capture.parse(ib(0, 4) * 4097)
        self.assertEqual(len(records), 4096)
        self.assertEqual(len(errors), 1)

    def test_dce_payload_pc_short_input_and_oversized_rejection(self):
        header = ' 1 2 GnmCompositor dce-payload tid 3 seq 4 request 0xc0308203 pc 0xabc captured '
        records, errors = capture.parse(header + '4\n 0: 00 ff aa 12  ....\n' + header + '65\n')
        self.assertEqual(len(records), 1)
        self.assertEqual(records[0]['pc'], 0xabc)
        self.assertEqual(records[0]['data'], b'\x00\xff\xaa\x12')
        self.assertEqual(len(errors), 1)

    def test_artifacts_metadata_raw_bytes_kevents_and_decoder_failure(self):
        text = ib() + ' 0: 01 02 03 04  ....\n'
        text += ' 2 3 GnmCompositor kevent-register tid 4 queue 0x1 filter -14 ident 0x41 flags 0x1 udata 0xa\n'
        with tempfile.TemporaryDirectory() as tmp:
            with patch.object(capture.subprocess, 'run', side_effect=OSError('decoder missing')):
                capture.write_artifacts(text, tmp, s24.REPO, decoder='/missing')
            directory = Path(tmp)
            self.assertEqual((directory / 'gpu-ibs/ib-0000.bin').read_bytes(), b'\x01\x02\x03\x04')
            meta = json.loads((directory / 'gpu-captures.json').read_text())['records'][0]
            self.assertIsNone(meta['flip_token'])
            self.assertEqual(meta['flip_token_out'], 0x1234)
            self.assertIn('filter -14 ident 0x41 flags 0x1 udata 0xa', (directory / 'kevents.txt').read_text())
            self.assertIn('decoder missing', (directory / 'gpu-ib-decoded.txt').read_text())

    def test_missing_ib_creates_diagnostic_without_empty_binary(self):
        text = ib() + 'dtrace: error invalid address\n'
        with tempfile.TemporaryDirectory() as tmp:
            capture.write_artifacts(text, tmp, s24.REPO, decoder='/missing')
            self.assertEqual(list(Path(tmp, 'gpu-ibs').glob('*.bin')), [])
            meta = json.loads(Path(tmp, 'gpu-captures.json').read_text())
            self.assertIsNone(meta['records'][0]['file'])
            self.assertTrue(meta['diagnostics'])

    def test_runtime_map_capture_merges_with_trace_and_decodes_actual_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp, 'opgpu-ibs'); root.mkdir()
            (root / 'ib-0000.bin').write_bytes(b'\x00\x37\x03\xc0')
            meta = dict(pid=3, ctx=1, request_seq=4, submit_id=5, queue=0,
                        index=0, address=0x200000000, kind=0, size=4, captured=4,
                        recovered=4, complete=True, truncated=False, flip_token=0, file='ib-0000.bin')
            (root / 'captures.jsonl').write_text(json.dumps(meta) + '\n')
            with patch.object(capture.subprocess, 'run') as decode:
                decode.return_value.returncode = 0
                capture.write_artifacts('', tmp, s24.REPO, decoder='/decoder')
            record = json.loads(Path(tmp, 'gpu-captures.json').read_text())['records'][0]
            self.assertEqual(record['capture_source'], 'opgpu-maps')
            self.assertEqual(record['ib_kind'], 0)
            self.assertEqual(record['flip_token'], 0)
            self.assertEqual(Path(tmp, record['file']).read_bytes(), b'\x00\x37\x03\xc0')
            self.assertEqual(decode.call_args.args[0][-1], '0x200000000')

    def test_runtime_ring_captures_preserve_bytes_and_metadata_in_artifacts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp, 'opgpu-ibs'); root.mkdir()
            captures = []
            for index, (depth, size) in enumerate([(0, 4), (1, 8)]):
                name = f'ib-{index:04d}.bin'
                (root / name).write_bytes(b'\x00\x37\x03\xc0')
                # Capture::ring_ibs emits execution snapshots, with no SUBMIT
                # request sequence, descriptor kind or flip association.
                captures.append(dict(pid=3, ctx=1, ring=True, queue=41, depth=depth,
                                     address=0x200000000 + index * 0x1000, size=size,
                                     captured=4, truncated=size > 4, file=name))
            (root / 'captures.jsonl').write_text(
                ''.join(json.dumps(meta) + '\n' for meta in captures))
            with patch.object(capture.subprocess, 'run') as decode:
                decode.return_value.returncode = 0
                capture.write_artifacts('', tmp, s24.REPO, decoder='/decoder')
            artifact = json.loads(Path(tmp, 'gpu-captures.json').read_text())
            self.assertEqual(artifact['diagnostics'], [])
            self.assertEqual(len(artifact['records']), 2)
            self.assertEqual(decode.call_count, 2)
            decoded = Path(tmp, 'gpu-ib-decoded.txt').read_text()
            for record, meta, call in zip(artifact['records'], captures, decode.call_args_list):
                for key in meta.keys() - {'file'}:
                    self.assertEqual(record[key], meta[key])
                self.assertEqual(record['kind'], 'ib')
                self.assertEqual(record['capture_source'], 'opgpu-ring')
                self.assertEqual(record['recovered'], 4)
                self.assertTrue(record['complete'])
                self.assertIsNone(record['ib_kind'])
                self.assertIsNone(record['seq'])
                self.assertFalse(record['flip_token_known'])
                self.assertIsNone(record['flip_token'])
                self.assertEqual(record['flip_relation'], 'compute ring; no SUBMIT flip association')
                self.assertEqual(Path(tmp, record['file']).read_bytes(), b'\x00\x37\x03\xc0')
                self.assertEqual(call.args[0],
                                 ['/decoder', str(Path(tmp, record['file'])), hex(record['address'])])
                self.assertIn(json.dumps(record, sort_keys=True), decoded)

    def test_runtime_ring_capture_rejects_short_binary(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp, 'opgpu-ibs'); root.mkdir()
            (root / 'ib-0000.bin').write_bytes(b'\x00\x37')
            meta = dict(pid=3, ctx=1, ring=True, queue=41, depth=0, address=0x200000000,
                        size=4, captured=4, truncated=False, file='ib-0000.bin')
            (root / 'captures.jsonl').write_text(json.dumps(meta) + '\n')
            records, errors = capture.runtime_records(tmp)
            self.assertEqual(records, [])
            self.assertEqual(errors, ['invalid runtime IB record 0: binary length disagrees with manifest'])

    def test_phase_and_eop_delivery_artifacts(self):
        text = (' 2 3 gc_exec gpu-phase phase export submit 1 us 123 tid 4\n'
                ' 3 3 gc_exec kevent-deliver tid 4 filter -14 ident 0x41\n'
                'gpu-phase-count pid 3 phase export count 1\n')
        with tempfile.TemporaryDirectory() as tmp:
            capture.write_artifacts(text, tmp, s24.REPO)
            self.assertIn('filter -14 ident 0x41', Path(tmp, 'kevents.txt').read_text())
            self.assertIn('us 123', Path(tmp, 'gpu-phases.txt').read_text())
            self.assertIn('count 1', Path(tmp, 'gpu-phases.txt').read_text())

    def test_probe_reserves_before_read_and_wires_pre_teardown_stacks(self):
        self.assertLess(trace.CAPTURE.index('ib_bytes += this->n'), trace.CAPTURE.index('copyin(self->ib_address'))
        self.assertIn('ib-admit', trace.CAPTURE)
        self.assertIn('65536', trace.CAPTURE)
        self.assertIn('524288 - ib_bytes', trace.CAPTURE)
        self.assertIn('uregs[R_RIP]', trace.CAPTURE)
        self.assertIn('flip_seq[0] = (uint64_t)0', trace.CAPTURE)
        self.assertIn('flip_out[0] = (uint64_t)0', trace.CAPTURE)
        self.assertIn('flip_token[0] = (uint64_t)0', trace.CAPTURE)
        self.assertIn('(uint64_t *)copyin((uintptr_t)arg1 + 32, 32)', trace.CAPTURE)
        # The real executable is GnmCompositor.elf. Selecting the old fixture's
        # shorter name silently erased its real queue/ident registrations.
        self.assertNotIn('execname == "GnmCompositor"', trace.CAPTURE)
        self.assertNotIn('struct kevent', trace.CAPTURE)
        guest = Path(s24.HERE, 'syscore_guest.sh').read_text()
        self.assertLess(guest.index('. /mnt/stacks.sh'), guest.index('kill $D; wait $D'))
        stacks = Path(s24.HERE, 'syscore_stacks.sh').read_text()
        self.assertIn('ustack(64)', stacks)
        self.assertIn('"eboot.bin"', stacks)
        self.assertIn('stacks', s24.SECTIONS)


if __name__ == '__main__':
    unittest.main()
