"""Opt-in private S24 r11 correlation. Assertions never print captured bytes."""
import json
import os
from pathlib import Path
import re
import struct
import unittest

from gpu_capture import HEX


def trace_lines(path):
    with path.open() as stream:
        yield from stream


@unittest.skipUnless(os.environ.get('OPGPU_SETUP_R11_DIR'), 'requires private r11 evidence')
class R11Evidence(unittest.TestCase):
    def test_shared_client_arena_and_submitter_timeline(self):
        directory = Path(os.environ['OPGPU_SETUP_R11_DIR']).parent
        entries, submits, phases, interrupts, flips, ipc = {}, {}, {}, {}, [], []
        last_complete = {}
        reply_parts = []
        current = None
        for line in trace_lines(directory / 'trace.txt'):
            row = re.match(r'\s*(\d+) (\d+) (\S+) (.*)', line)
            if row:
                current = None
                time, pid, comm, body = row.groups()
                time, pid = int(time), int(pid)
                if body.startswith('gc-descriptors '):
                    match = re.search(r'tid (\d+) seq (\d+)', body)
                    tid, seq = map(int, match.groups())
                    self.assertEqual((pid, tid), (1430, 100132))
                    entries[tid] = (time, seq)
                elif body.startswith('gpu-phase '):
                    match = re.search(r'phase (\w+) submit (\d+) us (\d+) tid (\d+)', body)
                    phase, sid, duration, tid = match.groups()
                    sid, tid = int(sid), int(tid)
                    phases[sid, phase] = (time, int(duration))
                    if phase == 'export':
                        submits[sid] = entries[tid]
                    elif phase == 'complete':
                        last_complete[tid] = sid
                elif body.startswith('kevent-deliver ') and 'filter -14 ident 0x41' in body:
                    tid = int(re.search(r'tid (\d+)', body)[1])
                    interrupts[last_complete[tid]] = time
                elif body.startswith('flip-context '):
                    eop = int(re.search(r'eop (\d+)', body)[1])
                    if 198800 <= time <= 254000:
                        self.assertEqual((pid, eop), (1430, 0))
                elif body.startswith('gpu-flip ') and 198800 <= time <= 254000:
                    flips.append(time)
                elif body.startswith('gnm-io '):
                    ipc.append((time, pid, body))
                elif (pid, comm) in ((1430, 'GnmCompositor.elf'), (1436, 'eboot.bin')):
                    match = re.fullmatch(r'gnm-data conn 222 tid (\d+) seq \d+ op '
                                         r'(read|write) iov 0 bytes 64 hex', body)
                    if match:
                        self.assertEqual(int(match[1]), 100233 if pid == 1430 else 100122)
                        self.assertEqual(match[2], 'write' if pid == 1430 else 'read')
                        current = bytearray()
                        reply_parts.append(current)
            elif current is not None:
                row = HEX.match(line)
                if row:
                    chunk = bytes.fromhex(row[2])
                    self.assertEqual(int(row[1], 16), len(current))
                    self.assertLessEqual(len(current) + len(chunk), 64)
                    current.extend(chunk)
        self.assertEqual(len(reply_parts), 2)
        self.assertTrue(len(reply_parts[0]) == 64 and reply_parts[0] == reply_parts[1])
        # Typed startup metadata only: the rest of the private reply stays out
        # of assertions/output. Seven 2-MiB system chunks contain the fault VA.
        system, video, system_chunks = struct.unpack_from('<QQI', reply_parts[0])
        self.assertEqual((system, video, system_chunks), (0x1000000000, 0x1080000000, 7))
        self.assertTrue(system <= 0x1000000500 < system + system_chunks * 0x200000)
        self.assertEqual(submits[532], (198844, 233837985049))
        self.assertEqual(submits[533], (237277, 272270917871))
        self.assertEqual(submits[534], (253897, 288890806984))
        self.assertEqual(phases[532, 'execute'], (237261, 38415834))
        self.assertEqual(phases[533, 'execute'], (253884, 16606440))
        self.assertEqual((interrupts[532], interrupts[533]), (237261, 253885))
        self.assertNotIn(534, interrupts)
        self.assertEqual(flips, [198842, 237275, 253895])
        self.assertEqual(len(ipc), 45)
        self.assertFalse(any(38112 < time < 643136 for time, _, _ in ipc))
        shell_ui = [(time, body) for time, pid, body in ipc if pid == 1436]
        self.assertTrue(shell_ui)
        self.assertTrue(all(26917 <= time <= 36169 for time, _ in shell_ui))

    def test_short_tail_already_present_at_ioctl_entry(self):
        directory = Path(os.environ['OPGPU_SETUP_R11_DIR'])
        admission = (directory / 'fault-00-admission.bin').read_bytes()
        consumed = (directory / 'fault-00-consumed.bin').read_bytes()
        self.assertTrue(admission == consumed)
        self.assertEqual(len(admission), 1330 * 4)
        records = json.loads((directory.parent / 'gpu-captures.json').read_text())['records']
        # Identity comes from the long/short same-VA pair, not nearest time.
        tails = [r for r in records if r['kind'] == 'gc_tail' and r['complete']
                 and r['address'] == 0x1000000500 and r['index'] == 11
                 and r['size'] == 670 * 4
                 and any(long['kind'] == 'gc_tail' and long.get('seq') == r['seq']
                         and long.get('index') == 5 and long.get('address') == r['address']
                         and long.get('size') == 1330 * 4 for long in records)]
        self.assertEqual(len(tails), 1)
        seq = tails[0]['seq']
        for kind in ('gc_entry_tail', 'gc_tail'):
            matches = [r for r in records if r['kind'] == kind and r['seq'] == seq
                       and r['index'] in (5, 11)]
            self.assertEqual(len(matches), 2)
            for record in matches:
                self.assertTrue(record['complete'])
                start = record['offset']
                self.assertTrue(bytes.fromhex(record['hex']) == admission[start:start + 64])
        # A complete EOP occupies the end of the short generation. Its high
        # data dword replaces the old long generation's ordinary NOP header.
        self.assertEqual(struct.unpack_from('<I', admission, 664 * 4)[0],
                         0xc0000000 | (4 << 16) | (0x47 << 8))
        self.assertEqual(struct.unpack_from('<Q', admission, 668 * 4)[0], 0)
        prior = (directory / 'fault-00-generation-000.bin').read_bytes()
        self.assertEqual(struct.unpack_from('<I', prior, 669 * 4)[0], 0xc0001000)
        self.assertTrue(prior[670 * 4:674 * 4] == admission[670 * 4:674 * 4])
        marker = struct.unpack_from('<I', admission, 670 * 4)[0]
        self.assertEqual(marker >> 30, 1)
        # The faulting word is an existing repeated payload, not a new header
        # or a value from any retained intersecting completion write.
        self.assertGreater(sum(struct.unpack_from('<I', prior, i)[0] == marker
                               for i in range(0, len(prior), 4)), 1)
        writes = [json.loads(line) for line in
                  (directory / 'ib-write-provenance.jsonl').read_text().splitlines()]
        self.assertEqual(len(writes), 60)
        for write in writes:
            start = write['ib_offset']
            end = start + write['bytes']
            for header in (653 * 4, 659 * 4, 664 * 4, 669 * 4):
                self.assertFalse(start < header + 4 and end > header)
            self.assertNotIn(marker, (write['value'] & 0xffffffff, write['value'] >> 32))
        self.assertEqual({r['ib_offset'] for r in writes}, {32, 816, 2160, 2648, 5288})
        # These two scalar writes land in the NOP storage immediately BEFORE
        # the EOP; neither spans the replaced header at dword 669.
        current = [r for r in writes if r['writer_submit'] == 534]
        self.assertEqual([r['ib_offset'] for r in current], [32, 2648])


if __name__ == '__main__':
    unittest.main()
