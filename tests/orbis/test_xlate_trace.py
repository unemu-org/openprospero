"""Authored XI outputs and disassembly. These tests never execute a guest."""
from copy import deepcopy
import contextlib
import io
import os
from pathlib import Path
import re
import shlex
import signal
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import build
import run
import xlate_trace as xl


# Authored addresses and IDs, deliberately different between the three runs.
# Timestamps are serialized out of order to exercise DTrace's per-CPU buffers.
PIN = xl._pin()
PC = 0x400220
ORACLE_SPAN = 0x7ffffffff000

# Authored bench only: results.log from check/20261109-072429, lines
# 9107-9129 (stdout/status) and 84577-84581 (DTrace aggregates).
# Keep the timeout and partial counts verbatim; this is deliberately failing
# evidence, with no synthetic completion or STATS report attached to it.
BENCH_TIMEOUT_CAPTURE = '''xl-v3=1
xl-waited=1
xl-dtrace-rc=0
xl-cleanup-rc=0
XL-PID xlate_bench native1 3564
XL-OUT-BEGIN xlate_bench native1

XL-OUT-END xlate_bench native1
XL-STATUS xlate_bench native1 0
XL-PID xlate_bench xlate 3578
XL-OUT-BEGIN xlate_bench xlate

XL-OUT-END xlate_bench xlate
XL-STATUS xlate_bench xlate 124
XL-PID xlate_bench fp 3592
XL-OUT-BEGIN xlate_bench fp

XL-OUT-END xlate_bench fp
XL-STATUS xlate_bench fp 124
XL-TRACE-BEGIN
XL-READY
3564 bench 111891759909 113537957791 100000
3578 bench 113901915428 133600137918 71690
3592 bench 133981364585 153661565043 70746
XL-TRACE-END
'''


def add(r, event, fields, tid=None):
    if event == 'entry' and r.fixture in xl.SONY_IMAGES and len(fields) == 7:
        fields = (*fields, fields[3])  # authored raw entry RDX, separate from decoded arg2
    r.events.append((tid or r.pid + 10000, len(r.events) + 1, event, tuple(fields)))


def call(r, name, args=(0, 0, 0, 0, 0, 0), result=0, error=0, returns=True):
    add(r, 'entry', (name, *args))
    if returns:
        add(r, 'return', (name, result, args[2], error))


def proof(r, span=ORACLE_SPAN, fp=False):
    add(r, 'xi register-process', (xl.XI_VERSION,))
    add(r, 'xi report', (5, span, PIN, 3))
    add(r, 'xi report', (7, 120000, 100001 if r.fixture == 'xlate_bench' else 3, 0))
    r.native = {'mmap': 2, 'munmap': 1}
    add(r, 'mmap', (xl.XI_AMD64_BAND_LO, 0))
    add(r, 'mmap', (xl.XI_AMD64_BAND_LO + 0x4000, 0))


def signal_record(name):
    # READ: FreeBSD amd64/trap.c:409-492, vm/vm_fault.c:765-805,
    # images/sce.ld and the linked fixture instructions (checked below).
    if name == 'xlate_fault_none':
        return (10, 12, 12, 0x810000000)
    return xl.NATIVE_SIGNALS[name]


def register_output():
    # Authored from exec_setregs (exec_machdep.c:422-452), Orbis argument
    # normalization (orbis_sysvec.c:105-106), and cpu_set_syscall_retval
    # (vm_machdep.c:563-602). This is a READ oracle, not a VM measurement.
    mask = (1 << 64) - 1
    row = [0] * 18
    row[4], row[7], row[16], row[17] = xl.STACK_HI - 0x108, xl.STACK_HI - 0x100, 0x200, 1
    rows = [row.copy()]
    row[3], row[5] = 0x3333, 0x5555
    row[8:16] = [0x8888, 0x9999, 0xaaaa, 0, 0xcccc, 0xdddd, 0xeeee, 0xffff]

    def snap(rax, rdx, rdi, rsi, entry_flags, error=False):
        row[0], row[1], row[2], row[6], row[7] = rax, row[10], rdx, rsi, rdi
        row[11] = entry_flags
        flags = entry_flags & ~1 | int(error)
        row[16], row[17] = ((flags & 0xd5 | 2) << 8) | (flags >> 11 & 1), mask
        rows.append(row.copy())

    snap(20, 20, 1, 0x4009da, 0xe97)
    snap(9, 20, mask, 0x4009da, 0xe96, True)  # error preserves input RDX
    snap(0, 0, 0, 0, 0x646)
    snap(78, 0, 0, 0, 0x646, True)
    snap(0, 0, 0x80, 0x404658, 0x647)
    snap(0, 0, 0x81, 0x404010, 0x646)
    row[0], row[3] = 0x123456789abcdef0, 0x76543210fedcba98
    rows.append(row.copy())
    snap(0, 0, 0x80, 0x404660, 0x646)
    row[8:11] = [mask, 0, 0x1002]
    snap(0x810000000, 3, 0, 0x4000, 0x646)
    row[8:11] = [0, 0, 0]
    snap(0, 0, 0x810000000, 0x4000, 0x646)
    return (b'xlate_regs: call ok\n' + b''.join(struct.pack('<18Q', *r) for r in rows)
            + struct.pack('<2Q', 0, 0x404018))

def thread_run(r, translated):
    main, child = r.pid+10000, r.pid+20000
    def invoke(tid, func, args=(0,)*6, result=0, returns=True):
        add(r, 'entry', (func, *args), tid)
        if returns:
            add(r, 'return', (func, result, args[2], 0), tid)
    if r.fixture == 'xlate_thr':
        for i in range(8):
            invoke(main, 'orbis_thr_new', (xl.THR_PARAM+i*120, 104, 0, 0, 0, 0))
            invoke(child+i, 'thr_exit', (xl.THR_STATE+i*120, 0, 0, 0, 0, 0), returns=translated)
        for i in range(8):
            invoke(main, 'orbis_umtx_op', (xl.THR_STATE+i*120, 2, 0, 0, 0, 0))
        invoke(main, 'write', (1, xl.THR_RECORDS, 1344, 0, 0, 0), 1344)
        r.stdout = b''.join(struct.pack('<20Q', 455, 0, 0, 0x3333,
            xl.THR_STACK+(i+1)*16384-8, 0, 104, 0x1230+i, 0, 0, 0, 0x246,
            0xcccc, 0xdddd, 0xeeee, 0xffff, 0x4600, 1, 0x12340000+i, 0)
            for i in range(8)) + struct.pack('<8Q', *range(child, child+8))
    elif r.fixture == 'xlate_thr_churn':
        for i in range(1, 2001):
            invoke(main, 'orbis_thr_new', (0x404030, 104, 0, 0, 0, 0))
            invoke(child+i, 'thr_exit', (0x404010, 0, 0, 0, 0, 0), returns=translated)
            invoke(main, 'orbis_umtx_op', (0x404010, 2, 0, 0, 0, 0))
            if i in (100, 1000, 2000):
                invoke(main, 'write', (1, 0x404008, 4, 0, 0, 0), 4)
                invoke(main, 'nanosleep', (0x404020, 0, 0, 0, 0, 0))
        r.stdout = b'RSS\n'*3
        r.rss = {1: 10000, 2: 10200, 3: 10300}
    else:
        invoke(main, 'orbis_thr_new', (0x404030, 104, 0, 0, 0, 0))
        invoke(main, 'thr_exit', (0x404018, 0, 0, 0, 0, 0), returns=translated)
        invoke(child, 'orbis_umtx_op', (0x404018, 2, 0, 0, 0, 0))
        invoke(child, 'nanosleep', (0x404008, 0, 0, 0, 0, 0))
        invoke(child, 'thr_exit', (0x404020, 0, 0, 0, 0, 0))
        main = child
    invoke(main, '_exit', returns=False)
    if translated:
        r.native.update(thr_new=8 if r.fixture == 'xlate_thr' else 2000
                        if r.fixture == 'xlate_thr_churn' else 1, thr_exit=1)
    return r


def rung_output(name):
    """Authored native results, assuming A/K's M2t-1 design, not a VM capture."""
    if name == 'xlate_auxv':
        argv = b'./xlate_auxv\0'
        aux = struct.pack('<8Q', 6, 0x4000, 7, 0, 9, 0x4000e8, 0, 0)
        chunks = [struct.pack('<Q', 1), argv, aux, struct.pack('<Q', 8),
                  struct.pack('<3Q', 0x123456789abcdef0, 0x4f50, 1)]
        pointers = [0x404008, xl.STACK_HI-0x80, xl.STACK_HI-0x200, 0x404010, 0x404018]
    elif name == 'xlate_mxcsr':
        chunks = [struct.pack('<I', 0x9fc0), struct.pack('<8I',
                  0x3f800001, 0x00800000, 0x00400000, 0x5fbf,
                  0x3f800001, 0, 0, 0xdfff)]
        pointers = [0x404008, 0x40400c]
    else:
        chunks = [{
            'xlate_cpuid': struct.pack('<34I', 0xd, 1, 2, 3, 4, 0x123456, 6, 7,
                                      *range(8, 34)),
            'xlate_sreg': struct.pack('<6H', 0x43, 0x3b, 0, 0, 0, 0),
            'xlate_flags': struct.pack('<11Q', 0x246, 0x200246, 0x246, 0x40246,
                                      0x246, 0x246, 0x43, 0x3b, 0x4f50, 1, 0x200ed7),
            'xlate_rdtsc': struct.pack('<8Q', 1, 1, 1, 1, 1, 1, 1, 1),
        }[name]]
        pointers = [0x404008]
    return chunks, pointers


def fixture_run(name, mode, pid, *, span=ORACLE_SPAN):
    r = xl.Run(name, mode, pid, status=0)
    translated = mode == 'xlate'
    f = xl.FIXTURES[name]
    if translated:
        proof(r, span)
    if f.kind == 'thread':
        return thread_run(r, translated)
    if name == 'xlate_va':
        for number, func, args in (
                (477, 'orbis_mmap', (xl.XI_AMD64_HOLE_LO, 0x4000, 3, 0x1012, 2**64-1, 0)),
                (477, 'orbis_mmap', (xl.XI_AMD64_BAND_LO, 0x4000, 3, 0x1012, 2**64-1, 0)),
                (74, 'orbis_mprotect', (xl.XI_AMD64_HOLE_LO, 0x4000, 3, 0, 0, 0)),
                (75, 'madvise', (xl.XI_AMD64_HOLE_LO, 0x4000, 0, 0, 0, 0)),
                (73, 'orbis_munmap', (xl.XI_AMD64_HOLE_LO, 0x4000, 0, 0, 0, 0))):
            if translated:
                add(r, 'xi refused', (xl.GUEST, number, 12, 7))
            if func != 'madvise' or not translated:
                call(r, func, args, result=args[0] if func == 'orbis_mmap' and not translated else 0,
                     error=12 if translated else 0)
        addr = xl.XI_AMD64_BAND_HI if translated else xl.XI_AMD64_BAND_LO + 0x10000
        call(r, 'orbis_mmap', (xl.XI_AMD64_BAND_LO+0x10000, 0x4000, 3, 0x1002, 2**64-1, 0), addr)
        call(r, 'write', (1, 0x404008, 8, 0, 0, 0), 8)
        r.stdout = struct.pack('<Q', addr)
        r.status = 31 if translated else 0
        call(r, '_exit', (r.status, 0, 0, 0, 0, 0), returns=False)
    elif f.kind == 'delivered':
        call(r, 'sigaction', (f.signal, 0x404008, 0, 0, 0, 0))
        if name == 'xlate_sigcatch':
            call(r, 'thr_self', (0x404028, 0, 0, 0, 0, 0))
            call(r, 'orbis_thr_kill', (pid+10000, 31, 0, 0, 0, 0))
            code, addr = 0x10007, 0
        else:
            sig = signal_record(name)
            add(r, 'signal', sig)
            code, addr = sig[1], sig[3]
            if translated:
                add(r, 'xi trap', (1, 6, sig[3], 4))
        r.stdout = b'caught'
        call(r, 'write', (1, 0x400219 if name == 'xlate_sigcatch' else 0x4001b6, 6, 0, 0, 0), 6)
        call(r, '_exit', returns=False)
    elif f.signal:
        if name in ('xlate_fetch_read', 'xlate_fetch_unmapped'):
            call(r, 'orbis_mmap', (0x10000000, 0x4000, 7, 0x1012, 2**64-1, 0), 0x10000000)
            call(r, 'orbis_mprotect' if name == 'xlate_fetch_read' else 'orbis_munmap',
                 (0x10000000, 0x4000, 1 if name == 'xlate_fetch_read' else 0, 0, 0, 0))
        if name == 'xlate_fault_none':
            call(r, 'orbis_mmap', (0, 0x4000, 0, 0x1002, 2**64-1, 0), 0x810000000)
        if name.startswith('xlate_trap_'):
            r.stdout = (name+'\n').encode()
            msg = {'de': 0x400155, 'hlt': 0x40014f, 'icebp': 0x40014f,
                   'int3': 0x40014f, 'noncanon': 0x40015b, 'ss': 0x40015c}.get(name.removeprefix('xlate_trap_'), 0x400150)
            call(r, 'write', (1, msg, len(r.stdout), 0, 0, 0), len(r.stdout))
        sig = signal_record(name)
        add(r, 'signal', sig)
        r.status = 128+sig[0]
        if translated and f.trap:
            form, detail = f.trap
            rip = xl.PGFLT_RIPS[name] if form == 5 else sig[3]
            add(r, 'xi trap', (form, detail, rip, f.signal))
    elif name in ('xlate_auxv', 'xlate_cpuid', 'xlate_sreg', 'xlate_flags', 'xlate_rdtsc', 'xlate_mxcsr'):
        chunks, pointers = rung_output(name)
        r.stdout = b''.join(chunks)
        for chunk, ptr in zip(chunks, pointers):
            call(r, 'write', (1, ptr, len(chunk), 0, 0, 0), len(chunk))
        call(r, '_exit', returns=False)
    elif name == 'xlate_min':
        r.stdout = b'xlate_min: write ok\n'
        call(r, 'write', (1, 0x40019d, 20, 0, 0, 0), 20)
        call(r, 'write', (2**64-1, 0x40019d, 20, 0, 0, 0), error=9)
        call(r, '_exit', returns=False)
    elif name == 'xlate_regs':
        r.stdout = register_output()
        call(r, 'write', (1, 0x4009da, 20, 0, 0, 0), 20)
        call(r, 'write', (2**64-1, 0x4009da, 20, 0, 0, 0), error=9)
        call(r, 'sched_yield')
        add(r, 'entry', ('#635', 0, 0, 0, 0, 0, 0))
        add(r, 'nosys', (635, 0x40041b))
        add(r, 'return', ('#635', 0, 0, 78))
        for op, ptr in ((0x80, 0x404658), (0x81, 0x404010), (0x80, 0x404660)):
            call(r, 'orbis_sysarch', (op, ptr, 0, 0, 0, 0))
        call(r, 'orbis_mmap', (0, 0x4000, 3, 0x1002, 2**64-1, 0), 0x810000000)
        call(r, 'orbis_munmap', (0x810000000, 0x4000, 0, 0, 0, 0))
        call(r, 'write', (1, 0x404028, 1600, 0, 0, 0), 1600)
        call(r, '_exit', returns=False)
    elif name == 'xlate_sig':
        # Inherited actions are a calibration input; the authored parent has
        # defaults, an empty mask and disabled alternate stack.
        data = bytearray(4216)
        for sig in range(128):
            struct.pack_into('<I', data, sig * 32 + 8, 2)  # default SA_RESTART
        struct.pack_into('<I', data, 4096+16+16, 4)  # SS_DISABLE
        struct.pack_into('<Q', data, 4136, 1)       # queried SIGUSR1 = SIG_IGN
        struct.pack_into('<QI4I', data, 4168, 0x400334, 0x40, 0x20000000, 0, 0, 0)
        struct.pack_into('<I', data, 4200, 0x20000000)
        r.stdout = bytes(data)
        for sig in range(1, 129):
            call(r, 'sigaction', (sig, 0, 0x404058 + (sig-1)*32, 0, 0, 0))
        call(r, 'sigprocmask', (1, 0, 0x405058, 0, 0, 0))
        call(r, 'sigaltstack', (0, 0x405068, 0, 0, 0, 0))
        call(r, 'sigaction', (30, 0x404008, 0, 0, 0, 0))
        call(r, 'sigaction', (31, 0x404028, 0, 0, 0, 0))
        call(r, 'sigaction', (30, 0, 0x405080, 0, 0, 0))
        call(r, 'sigaction', (31, 0, 0x4050a0, 0, 0, 0))
        call(r, 'sigprocmask', (1, 0x404048, 0, 0, 0, 0))
        call(r, 'sigprocmask', (1, 0, 0x4050c0, 0, 0, 0))
        call(r, 'write', (1, 0x404058, 4216, 0, 0, 0), 4216)
        call(r, '_exit', returns=False)
    elif name == 'xlate_fd':
        call(r, 'fcntl', (0, 0, 0, 0, 0, 0), 3)
        call(r, 'close', (3, 0, 0, 0, 0, 0))
        for fd in range(64):
            call(r, 'fcntl', (fd, 1, 0, 0, 0, 0), error=0 if fd < 3 else 9)
        call(r, '_exit', returns=False)
    else:
        call(r, '_exit', returns=False)
    if translated and f.signal and f.kind != "delivered":
        # READ: runtime/orbis-xlate/XI.md:224-235. Fatal delivery cannot return to STATS.
        r.events = [row for row in r.events if not (row[2] == 'xi report' and row[3][0] == 7)]
    return r


def authored(*, native_only=False, span=ORACLE_SPAN):
    runs = {}
    pid = 101
    for name in xl.FIXTURES:
        for mode in ('native1', 'native2') if native_only else ('native1', 'native2', 'xlate'):
            runs[name, mode] = fixture_run(name, mode, pid, span=span)
            pid += 111
    if not native_only:
        r = fixture_run('xlate_min', 'xlate', pid)
        r.mode = 'selftest'
        guest_events = [row for row in r.events if row[2] in ('entry', 'return', 'mmap')]
        # Insert startup self-test probes between CONFIG and STATS.
        r.events = r.events[:2]
        for fields in ((0, 73, 12, 8), (0, 477, 12, 8), (0, 74, 12, 8),
                       (0, 499, 1, 9), (0, 573, 78, 10), (0, 518, 78, 11)):
            add(r, 'xi refused', fields)
        add(r, 'xi virtual', (416,))
        call(r, 'sigaction', (30, 0, 0x7f7fd198, 0, 0, 0))
        add(r, 'xi report', (6, 8, 255, 0))
        add(r, 'xi report', (7, 120000, 3, 0))
        for tid, _, event, fields in guest_events:
            add(r, event, fields, tid)
        runs['xlate_min', 'selftest'] = r
        pid += 111
        for mode, period in (('native1', 10), ('xlate', 40), ('fp', 55)):
            r = xl.Run('xlate_bench', mode, pid, status=0)
            if mode != 'native1':
                proof(r, fp=mode == 'fp')
            r.bench = (1000, 1000+99999*period, 100000)
            runs['xlate_bench', mode] = r
            pid += 111
    return runs


def evidence(runs=None, *, native_only=False, reverse=False):
    runs = authored(native_only=native_only) if runs is None else runs
    output = [f'xl-v3={int(not native_only)}', 'xl-waited=1', 'xl-dtrace-rc=0', 'xl-cleanup-rc=0']
    for image in {name for name, mode in runs if name.startswith('xlate_sig_async')}:
        output += [f'XL-M3-SYMBOL {image} m3_spin_{c} {(0x200 if image.endswith('_public') else 0x400200) + i * 16}'
                   for i, c in enumerate('abcdef')]
    rows = ['XL-READY']
    for (name, mode), r in runs.items():
        output += [f'XL-PID {name} {mode} {r.pid}', f'XL-OUT-BEGIN {name} {mode}',
                   r.stdout.hex(' '), f'XL-OUT-END {name} {mode}', f'XL-STATUS {name} {mode} {r.status}']
        for point, value in r.rss.items():
            output.append(f'XL-RSS {name} {mode} {r.pid} {point} {value}')
        for tid, stamp, kind, fields in r.events:
            rows.append(f'{r.pid} {tid} {stamp} {kind} ' + ' '.join(map(str, fields)))
        for func, count in r.native.items():
            rows.append(f'{r.pid} native {func} {count}')
        if r.bench:
            rows.append(f'{r.pid} bench ' + ' '.join(map(str, r.bench)))
    if reverse:
        rows.reverse()
    return '\n'.join([*output, 'XL-TRACE-BEGIN', *rows, 'XL-TRACE-END', ''])


class XlateTrace(unittest.TestCase):
    def test_focused_raw_sessions_keep_setup_and_require_selected_evidence(self):
        setup = xl.XLATE.split('for xl_fixture in ', 1)[0]
        finish = xl.XLATE.rsplit('\nsleep 1\n', 1)[1]
        for image in ('xlate_min', 'xlate_regs'):
            script = xl.raw_command([image], selftest=image == 'xlate_min', bench=False)
            self.assertTrue(script.startswith(setup))
            self.assertTrue(script.endswith(finish))
            subprocess.run(['sh', '-n'], input=script, text=True, check=True)
            runs = {key: value for key, value in authored().items() if key[0] == image}
            out = evidence(runs)
            for check in (image, 'calibration', 'census'):
                self.assertTrue(xl.verdict(out, check=check, fixtures=[image])[0], check)
            del runs[image, 'native2']
            self.assertFalse(xl.verdict(evidence(runs), check='calibration', fixtures=[image])[0])
        self.assertEqual(xl.raw_command(), xl.XLATE)

    def reject(self, runs, reason, check='all'):
        ok, why = xl.verdict(evidence(runs), check=check)
        self.assertFalse(ok, why)
        self.assertIn(reason, why)

    def test_passing_set_and_all_selectors(self):
        for reverse in (False, True):
            out = evidence(reverse=reverse)
            for check in ('all', 'calibration', 'selftest', 'census', 'bench', *xl.FIXTURES):
                ok, why = xl.verdict(out, check=check)
                self.assertTrue(ok, (check, why))

    def test_int_gate_fault_rip_and_post_instruction_traps_are_exact(self):
        for name in ('int41', 'int44', 'int1cd', 'int3', 'int3cd', 'int4'):
            image = 'xlate_trap_' + name
            rs = authored()
            n, t = rs[image, 'native1'], rs[image, 'xlate']
            expected = signal_record(image)[3]
            self.assertEqual(xl._expected_traps(xl.FIXTURES[image], n, t)[0][2], expected)
            for delta in (-2, 2):
                bad = deepcopy(t)
                bad.events = [(tid, stamp, event,
                               (f[0], f[1], f[2]+delta, f[3]) if event == 'xi trap' else f)
                              for tid, stamp, event, f in bad.events]
                with self.assertRaisesRegex(ValueError, 'XI trap RIP mismatch'):
                    xl._expected_traps(xl.FIXTURES[image], n, bad)

    def test_fixture_oracle_accepts_raw_rdx_entry_extension(self):
        rs = authored()
        for r in rs.values():
            r.events = [(t, s, e, (*f, f[3]) if e == 'entry' else f)
                        for t, s, e, f in r.events]
        ok, detail = xl.verdict(evidence(rs))
        self.assertTrue(ok, detail)

    def test_thread_kind_removes_only_successful_terminal_exit_returns(self):
        names = ('xlate_thr', 'xlate_thr_last')
        for name in names:
            rs = {(name, m): fixture_run(name, m, 10001+i*111)
                  for i, m in enumerate(('native1', 'native2', 'xlate'))}
            self.assertTrue(xl.verdict(evidence(rs), check=name)[0])
            r = rs[name, 'xlate']
            exit_return = next(row for row in r.events if row[2] == 'return' and row[3][0] == 'thr_exit')
            for fields in (('thr_exit', 1, 0, 0), ('thr_exit', 0, 0, 14)):
                bad = deepcopy(rs)
                bad[name, 'xlate'].events = [(*row[:3], fields) if row == exit_return else row
                                             for row in r.events]
                self.reject(bad, 'thr_exit return evidence', name)
            bad = deepcopy(rs)
            bad[name, 'xlate'].events.remove(exit_return)
            self.reject(bad, 'missing translated thr_exit return evidence', name)
            bad = deepcopy(rs)
            bad[name, 'xlate'].events.append((exit_return[0], 100000, 'return', exit_return[3]))
            self.reject(bad, 'return evidence', name)
        # A last guest's return must be kept, since it resumes guest code.
        rs = {(name, m): fixture_run('xlate_thr_last', m, 10001+i*111)
              for i, m in enumerate(('native1', 'native2', 'xlate'))}
        r = rs[name, 'xlate']
        child = next(t for t, _, f in r.rows('entry') if f[0] == '_exit')
        r.events = [row for row in r.events if not
                    (row[0] == child and row[2] == 'return' and row[3][0] == 'thr_exit')]
        self.reject(rs, 'return evidence', name)

    def test_child_snap_tid_tls_and_sentinel_are_independent_oracles(self):
        name = 'xlate_thr'
        baseline = {(name, m): fixture_run(name, m, 10001+i*111)
                    for i, m in enumerate(('native1', 'native2', 'xlate'))}
        for word in (0, 1, 4, 5, 7, 11, 16, 18, 19):
            rs = deepcopy(baseline)
            for r in rs.values():
                blob = bytearray(r.stdout)
                struct.pack_into('<Q', blob, word*8, 999)
                r.stdout = bytes(blob)
            self.reject(rs, 'register/TLS/sentinel evidence mismatch', name)
        rs = deepcopy(baseline)
        for r in rs.values():
            r.stdout = r.stdout[:1280] + r.stdout[1288:1296] + r.stdout[1280:1288] + r.stdout[1296:]
        self.reject(rs, 'child TID evidence mismatch', name)

    def test_churn_counts_and_rss_are_per_run_and_threshold_is_strict(self):
        name = 'xlate_thr_churn'
        baseline = {(name, m): fixture_run(name, m, 10001+i*111)
                    for i, m in enumerate(('native1', 'native2', 'xlate'))}
        for samples in ({}, {1:10000, 3:10001}, {1:10000,2:10500,3:11024}):
            rs = deepcopy(baseline)
            rs[name, 'xlate'].rss = samples
            self.reject(rs, 'RSS', name)
        rs = deepcopy(baseline)
        rs[name, 'xlate'].rss[3] = rs[name, 'xlate'].rss[1] + 1023
        self.assertTrue(xl.verdict(evidence(rs), check=name)[0])
        out = evidence(baseline)
        pid = baseline[name, 'xlate'].pid
        out = out.replace(f'XL-RSS {name} xlate {pid} 1', f'XL-RSS {name} xlate {pid+1} 1')
        ok, why = xl.verdict(out, check=name)
        self.assertFalse(ok)
        self.assertIn('RSS evidence', why)
        rs = deepcopy(baseline)
        for r in rs.values():
            t, s, f = r.rows('entry')[0]
            r.events = [row for row in r.events if row[1] != s]
        self.reject(rs, 'thr_new evidence', name)

    def test_calibration_stops_fixture_comparison(self):
        rs = authored()
        rs['xlate_min', 'native2'].stdout += b'changed'
        rs['xlate_min', 'xlate'].events = []
        self.reject(rs, 'calibration: fixture not deterministic', 'xlate_min')

    def test_tid_and_pid_normalisation_in_trace_and_stdout(self):
        rs = authored()
        # The real sigcatch stream includes its own thread ID as an argument.
        self.assertTrue(xl.verdict(evidence(rs), check='xlate_sigcatch')[0])
        # Exercise binary identity normalization without replacing the fixture's
        # required native register evidence with arbitrary records.
        n, t = rs['xlate_regs', 'native1'], rs['xlate_regs', 'xlate']
        for r in (n, t):
            data = bytearray(r.stdout)
            struct.pack_into('<2Q', data, 20, r.pid, r.pid + 10000)
            r.stdout = bytes(data)
        self.assertEqual(xl._signature(n), xl._signature(t))
        call(t, 'unknown', (t.pid+10001, 0, 0, 0, 0, 0))
        self.assertNotEqual(xl._signature(n), xl._signature(t))

    def test_rcx_and_df_explain_record_and_register(self):
        for slot, label in ((1, 'RCX'), (17, 'DF')):
            rs = authored()
            r = rs['xlate_regs', 'xlate']
            data = bytearray(r.stdout)
            struct.pack_into('<Q', data, 20+144+slot*8, 0x12345678)
            r.stdout = bytes(data)
            self.reject(rs, f'after write ok: {label} native', 'xlate_regs')

    def test_refused_kind_matches_exact_tuple_and_missing_refusal(self):
        for change in ('missing', 'reason', 'error', 'order'):
            rs = authored()
            r = rs['xlate_va', 'xlate']
            ix = next(i for i, row in enumerate(r.events) if row[2] == 'xi refused')
            tid, stamp, event, fields = r.events[ix]
            if change == 'missing':
                r.events.pop(ix)
            elif change == 'order':
                r.events[ix] = tid, stamp, event, (xl.GUEST, 73, 12, 7)
            else:
                r.events[ix] = tid, stamp, event, (*fields[:2], 22, 7) if change == 'error' else (*fields[:3], 8)
            self.reject(rs, 'refused exact match', 'xlate_va')

    def test_refused_kind_rejects_unlisted_trace_deviation(self):
        rs = authored()
        call(rs['xlate_va', 'xlate'], 'write')
        self.reject(rs, 'record count', 'xlate_va')

    def test_refused_hint_stdout_must_match_trace_and_be_below_maxuser(self):
        for addr in (xl.XI_AMD64_BAND_HI + 0x4000, 1 << 47):
            rs = authored()
            rs['xlate_va', 'xlate'].stdout = struct.pack('<Q', addr)
            self.reject(rs, 'hint', 'xlate_va')

    def test_refused_kind_requires_entries_even_when_returns_match(self):
        rs = authored()
        for mode in ('native1', 'native2', 'xlate'):
            r = rs['xlate_va', mode]
            r.events = [row for row in r.events if row[2:] !=
                        ('entry', ('orbis_munmap', xl.XI_AMD64_HOLE_LO, 0x4000, 0, 0, 0, 0))]
        self.reject(rs, 'missing or reordered', 'xlate_va')

    def test_delivered_handler_requires_full_native_stream_and_rejects_containment(self):
        for name in ('xlate_sigcatch', 'xlate_trapcatch'):
            rs = authored()
            self.assertTrue(xl.verdict(evidence(rs), check=name)[0])
            call(rs[name, 'xlate'], 'write')
            self.reject(rs, 'missing or reordered syscall', name)
            rs = authored()
            add(rs[name, 'xlate'], 'xi contained', (xl.FIXTURES[name].signal, 1, PC))
            self.reject(rs, 'contained exact match', name)
            rs = authored()
            rs[name, 'xlate'].status = 128 + xl.FIXTURES[name].signal
            self.assertFalse(xl.verdict(evidence(rs), check=name)[0])

    def test_fatal_runs_without_stats_require_exact_signal(self):
        for name, fixture in xl.FIXTURES.items():
            if not fixture.signal or fixture.kind == "delivered":
                continue
            with self.subTest(fixture=name):
                rs = authored()
                r = rs[name, 'xlate']
                self.assertFalse(xl._reports(r, 7))
                self.assertTrue(xl.verdict(evidence(rs), check=name)[0])
                for status in (0, 70, 124, r.status + 1):
                    changed = deepcopy(rs)
                    changed[name, 'xlate'].status = status
                    self.assertFalse(xl.verdict(evidence(changed), check=name)[0])

    def test_lift_failure_reports_instruction_instead_of_missing_stats(self):
        rs = authored()
        r = rs['xlate_regs', 'xlate']
        r.stdout, r.status = b'', 70
        r.events = [row for row in r.events if row[2] in ('mmap', 'xi register-process')
                    or row[2] == 'xi report' and row[3][0] == 5]
        # MEASURED: slice2-v1d/results.log, PID 1150. Our own STC opcode.
        add(r, 'xi report', (4, 0x4001d8, 0xf9, 1 << 56))
        add(r, 'xi report', (1, 3, 0x4001d8, 0x4001d8))
        self.reject(rs, 'LIFT/UNKNOWN_INSN at 0x4001d8', 'xlate_regs')

    def test_abandoned_loop_orphan_fails_only_its_fixture(self):
        rs = authored()
        names = list(xl.FIXTURES)
        for key in list(rs):
            if key[0] in names[names.index('xlate_sigcatch') + 1:]:
                del rs[key]
        r = rs['xlate_sigcatch', 'xlate']
        out = evidence(rs)
        out = re.sub(r'^XL-PID xlate_sigcatch xlate .*?^XL-STATUS xlate_sigcatch xlate \d+$',
                     'User defined signal 2', out, flags=re.M | re.S)
        ok, why = xl.verdict(out, check='xlate_sigcatch')
        self.assertFalse(ok)
        self.assertIn(f'xlate_sigcatch xlate: missing XL-PID; orphan trace pid {r.pid}', why)
        for check in ('xlate_min', 'xlate_regs', 'xlate_va', 'calibration', 'selftest', 'census', 'bench'):
            ok, why = xl.verdict(out, check=check)
            if check == 'calibration':
                self.assertFalse(ok)
                self.assertIn('xlate_trapcatch: missing native calibration run', why)
            else:
                self.assertTrue(ok, (check, why))
        self.assertFalse(xl.verdict(out)[0])
        ok, why = xl.verdict(out, check='xlate_trapcatch')
        self.assertFalse(ok)
        self.assertIn('xlate_trapcatch: missing native calibration run', why)

    def test_missing_pid_marker_or_stale_pid_is_local_and_named(self):
        rs = authored()
        for name, mode in (('xlate_sigcatch', 'xlate'), ('xlate_va', 'native2'),
                           ('xlate_min', 'selftest'), ('xlate_bench', 'fp')):
            for stale in (False, True):
                with self.subTest(name=name, mode=mode, stale=stale):
                    r = rs[name, mode]
                    marker = f'XL-PID {name} {mode} {r.pid}'
                    out = evidence(rs).replace(marker, marker + '99' if stale else '')
                    check = 'selftest' if mode == 'selftest' else 'bench' if name == 'xlate_bench' else name
                    ok, why = xl.verdict(out, check=check)
                    self.assertFalse(ok)
                    self.assertIn(f'{name} {mode}:', why)
                    self.assertIn(f'orphan trace pid {r.pid}', why)
                    for other in ('xlate_fd', 'xlate_sig', 'census'):
                        self.assertTrue(xl.verdict(out, check=other)[0], other)

    def test_ambiguous_or_extra_orphan_is_not_assigned_to_a_healthy_fixture(self):
        rs = authored()
        out = evidence(rs)
        for name in ('xlate_sigcatch', 'xlate_trapcatch'):
            r = rs[name, 'xlate']
            out = out.replace(f'XL-PID {name} xlate {r.pid}', '')
        ok, why = xl.verdict(out)
        self.assertFalse(ok)
        self.assertIn('missing XL-PID', why)
        for check in ('xlate_fd', 'xlate_min', 'selftest', 'bench', 'census'):
            self.assertTrue(xl.verdict(out, check=check)[0], check)
        out = evidence(rs).replace('XL-TRACE-END', '999999 1 1 exit 2\nXL-TRACE-END')
        ok, why = xl.verdict(out)
        self.assertFalse(ok)
        self.assertIn('orphan trace pid 999999: cannot attribute', why)
        self.assertTrue(xl.verdict(out, check='xlate_min')[0])

    def test_native_run_with_all_markers_lost_is_named(self):
        r = authored()['xlate_va', 'native2']
        out = re.sub(r'^XL-PID xlate_va native2 .*?^XL-STATUS xlate_va native2 \d+$',
                     '', evidence(), flags=re.M | re.S)
        ok, why = xl.verdict(out, check='xlate_va')
        self.assertFalse(ok)
        self.assertIn(f'xlate_va native2: missing XL-PID; orphan trace pid {r.pid}', why)
        self.assertTrue(xl.verdict(out, check='xlate_min')[0])

    def test_orphan_with_only_exit_evidence_does_not_imply_native_mode(self):
        rs = authored()
        r = rs['xlate_regs', 'xlate']
        r.events, r.native = [], {}
        add(r, 'exit', (1,))
        out = evidence(rs).replace(f'XL-PID xlate_regs xlate {r.pid}', '')
        ok, why = xl.verdict(out, check='xlate_regs')
        self.assertFalse(ok)
        self.assertIn(f'xlate_regs xlate: missing XL-PID; orphan trace pid {r.pid}', why)
        self.assertTrue(xl.verdict(out, check='xlate_va')[0])

    def test_missing_output_status_and_malformed_trace_are_local(self):
        out = evidence()
        pid = authored()['xlate_sigcatch', 'xlate'].pid
        for bad in (out.replace('XL-OUT-END xlate_sigcatch xlate', '', 1),
                    re.sub(r'^XL-STATUS xlate_sigcatch xlate \d+$', '', out, flags=re.M),
                    out.replace('XL-TRACE-END', f'{pid} broken\nXL-TRACE-END')):
            ok, why = xl.verdict(bad, check='xlate_sigcatch')
            self.assertFalse(ok)
            self.assertIn('xlate_sigcatch xlate:', why)
            for check in ('xlate_min', 'calibration', 'selftest', 'bench', 'census'):
                self.assertTrue(xl.verdict(bad, check=check)[0], check)

    def test_delivered_stream_cannot_omit_the_trigger_in_all_runs(self):
        rs = authored()
        for mode in ('native1', 'native2', 'xlate'):
            r = rs['xlate_sigcatch', mode]
            r.events = [row for row in r.events if not (row[2] in ('entry', 'return')
                                                       and row[3][0] == 'orbis_thr_kill')]
        self.reject(rs, 'missing or reordered', 'xlate_sigcatch')

    def test_trap_record_mismatch_and_missing_record(self):
        for change in ('code', 'trapno', 'address', 'missing'):
            rs = authored()
            r = rs['xlate_trap_ud2', 'xlate']
            ix = next(i for i, row in enumerate(r.events) if row[2] == 'signal')
            tid, stamp, event, fields = r.events[ix]
            if change == 'missing':
                r.events.pop(ix)
            else:
                fields = list(fields)
                fields[{'code': 1, 'trapno': 2, 'address': 3}[change]] += 1
                r.events[ix] = tid, stamp, event, tuple(fields)
            self.reject(rs, 'trap', 'xlate_trap_ud2')

    def test_noncanonical_data_uses_exc_with_native_gp_and_ss_signals(self):
        for name, vector, signal, old_trap in (
                ('xlate_trap_noncanon', 13, (10, 3, 9, 0x400126), (4, 0)),
                ('xlate_trap_ss', 12, (10, 2, 27, 0x400126), (1, 13))):
            with self.subTest(fixture=name):
                self.assertEqual(xl.FIXTURES[name].trap, (1, vector))
                self.assertEqual(xl.NATIVE_SIGNALS[name], signal)
                rs = authored()
                self.assertTrue(xl.verdict(evidence(rs), check=name)[0])
                r = rs[name, 'xlate']
                ix = next(i for i, row in enumerate(r.events) if row[2] == 'xi trap')
                tid, stamp, kind, fields = r.events[ix]
                r.events[ix] = tid, stamp, kind, (*old_trap, fields[2], fields[3])
                self.reject(rs, 'form/detail/signal', name)

    def test_ss_hardware_and_tcg_native_results_calibrate_and_compare(self):
        for signal in ((10, 2, 27, 0x400126), (10, 3, 9, 0x400126)):
            rs = authored()
            for mode in ('native1', 'native2'):
                r = rs['xlate_trap_ss', mode]
                r.events = [(t, s, e, signal if e == 'signal' else f) for t, s, e, f in r.events]
            for check in ('calibration', 'xlate_trap_ss'):
                with self.subTest(signal=signal, check=check):
                    ok, why = xl.verdict(evidence(rs), check=check)
                    self.assertTrue(ok, why)
                    if check == 'xlate_trap_ss':
                        if signal[1] == 3:
                            self.assertIn('QEMU TCG noncanonical SS divergence', why)
                            self.assertIn('QEMU 11.1.2 target/i386/tcg/system/excp_helper.c:588-597', why)
                        else:
                            self.assertEqual(why, 'calibrated stdout, status, Orbis and trap records equal')

    def test_ss_unlisted_native_results_fail_calibration_and_comparison(self):
        for signal in ((10, 2, 27, 0x400127), (10, 3, 27, 0x400126)):
            rs = authored()
            for mode in ('native1', 'native2'):
                r = rs['xlate_trap_ss', mode]
                r.events = [(t, s, e, signal if e == 'signal' else f) for t, s, e, f in r.events]
            for check in ('calibration', 'xlate_trap_ss'):
                with self.subTest(signal=signal, check=check):
                    self.reject(rs, 'native trap signum mismatch', check)

    def test_ss_mixed_hardware_and_tcg_native_results_are_not_deterministic(self):
        rs = authored()
        r = rs['xlate_trap_ss', 'native2']
        r.events = [(t, s, e, (10, 3, 9, 0x400126) if e == 'signal' else f)
                    for t, s, e, f in r.events]
        for check in ('calibration', 'xlate_trap_ss'):
            with self.subTest(check=check):
                self.reject(rs, 'calibration: fixture not deterministic', check)

    def test_ss_translated_signal_and_xi_trap_remain_exact_for_both_native_results(self):
        for signal in ((10, 2, 27, 0x400126), (10, 3, 9, 0x400126)):
            rs = {('xlate_trap_ss', mode): fixture_run('xlate_trap_ss', mode, 10001+i*111)
                  for i, mode in enumerate(('native1', 'native2', 'xlate'))}
            for mode in ('native1', 'native2'):
                r = rs['xlate_trap_ss', mode]
                r.events = [(t, s, e, signal if e == 'signal' else f) for t, s, e, f in r.events]
            for event in ('signal', 'xi trap'):
                for change in (0, 1, 2, 3, 'missing', 'extra'):
                    with self.subTest(native=signal, event=event, change=change):
                        bad = deepcopy(rs)
                        r = bad['xlate_trap_ss', 'xlate']
                        i = next(i for i, row in enumerate(r.events) if row[2] == event)
                        t, s, e, f = r.events[i]
                        if change == 'missing':
                            r.events.pop(i)
                        elif change == 'extra':
                            add(r, e, f)
                        else:
                            fields = list(f)
                            fields[change] += 1
                            r.events[i] = t, s, e, tuple(fields)
                        self.reject(bad, 'XI trap' if event == 'xi trap' else 'signal' if signal[1] == 3
                                    else 'trap', 'xlate_trap_ss')

    def test_ss_tcg_divergence_still_compares_stdout_status_and_orbis_records(self):
        rs = {('xlate_trap_ss', mode): fixture_run('xlate_trap_ss', mode, 10001+i*111)
              for i, mode in enumerate(('native1', 'native2', 'xlate'))}
        for mode in ('native1', 'native2'):
            r = rs['xlate_trap_ss', mode]
            r.events = [(t, s, e, (10, 3, 9, 0x400126) if e == 'signal' else f)
                        for t, s, e, f in r.events]
        for change in ('stdout', 'status', 'syscall'):
            with self.subTest(change=change):
                bad = deepcopy(rs)
                r = bad['xlate_trap_ss', 'xlate']
                if change == 'stdout':
                    r.stdout += b'extra'
                elif change == 'status':
                    r.status += 1
                else:
                    call(r, 'sched_yield')
                self.reject(bad, 'death signal' if change == 'status' else 'records differ', 'xlate_trap_ss')

    def test_pgflt_fixtures_equal_and_access_kind_exact(self):
        for name in ('xlate_fault_null', 'xlate_fault_jnull', 'xlate_fault_kern',
                     'xlate_band_exec', 'xlate_hole_exec'):
            rs = authored()
            self.assertTrue(xl.verdict(evidence(rs), check=name)[0])
            r = rs[name, 'xlate']
            ix = next(i for i, row in enumerate(r.events) if row[2] == 'xi trap')
            tid, stamp, kind, fields = r.events[ix]
            r.events[ix] = tid, stamp, kind, (5, 2, fields[2], fields[3])
            self.reject(rs, 'form/detail/signal', name)
            r.events[ix] = tid, stamp, kind, (5, fields[1], fields[2] + 1, fields[3])
            self.reject(rs, 'XI trap RIP', name)

    def test_trap_forms_and_rip_conventions_are_exact(self):
        for name, f in xl.FIXTURES.items():
            if not f.trap or f.trap[0] == 5:
                continue  # PGFLT reports the fault address, not RIP, in trapsignal.
            rs = authored()
            r = rs[name, 'xlate']
            i = next(i for i, row in enumerate(r.events) if row[2] == 'xi trap')
            tid, stamp, kind, fields = r.events[i]
            for slot in range(4):
                with self.subTest(fixture=name, field=slot):
                    changed = list(fields)
                    changed[slot] += 7
                    r.events[i] = tid, stamp, kind, tuple(changed)
                    self.reject(rs, 'XI trap', name)
        rs = authored()
        r = rs['xlate_trap_int3cd', 'xlate']
        i = next(i for i, row in enumerate(r.events) if row[2] == 'xi trap')
        tid, stamp, kind, fields = r.events[i]
        r.events[i] = tid, stamp, kind, (1, 3, fields[2], 5)
        self.assertTrue(xl.verdict(evidence(rs), check=r.fixture)[0])

    def test_fetch_denials_are_exact_differentials_and_reject_missing_evidence(self):
        baseline = authored()
        for name in ('xlate_fault_nx', 'xlate_fault_xu', 'xlate_fetch_read', 'xlate_fetch_unmapped'):
            ok, why = xl.verdict(evidence(baseline), check=name)
            self.assertTrue(ok, why)
            for kind in ('signal', 'xi trap'):
                changed = deepcopy(baseline)
                r = changed[name, 'xlate']
                r.events = [row for row in r.events if row[2] != kind]
                self.assertFalse(xl.verdict(evidence(changed), check=name)[0])
            changed = deepcopy(baseline)
            changed[name, 'xlate'].status = 132 # old NX -> UD2 advisory behavior
            self.assertFalse(xl.verdict(evidence(changed), check=name)[0])

    def test_stack_equal_at_lowered_and_full_span_requires_stats(self):
        self.assertEqual(xl.FIXTURES['xlate_stack'], xl.Fixture())
        for span in (ORACLE_SPAN, 1 << 47):
            with self.subTest(span=span):
                rs = authored(span=span)
                ok, why = xl.verdict(evidence(rs), check='xlate_stack')
                self.assertTrue(ok, why)
                self.assertIn('records equal', why)
                r = rs['xlate_stack', 'xlate']
                r.events = [row for row in r.events if not (row[2] == 'xi report' and row[3][0] == 7)]
                self.reject(rs, 'one STATS', 'xlate_stack')
        rs = authored()
        r = rs['xlate_stack', 'xlate']
        r.events = [row for row in r.events if row[2] not in ('entry', 'return')]
        add(r, 'xi refused', (xl.CTL, 3, 22, 14))
        add(r, 'xi report', (1, 2, 0x4000e8, xl.STACK_HI-8))
        r.status = 70
        self.reject(rs, 'unexpected report', 'xlate_stack')

    def test_high_address_is_a_host_fault_without_xi_trap(self):
        self.assertEqual(xl.FIXTURES['xlate_fault_high'], xl.Fixture('equal', 11, ()))
        self.assertNotIn('xlate_fault_high', xl.PGFLT_RIPS)
        for span in (ORACLE_SPAN, 1 << 47):
            rs = authored(span=span)
            r = rs['xlate_fault_high', 'xlate']
            self.assertFalse(r.rows('xi trap'))
            ok, why = xl.verdict(evidence(rs), check=r.fixture)
            self.assertTrue(ok, why)
            add(r, 'xi trap', (5, 1, 0x4000f2, 11))
            self.reject(rs, 'trap exact match', r.fixture)

    def test_new_rungs_require_complete_output_and_compare_cpu_state(self):
        for name in ('xlate_auxv', 'xlate_cpuid', 'xlate_sreg', 'xlate_flags', 'xlate_rdtsc', 'xlate_mxcsr'):
            with self.subTest(fixture=name):
                rs = authored()
                rs[name, 'xlate'].stdout = bytes(len(rs[name, 'xlate'].stdout))
                self.reject(rs, 'records differ', name)
                rs = authored()
                for mode in ('native1', 'native2', 'xlate'):
                    rs[name, mode].stdout = rs[name, mode].stdout[:-1]
                self.reject(rs, 'incomplete native stdout', name)

    def test_new_rung_native_results_have_independent_checks(self):
        for name, offset, value, reason in (
                ('xlate_auxv', 0, 0, 'argc/argv'),
                ('xlate_auxv', 8+len(b'./xlate_auxv\0')+8, 4096, 'auxv result'),
                ('xlate_auxv', len(b''.join(rung_output('xlate_auxv')[0]))-24, 0, 'stack result'),
                ('xlate_auxv', len(b''.join(rung_output('xlate_auxv')[0]))-8, 0, 'stack result'),
                ('xlate_cpuid', 20, 0xff123456, 'APIC ID'),
                ('xlate_sreg', 0, 0, 'user CS/SS'),
                ('xlate_flags', 40, 0x46, 'flags/IRET'),
                ('xlate_flags', 64, 0, 'flags/IRET'),
                ('xlate_flags', 72, 0, 'flags/IRET'),
                ('xlate_flags', 80, 0x246, 'flags/IRET'),
                ('xlate_flags', 80, 0x200cd7, 'flags/IRET'),  # IF cannot be cleared.
                ('xlate_rdtsc', 0, 0, 'clock/random'),
                ('xlate_rdtsc', 8, 0, 'clock/random')):
            rs = authored()
            for mode in ('native1', 'native2', 'xlate'):
                r = rs[name, mode]
                data = bytearray(r.stdout)
                # CPUID is a packed u32 snapshot; all other mutations fit u64.
                struct.pack_into('<I' if name == 'xlate_cpuid' else '<Q', data, offset, value)
                r.stdout = bytes(data)
            self.reject(rs, reason, name)
        rs = authored()
        for mode in ('native1', 'native2', 'xlate'):
            rs['xlate_rdtsc', mode].stdout = struct.pack('<8Q', 1, 1, 2, 0, 1, 1, 1, 1)
        self.assertTrue(xl.verdict(evidence(rs), check='xlate_rdtsc')[0])

    def test_mxcsr_requires_every_control_result_and_preserved_sticky_bit(self):
        for offset in range(0, 36, 4):
            rs = authored()
            for mode in ('native1', 'native2', 'xlate'):
                data = bytearray(rs['xlate_mxcsr', mode].stdout)
                data[offset] ^= 1
                rs['xlate_mxcsr', mode].stdout = bytes(data)
            self.reject(rs, 'MXCSR/result mismatch', 'xlate_mxcsr')
        rs = authored()
        data = bytearray(rs['xlate_mxcsr', 'xlate'].stdout)
        data[16] ^= 0x20
        rs['xlate_mxcsr', 'xlate'].stdout = bytes(data)
        self.reject(rs, 'records differ', 'xlate_mxcsr')

    def test_random_retry_results_compare_exactly(self):
        # Transient failures before success are intentionally unobservable.
        # Both success and CPUID's no-RDRAND path still compare exactly.
        for success1, success2 in ((1, 1), (2, 0)):
            with self.subTest(success1=success1, success2=success2):
                rs = authored()
                for mode in ('native1', 'native2', 'xlate'):
                    rs['xlate_rdtsc', mode].stdout = struct.pack('<8Q', 1, 1, success1, success2, 1, 1, 1, 1)
                self.assertTrue(xl.verdict(evidence(rs), check='xlate_rdtsc')[0])
                rs['xlate_rdtsc', 'xlate'].stdout = struct.pack('<8Q', 1, 1, int(success1 != 1), success2, 1, 1, 1, 1)
                self.reject(rs, 'records differ', 'xlate_rdtsc')
                rs['xlate_rdtsc', 'native2'].stdout = rs['xlate_rdtsc', 'xlate'].stdout
                self.reject(rs, 'fixture not deterministic', 'xlate_rdtsc')

    def test_random_retry_exhaustion_is_inconclusive_before_comparison(self):
        for native_only in (False, True):
            modes = ('native1', 'native2') if native_only else ('native1', 'native2', 'xlate')
            for mode in modes:
                with self.subTest(native_only=native_only, mode=mode):
                    rs = authored(native_only=native_only)
                    r = rs['xlate_rdtsc', mode]
                    r.stdout, r.status = b'', xl.RDRAND_EXHAUSTED
                    r.events = [row for row in r.events if row[2] not in ('entry', 'return')]
                    call(r, '_exit', (xl.RDRAND_EXHAUSTED, 0, 0, 0, 0, 0), returns=False)
                    out = evidence(rs, native_only=native_only)
                    checks = ['all', 'xlate_rdtsc']
                    if mode != 'xlate':
                        checks.append('calibration')
                    for check in checks:
                        ok, why = xl.verdict(out, check=check)
                        self.assertFalse(ok)
                        self.assertEqual(why, f'xlate_rdtsc {mode}: inconclusive: '
                                         'RDRAND exhausted 10 retries')

    def test_excluded_fetches_require_k_signal_instead_of_accessible_exit(self):
        for name in ('xlate_band_exec', 'xlate_hole_exec'):
            rs = authored()
            r = rs[name, 'xlate']
            self.assertEqual(r.rows('xi trap')[0][2], (5, 4, xl.PGFLT_RIPS[name], 11))
            r.events = [row for row in r.events if row[2] not in ('signal', 'xi trap')]
            add(r, 'xi refused', (xl.CTL, 3, 22, 14))
            add(r, 'xi report', (1, 2, xl.PGFLT_RIPS[name], xl.PGFLT_RIPS[name]))
            r.status = 70
            self.reject(rs, 'expected one XI trap', name)

    def test_census_and_native_runs_have_no_native_calls(self):
        rs = authored()
        rs['xlate_min', 'xlate'].native['unreviewed'] = 1
        self.reject(rs, 'unlisted native call', 'census')
        rs = authored()
        rs['xlate_min', 'native1'].native['mmap'] = 1
        self.reject(rs, 'native run has XI/native census', 'calibration')

    def test_missing_census_unknown_virtual_and_native_xi_are_rejected(self):
        rs = authored()
        rs['xlate_min', 'xlate'].native.clear()
        self.reject(rs, 'missing translator native census', 'census')
        rs = authored()
        add(rs['xlate_min', 'xlate'], 'xi virtual', (999,))
        self.reject(rs, 'unknown virtual native call', 'census')
        for kind, fields in (('xi trap', (1, 6, PC, 4)), ('mmap', (xl.XI_AMD64_BAND_LO, 0))):
            rs = authored()
            add(rs['xlate_min', 'native1'], kind, fields)
            self.reject(rs, 'native run has XI/native census', 'calibration')

    def test_code_memory_provider_probe_is_exact_and_once_per_process(self):
        r = xl.Run('xlate_min', 'xlate', 400)
        xl._parse_trace_line(r, '400 10400 3 xi refused 0x0 571 1 9')
        self.assertEqual((r.rows('xi refused'), len(r.rows('xi code-memory-probe'))), ([], 1))
        with self.assertRaisesRegex(ValueError, 'repeated code-memory provider probe'):
            xl._parse_trace_line(r, '400 10400 4 xi refused 0x0 571 1 9')
        for other in ('0x0 571 1 8', '0x0 499 1 9', '0x1 571 1 9', '0x0 571 22 9'):
            r = xl.Run('xlate_min', 'xlate', 400)
            xl._parse_trace_line(r, f'400 10400 3 xi refused {other}')
            self.assertEqual(len(r.rows('xi refused')), 1, other)
        rs = authored()
        add(rs['xlate_min', 'xlate'], 'xi refused', xl.CODE_MEMORY_PROBE)
        for check in ('xlate_min', 'census'):
            ok, why = xl.verdict(evidence(rs), check=check)
            self.assertTrue(ok, (check, why))
        add(rs['xlate_min', 'xlate'], 'xi refused', (0, 499, 1, 9))
        self.reject(rs, 'refused exact match', 'xlate_min')
        rs = authored()
        add(rs['xlate_min', 'native1'], 'xi refused', xl.CODE_MEMORY_PROBE)
        self.reject(rs, 'native run has XI/native census', 'calibration')

    def test_band_full_overrides_only_the_same_tid_preceding_mmap(self):
        rs = authored()
        r = rs['xlate_min', 'xlate']
        r.native['mmap'] += 1
        add(r, 'mmap', (0x900000000, 0))
        self.reject(rs, 'mmap success outside', 'census')
        add(r, 'xi refused', (0, 477, 12, 12))
        self.assertTrue(xl.verdict(evidence(rs), check='census')[0])
        # Still an unexpected refusal for the fixture's full differential.
        self.reject(rs, 'refused exact match', 'xlate_min')
        tid, stamp, kind, fields = r.events[-1]
        r.events[-1] = tid+1, stamp, kind, fields
        self.reject(rs, 'without preceding native mmap', 'census')

    def test_band_full_cannot_hide_two_allocations_or_override_an_error(self):
        for error in (0, 12):
            rs = authored()
            r = rs['xlate_min', 'xlate']
            r.native['mmap'] += 1
            add(r, 'mmap', (0x900000000, error))
            add(r, 'xi refused', (0, 477, 12, 12))
            add(r, 'xi refused', (0, 477, 12, 12))
            self.reject(rs, 'already failed', 'census')
        rs = authored()
        r = rs['xlate_min', 'xlate']
        r.native['mmap'] += 1
        add(r, 'mmap', (0x900000000, 0))
        r.native['mmap'] += 1
        add(r, 'mmap', (0xa00000000, 0))
        add(r, 'xi refused', (0, 477, 12, 12))
        self.reject(rs, 'mmap success outside', 'census')

    def test_sony_placement_in_hole_band_and_dmem_result(self):
        for func in ('orbis_mmap', 'orbis_mmap_dmem'):
            for addr in (xl.XI_AMD64_HOLE_LO, xl.XI_AMD64_BAND_LO):
                rs = authored()
                call(rs['xlate_min', 'xlate'], func, result=addr)
                self.reject(rs, 'Sony placement', 'xlate_min')
        for key, check in ((('xlate_min', 'selftest'), 'selftest'),
                           (('xlate_bench', 'xlate'), 'bench')):
            rs = authored()
            call(rs[key], 'orbis_mmap', result=xl.XI_AMD64_BAND_LO)
            self.reject(rs, 'Sony placement', check)

    def test_init_span_names_aslr_precondition(self):
        rs = authored()
        add(rs['xlate_min', 'xlate'], 'xi report', (2, 5, 0x500000000000, 0))
        self.reject(rs, 'ASLR precondition (F12)', 'xlate_min')

    def test_exactly_one_stats_config_and_registration(self):
        for event, fields in (('xi register-process', (xl.XI_VERSION,)),
                              ('xi report', (5, 1 << 40, PIN, 0)),
                              ('xi report', (7, 1, 3, 0))):
            rs = authored()
            add(rs['xlate_min', 'xlate'], event, fields)
            self.reject(rs, 'exactly one', 'xlate_min')
        rs = authored()
        r = rs['xlate_min', 'xlate']
        r.events = [row for row in r.events if row[2:] != ('xi report', (7, 120000, 3, 0))]
        self.reject(rs, 'one STATS', 'xlate_min')

    def test_missing_and_invalid_proof_fields(self):
        for kind in ('xi register-process', 'xi report'):
            rs = authored()
            r = rs['xlate_min', 'xlate']
            r.events = [row for row in r.events if row[2] != kind]
            self.reject(rs, 'exactly one', 'xlate_min')
        for fields in ((5, 0, PIN, 0), (5, (1 << 47) + 1, PIN, 0),
                       (5, 1 << 40, 0, 0), (5, 1 << 40, PIN, 0), (7, 120000, 3, 1)):
            rs = authored()
            r = rs['xlate_min', 'xlate']
            r.events = [row for row in r.events if not (row[2] == 'xi report' and row[3][0] == fields[0])]
            add(r, 'xi report', fields)
            self.reject(rs, 'CONFIG' if fields[0] == 5 else 'STATS reserved', 'xlate_min')

    def test_normal_memory_and_time_reports_preserve_trace_verdicts(self):
        rs = authored()
        for (_, mode), run in rs.items():
            if mode == 'xlate':
                add(run, 'xi report', (xl.REPORT_MEM, 4, 8192, 1))
                add(run, 'xi report', (xl.REPORT_TIME, 1, 123, 1))
        ok, detail = xl.verdict(evidence(rs))
        self.assertTrue(ok, detail)

    def test_unexpected_reports_refusals_traps_and_containment_fail(self):
        for kind, fields, reason in (
                ('xi report', (3, 123, 0, 0), 'unexpected report'),
                ('xi refused', (xl.GUEST, 4, 22, 7), 'refused exact match'),
                ('xi trap', (1, 6, PC, 4), 'trap exact match'),
                ('xi contained', (4, 5, PC), 'contained exact match')):
            rs = authored()
            add(rs['xlate_min', 'xlate'], kind, fields)
            self.reject(rs, reason, 'xlate_min')

    def test_bench_arithmetic_records_even_negative_overhead(self):
        rs = authored()
        ok, why = xl.verdict(evidence(rs), check='bench')
        self.assertTrue(ok, why)
        for value in ('native=10.000', 'overhead=30.000', 'FP repeat delta=15.000', '120.000/120.000'):
            self.assertIn(value, why)
        rs['xlate_bench', 'xlate'].bench = (0, 99999, 100000)
        self.assertIn('overhead=-9.000', xl.verdict(evidence(rs), check='bench')[1])

    def test_bench_requires_valid_aggregates_output_and_native_proof(self):
        for bench in ((), (100, 99, 100000), (-1, 100, 100000), (0, 100, 99999)):
            rs = authored()
            rs['xlate_bench', 'xlate'].bench = bench
            self.reject(rs, 'bench aggregate', 'bench')
        rs = authored()
        rs['xlate_bench', 'fp'].stdout = b'unexpected'
        self.reject(rs, 'unexpected stdout', 'bench')
        for kind, fields in (('xi virtual', (416,)), ('xi refused', (0, 477, 12, 12)),
                             ('xi trap', (1, 6, PC, 4)), ('mmap', (xl.XI_AMD64_BAND_LO, 0))):
            rs = authored()
            add(rs['xlate_bench', 'native1'], kind, fields)
            self.reject(rs, 'native bench has XI/native census', 'bench')

    def test_captured_v5_bench_timeout_is_empty_stdout_with_partial_aggregates(self):
        v5, runs, errors = xl._parse(BENCH_TIMEOUT_CAPTURE)
        self.assertTrue(v5)
        self.assertEqual(errors, {})
        for mode, status, count in (('native1', 0, 100000),
                                    ('xlate', 124, 71690), ('fp', 124, 70746)):
            r = runs['xlate_bench', mode]
            self.assertEqual((r.status, r.stdout, r.bench[2]), (status, b'', count))
        ok, why = xl.verdict(BENCH_TIMEOUT_CAPTURE, check='bench')
        self.assertFalse(ok)
        self.assertEqual(why, 'bench failed or unexpected stdout')
        # Even a masked timeout cannot turn partial measurement into success.
        for mode in ('xlate', 'fp'):
            completed = authored()
            completed['xlate_bench', mode].bench = runs['xlate_bench', mode].bench
            self.reject(completed, 'invalid bench aggregate', 'bench')

    def test_translated_bench_budget_covers_captured_v5_progress(self):
        _, captured, _ = xl._parse(BENCH_TIMEOUT_CAPTURE)
        # A deterministic host stand-in for the slower leg; extrapolate the
        # captured loop rate and allow one second for the trailing compile proxy.
        required = max((r.bench[1] - r.bench[0]) * 99999 // (r.bench[2] - 1)
                       for r in captured.values()) // 1000000000 + 2
        self.assertGreater(required, 20)
        function = 'xl_manifest=; sysctl() { :; }\n' + re.search(
            r'xl_run\(\) \{.*?\n\}', xl.XLATE, re.S)[0]
        with tempfile.TemporaryDirectory(prefix='s32-bench-budget-') as directory:
            root = Path(directory)
            stub = root / 'timeout'
            stub.write_text('''#!/bin/sh
[ "$1 $2" = '-k 2' ] || exit 1
printf '%s %s %s\\n' "$8" "$9" "$3" >> "$BENCH_BUDGETS"
printf 'XL-PID %s %s %s\\n' "$8" "$9" "$$"
case "$8:$9" in
    xlate_bench:xlate|xlate_bench:fp) [ "$3" -ge "$BENCH_REQUIRED_SECONDS" ] || exit 124 ;;
esac
''')
            stub.chmod(0o755)
            function = function.replace('/tmp/xl-run', shlex.quote(str(root / 'xl-run')))
            calls = (('xlate_min', 'xlate'), ('xlate_bench', 'native1'),
                     ('xlate_bench', 'xlate'), ('xlate_bench', 'fp'))
            script = function + '\n' + '\n'.join(f'xl_run {name} {mode}' for name, mode in calls)
            result = subprocess.run(['sh'], input=script, cwd=root, text=True,
                                    capture_output=True, timeout=10,
                                    env={**os.environ, 'PATH': f'{root}:' + os.environ['PATH'],
                                         'BENCH_BUDGETS': str(root / 'budgets'),
                                         'BENCH_REQUIRED_SECONDS': str(required)})
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((root / 'budgets').read_text().splitlines(),
                             ['xlate_min xlate 20', 'xlate_bench native1 20',
                              'xlate_bench xlate 60', 'xlate_bench fp 60'])
            for name, mode in calls:
                self.assertIn(f'XL-STATUS {name} {mode} 0\n', result.stdout)

    def test_missing_fixture_or_bench_run_fails(self):
        for key in (('xlate_min', 'native2'), ('xlate_min', 'xlate'),
                    ('xlate_min', 'selftest'), ('xlate_bench', 'fp')):
            rs = authored()
            del rs[key]
            self.reject(rs, 'missing')

    def test_native_only_evidence_cannot_pass_v3(self):
        out = evidence(native_only=True)
        for check in ('all', 'calibration', 'census', 'selftest', 'bench', 'xlate_min'):
            ok, why = xl.verdict(out, check=check)
            self.assertFalse(ok, why)
            self.assertIn(f'missing XI v{xl.XI_VERSION}', why)
        rs = authored(native_only=True)
        rs['xlate_min', 'native2'].status = 1
        self.assertFalse(xl.verdict(evidence(rs, native_only=True))[0])
        rs = authored()
        self.assertFalse(xl.verdict(evidence(rs).replace('xl-v3=1', 'xl-v3=0'))[0])

    def test_selftest_bitmap_refusals_and_virtual_are_required(self):
        for kind in ('xi report', 'xi refused', 'xi virtual'):
            rs = authored()
            r = rs['xlate_min', 'selftest']
            ix = next(i for i, row in enumerate(r.events) if row[2] == kind
                      and (kind != 'xi report' or row[3][0] == 6))
            r.events.pop(ix)
            self.reject(rs, 'match' if kind != 'xi report' else 'report', 'selftest')

    def test_selftest_still_requires_the_guest_trace(self):
        rs = authored()
        r = rs['xlate_min', 'selftest']
        stamp = next(s for _, s, f in r.rows('xi report') if f[0] == 6)
        r.events = [row for row in r.events if row[1] < stamp or row[2] not in ('entry', 'return')]
        self.reject(rs, 'records differ', 'selftest')

    def test_selftest_requires_exact_startup_query_and_preserves_other_calls(self):
        for change in ('missing', 'signal', 'setter', 'pointer', 'result', 'thread', 'extra', 'late'):
            with self.subTest(change=change):
                rs = authored()
                r = rs['xlate_min', 'selftest']
                i = next(i for i, row in enumerate(r.events)
                         if row[2] == 'entry' and row[3][0] == 'sigaction')
                tid, stamp, event, fields = r.events[i]
                if change == 'missing':
                    del r.events[i:i+2]
                elif change == 'extra':
                    add(r, 'entry', ('sigaction', 30, 0, 0x7f7fd198, 0, 0, 0))
                elif change == 'late':
                    end = next(s for _, s, f in r.rows('xi report') if f[0] == 6)
                    r.events[i] = tid, end+1, event, fields
                elif change in ('result', 'thread'):
                    rt, st, ev, fs = r.events[i+1]
                    r.events[i+1] = (rt+1 if change == 'thread' else rt, st, ev,
                                     ('sigaction', 22, fs[2], 22) if change == 'result' else fs)
                else:
                    fields = list(fields)
                    fields[{'signal': 1, 'setter': 2, 'pointer': 3}[change]] = 1
                    r.events[i] = tid, stamp, event, tuple(fields)
                self.reject(rs, 'records differ' if change == 'extra' else 'startup Orbis sigaction', 'selftest')

    def test_missing_native_trapsignal_is_named_as_missing_evidence(self):
        for name in (*xl.NATIVE_SIGNALS, 'xlate_fault_none'):
            for modes in (('native1',), ('native1', 'native2')):
                with self.subTest(fixture=name, modes=modes):
                    rs = authored()
                    for mode in modes:
                        r = rs[name, mode]
                        r.events = [row for row in r.events if row[2] != 'signal']
                    self.reject(rs, f'{name} native1: missing trapsignal evidence', name)

    def test_identically_missing_native_evidence_cannot_calibrate(self):
        for name in ('xlate_min', 'xlate_trap_ud2', 'xlate_fault_null'):
            rs = authored()
            for mode in ('native1', 'native2'):
                rs[name, mode].events.clear()
            self.reject(rs, 'evidence', 'calibration')
        for mutation in ('records', 'nosys'):
            rs = authored()
            for mode in ('native1', 'native2'):
                r = rs['xlate_regs', mode]
                if mutation == 'records':
                    r.stdout = r.stdout[:-144]
                else:
                    r.events = [row for row in r.events if row[2] != 'nosys']
            self.reject(rs, '18-qword' if mutation == 'records' else 'nosys 635', 'calibration')
        rs = authored()
        for mode in ('native1', 'native2', 'xlate'):
            r = rs['xlate_fault_null', mode]
            r.events = [(tid, stamp, event, (10, *fields[1:]) if event == 'signal' else fields)
                        for tid, stamp, event, fields in r.events]
        self.reject(rs, 'signum mismatch', 'calibration')

    def test_every_required_syscall_and_return_is_required_in_all_runs(self):
        # Remove each invocation in turn, including every loop iteration, from
        # both native runs and translation. Equality alone cannot detect this.
        for name in xl.FIXTURES:
            baseline = { (name, mode): fixture_run(name, mode, 10001 + i * 111)
                         for i, mode in enumerate(('native1', 'native2', 'xlate')) }
            self.assertTrue(xl.verdict(evidence(baseline), check=name)[0])
            entries = baseline[name, 'native1'].rows('entry')
            returns = baseline[name, 'native1'].rows('return')
            for kind, rows in (('invocation', entries), ('return', returns)):
                if name == 'xlate_thr_churn':
                    # The oracle counts all 2000 cycles. Remove representatives
                    # of each call kind, plus the final cycle, without a quadratic
                    # 36,000-record deepcopy loop in this generic regression.
                    selected = list(dict.fromkeys([0, 1, 2, len(rows)-2, len(rows)-1] +
                        [next(i for i, r in enumerate(rows) if r[2][0] == func)
                         for func in ('write', 'nanosleep')]))
                    rows = [rows[i] for i in selected]
                for ordinal, (_, _, fields) in enumerate(rows):
                    with self.subTest(fixture=name, kind=kind, call=ordinal, func=fields[0]):
                        rs = deepcopy(baseline)
                        for r in rs.values():
                            selected = r.rows('entry' if kind == 'invocation' else 'return')
                            if name == 'xlate_thr_churn':
                                target = rows[ordinal]
                                ordinal_in_run = next(j for j, rr in enumerate(
                                    baseline[name, 'native1'].rows('entry' if kind == 'invocation' else 'return'))
                                    if rr == target)
                            else:
                                ordinal_in_run = ordinal
                            # The translated VA cases have an
                            # intentionally different prefix. Native evidence
                            # must still reject every omitted invocation.
                            if ordinal_in_run >= len(selected):
                                continue
                            tid, stamp, f = selected[ordinal_in_run]
                            removed = {stamp}
                            if kind == 'invocation' and f[0] != '_exit':
                                ret = next((s for t, s, row in r.rows('return')
                                            if t == tid and s > stamp and row[0] == f[0]), None)
                                removed.add(ret)
                            r.events = [row for row in r.events if row[1] not in removed]
                        self.reject(rs, 'evidence' if kind == 'invocation' else 'return', name)

    def test_exit_only_and_truncated_results_in_all_runs_fail(self):
        for name in ('xlate_min', 'xlate_regs', 'xlate_sig', 'xlate_fd'):
            rs = authored()
            for mode in ('native1', 'native2', 'xlate'):
                r = rs[name, mode]
                r.events = [row for row in r.events if row[2] not in ('entry', 'return')
                            or row[3][0] == '_exit']
            self.reject(rs, 'missing or reordered', name)
        for size in (0, 4215, 4217):
            rs = authored()
            for mode in ('native1', 'native2', 'xlate'):
                rs['xlate_sig', mode].stdout = bytes(size)
            self.reject(rs, '4216-byte', 'xlate_sig')

    def test_identically_wrong_results_and_arguments_do_not_calibrate(self):
        for name, func in (('xlate_min', 'write'), ('xlate_regs', '#635'),
                           ('xlate_sig', 'sigaction'), ('xlate_fd', 'fcntl')):
            for kind in ('entry', 'return'):
                rs = authored()
                for mode in ('native1', 'native2', 'xlate'):
                    r = rs[name, mode]
                    i = next(i for i, row in enumerate(r.events) if row[2] == kind and row[3][0] == func)
                    tid, stamp, event, fields = r.events[i]
                    changed = list(fields)
                    changed[1 if kind == 'entry' else -1] += 1
                    r.events[i] = tid, stamp, event, tuple(changed)
                self.reject(rs, 'mismatch' if kind == 'entry' else 'success/error', name)
        rs = authored()
        for mode in ('native1', 'native2', 'xlate'):
            r = rs['xlate_min', mode]
            i = next(i for i, row in enumerate(r.events) if row[2] == 'return')
            tid, stamp, kind, fields = r.events[i]
            r.events[i] = tid + 1, stamp, kind, fields
        self.reject(rs, 'paired return', 'xlate_min')

    def test_realistic_registers_reject_shared_f1_and_error_mutations(self):
        for slot, register, value, reason in (
                (1, 1, 0x400220, 'F1'),       # sysret RCX instead of entry R10
                (1, 11, 0xc97, 'including IF'),
                (1, 11, 0xe96, 'entry flags'),  # R11 must precede CF clearing
                (2, 2, 0, 'RAX/RDX'),
                (4, 2, 123, 'RAX/RDX'),
                (2, 16, 0x9601, 'CF/DF'),
                (1, 17, 1, 'CF/DF')):
            rs = authored()
            for mode in ('native1', 'native2', 'xlate'):
                r = rs['xlate_regs', mode]
                data = bytearray(r.stdout)
                struct.pack_into('<Q', data, 20 + slot * 144 + register * 8, value)
                r.stdout = bytes(data)
            self.reject(rs, reason, 'xlate_regs')
        # Corrupt both the error snapshot and DTrace's secondary retval. The
        # caller's RDX, visible at entry, remains the independent expectation.
        rs = authored()
        for mode in ('native1', 'native2', 'xlate'):
            r = rs['xlate_regs', mode]
            data = bytearray(r.stdout)
            struct.pack_into('<Q', data, 20 + 2 * 144 + 2 * 8, 0)
            r.stdout = bytes(data)
            i = next(i for i, row in enumerate(r.events) if row[2] == 'return' and row[3][-1] == 9)
            tid, stamp, kind, fields = r.events[i]
            r.events[i] = tid, stamp, kind, (fields[0], fields[1], 0, fields[-1])
        self.reject(rs, 'RAX/RDX', 'xlate_regs')
        # Also retain the translated-only register explanations.
        for register, label in ((11, 'R11'), (2, 'RDX'), (16, 'FLAGS')):
            rs = authored()
            r = rs['xlate_regs', 'xlate']
            data = bytearray(r.stdout)
            struct.pack_into('<Q', data, 20 + 2 * 144 + register * 8, 0)
            r.stdout = bytes(data)
            self.reject(rs, f'after write EBADF: {label}', 'xlate_regs')

    def test_both_get_fsbase_results_are_observable_and_checked(self):
        for values in ((2**64-1, 2**64-1), (0, 0), (1, 0x404018), (0, 0x404010)):
            for modes in (('xlate',), ('native1', 'native2', 'xlate')):
                rs = authored()
                for mode in modes:
                    r = rs['xlate_regs', mode]
                    r.stdout = r.stdout[:-16] + struct.pack('<2Q', *values)
                self.reject(rs, 'stdout differs' if len(modes) == 1 else 'GET_FSBASE', 'xlate_regs')

    def test_identically_wrong_trap_metadata_and_addresses_fail(self):
        for name, fixture in xl.FIXTURES.items():
            if not fixture.signal or name == 'xlate_sigcatch':
                continue
            for field in range(4):
                rs = authored()
                for mode in ('native1', 'native2', 'xlate'):
                    r = rs[name, mode]
                    i = next(i for i, row in enumerate(r.events) if row[2] == 'signal')
                    tid, stamp, event, fields = r.events[i]
                    changed = list(fields)
                    changed[field] += 1
                    r.events[i] = tid, stamp, event, tuple(changed)
                self.reject(rs, 'native trap', name)

    def test_mmap_return_evidence_matches_census_in_every_translated_mode(self):
        for key in (('xlate_min', 'xlate'), ('xlate_min', 'selftest'),
                    ('xlate_bench', 'xlate'), ('xlate_bench', 'fp')):
            for change in ('one', 'all', 'extra', 'count'):
                rs = authored()
                r = rs[key]
                if change == 'one':
                    r.events.pop(next(i for i, row in enumerate(r.events) if row[2] == 'mmap'))
                elif change == 'all':
                    r.events = [row for row in r.events if row[2] != 'mmap']
                elif change == 'extra':
                    add(r, 'mmap', (xl.XI_AMD64_BAND_LO, 0))
                else:
                    r.native['mmap'] += 1
                self.reject(rs, 'mmap return evidence', 'all')

    def test_w1_review_refused_calls_are_not_in_provisional_allowlist(self):
        # READ: slice-2's Amendment after the W1 review and FreeBSD
        # kern/syscalls.c (provider names). The aggregate census
        # has no length argument, so even msync needs explicit review before
        # allowing positive-length calls; zero length must remain refused.
        for func in ('compat6.mmap', 'msync', 'compat10.pipe', 'compat12.shm_open',
                     'ksem_init', 'ksem_open', 'recvmsg', 'compat12.closefrom',
                     'ksem_close', 'ksem_destroy'):
            rs = authored()
            rs['xlate_min', 'xlate'].native[func] = 1
            self.reject(rs, 'unlisted native call', 'census')

    def test_incomplete_dropped_malformed_and_duplicate_evidence(self):
        out = evidence()
        for bad in ('', out.replace('XL-READY\n', ''), out+'XL-TRACE-END\n',
                    out.replace('xl-cleanup-rc=0', 'xl-cleanup-rc=1'),
                    out.replace('xl-waited=1', 'xl-waited=120'),
                    out+'dtrace: 3 drops on CPU 1\n',
                    out+'dtrace: error on enabled probe ID 4: invalid address\n',
                    out.replace('XL-TRACE-END', 'bad row\nXL-TRACE-END'),
                    out.replace(f'xi register-process {xl.XI_VERSION}', 'xi register-process 1', 1),
                    out.replace('XL-OUT-END xlate_min native1', 'XL-OUT-END bad native1', 1)):
            self.assertFalse(xl.verdict(bad)[0])
        self.assertTrue(xl.verdict(out+'dtrace: buffer size lowered to 2m\n')[0])
        with self.assertRaises(ValueError):
            xl.verdict(out, check='unknown')

    def test_bounds_match_frozen_header(self):
        header = Path(run.REPO, 'kernel/sys/compat/sce/sce_xi.h').read_text()
        for name in ('XI_AMD64_HOLE_LO', 'XI_AMD64_HOLE_HI', 'XI_AMD64_BAND_LO', 'XI_AMD64_BAND_HI'):
            value = re.search(rf'^#define\s+{name}\s+(0x[0-9a-f]+)UL', header, re.M)
            self.assertEqual(getattr(xl, name), int(value[1], 16))

    def test_current_xi_version_matches_both_production_abis_and_fixture_contracts(self):
        header = Path(run.REPO, 'kernel/sys/compat/sce/sce_xi.h').read_text()
        rust = Path(run.REPO, 'runtime/orbis-xlate/xi-abi/src/lib.rs').read_text()
        self.assertEqual(xl.XI_VERSION, int(re.search(
            r'^#define\s+XI_VERSION\s+(\d+)$', header, re.M)[1]))
        self.assertEqual(xl.XI_VERSION, int(re.search(
            r'^pub const XI_VERSION: u32 = (\d+);$', rust, re.M)[1]))
        self.assertEqual(xl.XI_VERSION, build.m3t1_fixtures.XI_VERSION)
        self.assertEqual(xl.XI_VERSION, build.m3t2_fixtures.XI_VERSION)

    def test_shell_and_plan_without_vm(self):
        for command in (xl.SMOKE, xl.XLATE):
            subprocess.run(['sh', '-n'], input=command, text=True, check=True)
        self.assertIn('exec proccontrol -m aslr -s disable jexec', xl.XLATE)
        self.assertIn('dtrace -Z -q', xl.XLATE)  # v1 has no v2 trap/virtual probes.
        self.assertLess(xl.XLATE.index('kldload -n fbt'), xl.XLATE.index('dtrace -Z -q'))
        self.assertIn('curthread->td_uretoff.tdu_retval[1]', xl.DTRACE)
        entry = next(line for line in xl.DTRACE.splitlines()
                     if line.startswith('syscall:orbis::entry '))
        self.assertIn('arg5, curthread->td_uretoff.tdu_retval[1]', entry)
        self.assertEqual(entry.count('0x%x'), 7)
        self.assertIn('ksi_info._reason._fault._trapno', xl.DTRACE)
        plan = run.make_plan({'self': {'refused': {}}}, {'setup', 'xlate'})
        commands = [row for row in plan.commands if row[3] == 'xlate']
        self.assertEqual(commands[:2], [(xl.SMOKE, 600, False, 'xlate'),
                         ('timeout -k 20 2280 sh -c ' + shlex.quote(xl.XLATE), 2400, False, 'xlate')])
        self.assertEqual(len(commands), 2 + sum(not image.endswith('_public') for image in xl.M3_IMAGES))
        checks = [key for key, groups in plan.anchors.items() if groups == {'xlate'}]
        self.assertEqual(len(checks), len(xl.FIXTURES) + 5 + len(xl.M3_IMAGES) + 1)
        for selector in ('xlate', *xl.FIXTURES, 'xlate_bench', 'orbis-xlate'):
            self.assertEqual(run.select_groups([selector], plan, []), {'setup', 'xlate'})
        self.assertEqual(set(xl.FIXTURES) | {'xlate_bench'},
                         {p.stem for p in build.xlate_static_sources()})

    def test_fbt_load_failure_stops_before_tracing(self):
        block = re.search(r'if kldload -n fbt;.*?\nfi', xl.XLATE, re.S)[0]
        for status in (0, 1, 22):
            script = f'''kldload() {{ printf 'load:%s:%s\\n' "$1" "$2"; return {status}; }}
{block}
echo tracing-started
'''
            result = subprocess.run(['sh'], input=script, text=True, capture_output=True)
            self.assertEqual(result.returncode, 1 if status else 0)
            self.assertIn('load:-n:fbt', result.stdout)
            self.assertEqual('tracing-started' in result.stdout, status == 0)
            self.assertEqual('XL-ERROR: cannot load fbt' in result.stderr, status != 0)
            if status:
                ok, why = xl.verdict(result.stdout + result.stderr)
                self.assertFalse(ok)
                self.assertIn('XLATE setup failed: cannot load fbt', why)

    def test_churn_sampler_uses_each_checkpoint_and_the_run_pid(self):
        function = 'xl_manifest=; sysctl() { :; }\n' + re.search(r'xl_run\(\) \{.*?\n\}', xl.XLATE, re.S)[0]
        with tempfile.TemporaryDirectory(prefix='s32-rss-sampler-') as directory:
            root = Path(directory)
            scripts = {
                'timeout': '#!/bin/sh\nshift 3\nexec "$@"\n',
                'proccontrol': '#!/bin/sh\nshift 8\nexec "$@"\n',
                'ps': '#!/bin/sh\n[ "$1 $2 $3" = "-o rss= -p" ] || exit 1\n'
                      'printf "%s\\n" "$4" >> "$RSS_PIDS"\necho 10000\n',
                'xlate_thr_churn': '#!/bin/sh\nfor i in 1 2 3; do printf "RSS\\n"; sleep 0.2; done\n',
            }
            for name, contents in scripts.items():
                path = root / name
                path.write_text(contents)
                path.chmod(0o755)
            function = function.replace('/tmp/xl-run', shlex.quote(str(root / 'xl-run')))
            function = function.replace('/tmp/xl-rss', shlex.quote(str(root / 'xl-rss')))
            result = subprocess.run(['sh'], input=function+'\nxl_run xlate_thr_churn xlate\n',
                                    cwd=root, text=True, capture_output=True, timeout=10,
                                    env={**os.environ, 'PATH': f'{root}:'+os.environ['PATH'],
                                         'RSS_PIDS': str(root / 'ps-pids')})
            self.assertEqual(result.returncode, 0, result.stderr)
            pid = re.search(r'^XL-PID xlate_thr_churn xlate (\d+)$', result.stdout, re.M)[1]
            self.assertEqual((root / 'ps-pids').read_text().splitlines(), [pid]*3)
            for point in (1, 2, 3):
                self.assertIn(f'XL-RSS xlate_thr_churn xlate {pid} {point} 10000\n', result.stdout)
            blob = re.search(r'^XL-OUT-BEGIN xlate_thr_churn xlate\n(.*?)^XL-OUT-END',
                             result.stdout, re.M | re.S)[1]
            self.assertEqual(bytes.fromhex(blob), b'RSS\n'*3)

    def test_run_survives_timeout_reraising_signal_and_finishes_loop(self):
        # Authored host stand-ins: timeout mirrors FreeBSD kill_self after its
        # child dies. proccontrol just execs our own script (no jail or guest).
        function = 'xl_manifest=; sysctl() { :; }\n' + re.search(r'xl_run\(\) \{.*?\n\}', xl.XLATE, re.S)[0]
        with tempfile.TemporaryDirectory(prefix='s32-run-isolation-') as directory:
            root = Path(directory)
            scripts = {
                'timeout': f'''#!/bin/sh
shift 3
"$@"
status=$?
if [ "$status" = {128 + signal.SIGUSR2} ]; then kill -USR2 $$; fi
exit "$status"
''',
                'proccontrol': '#!/bin/sh\nshift 8\nexec "$@"\n',
                'xlate_sigcatch': '#!/bin/sh\nprintf before\nkill -USR2 $$\n',
                'xlate_trap_ud2': '#!/bin/sh\nprintf after\nexit 0\n',
            }
            for name, contents in scripts.items():
                path = root / name
                path.write_text(contents)
                path.chmod(0o755)
            function = function.replace('/tmp/xl-run', shlex.quote(str(root / 'xl-run')))
            script = function + '''
for xl_fixture in xlate_sigcatch xlate_trap_ud2; do
    for xl_mode in native1 native2 xlate; do
        xl_run "$xl_fixture" "$xl_mode"
    done
done
echo driver-finished
'''
            result = subprocess.run(['sh'], input=script, cwd=root, text=True, capture_output=True,
                                    env={**os.environ, 'PATH': f'{root}:' + os.environ['PATH']}, timeout=10)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('driver-finished', result.stdout)
            for name in ('xlate_sigcatch', 'xlate_trap_ud2'):
                for mode in ('native1', 'native2', 'xlate'):
                    status = 128 + signal.SIGUSR2 if name == 'xlate_sigcatch' else 0
                    self.assertRegex(result.stdout, rf'(?m)^XL-PID {name} {mode} \d+$')
                    blob = re.search(rf'^XL-OUT-BEGIN {name} {mode}\n(.*?)^XL-OUT-END {name} {mode}$',
                                     result.stdout, re.M | re.S)[1]
                    self.assertEqual(bytes.fromhex(blob), b'before' if status else b'after')
                    self.assertIn(f'XL-STATUS {name} {mode} {status}\n', result.stdout)

    def test_runner_keeps_firstlight_and_fails_missing_v3_or_m3_evidence(self):
        for native_only in (False, True):
            runner = run.Run(None, selected={'xlate'})
            output = io.StringIO()
            replies = {xl.SMOKE: 'orbis-xlate smoke: jit ok\nxl-smoke-rc=0',
                       'timeout -k 20 2280 sh -c ' + shlex.quote(xl.XLATE): evidence(native_only=native_only)}
            with patch.object(runner, 'sh', side_effect=lambda command, *a, **kw: replies.get(command, '')), \
                    contextlib.redirect_stdout(output):
                run.guest_checks(runner, {'self': {'refused': {}}})
            firstlight = [(name, ok) for name, ok, _ in runner.results
                          if name.startswith(f'S32 XI v{xl.XI_VERSION}:')]
            self.assertTrue(firstlight)
            self.assertTrue(all(ok != native_only for _, ok in firstlight), firstlight)
            self.assertEqual(len(runner.skipped), len(xl.SONY_IMAGES))
            m3_checks = [(name, ok) for name, ok, _ in runner.results if name.startswith('S32 M3t-1:')]
            self.assertEqual(len(m3_checks), len(xl.M3_IMAGES) + 1)
            self.assertTrue(all(not ok for _, ok in m3_checks))
            self.assertEqual('bench recorded:' in output.getvalue(), not native_only)

    def test_cleanup_attempts_all_saved_knobs_after_a_restore_failure(self):
        cleanup = re.search(r'xl_cleanup\(\) \{.*?\n\}', xl.XLATE, re.S)[0]
        for v2 in (0, 1):
            script = f'''xl_v3={v2}; xl_dt=; xl_manifest=saved; xl_match=old; xl_translator=/old; xl_flags=4; xl_core=1; xl_delivery=0
xl_seen=
sysctl() {{
    xl_seen="$xl_seen $1"
    [ "$1" != debug.sce_xlate.match=old ]
}}
{cleanup}
xl_cleanup
printf '%s\\n' "$?" "$xl_seen"
'''
            result = subprocess.run(['sh'], input=script, text=True, capture_output=True, check=True)
            expected = ['1', ' debug.sce_xlate.exec_manifest=saved debug.sce_xlate.match=old debug.sce_xlate.translator=/old'
                        + (' debug.sce_xlate.start_flags=4' if v2 else '') + ' debug.sce_xlate.guest_signals=0 kern.coredump=1']
            self.assertEqual(result.stdout.splitlines(), expected)


class XlateBuild(unittest.TestCase):
    def test_all_fixtures_link_make_sce_and_lint_with_expected_addresses(self):
        try:
            llvm = Path(build.llvm_bin())
        except SystemExit as error:
            self.skipTest(str(error))
        with tempfile.TemporaryDirectory(prefix='s32-w3-fixtures-') as out:
            sources = build.xlate_static_sources()
            self.assertEqual(len(sources), 44)
            self.assertEqual({src.stem for src in sources}, set(xl.FIXTURES) | {'xlate_bench'})
            for src in sources:
                with self.subTest(fixture=src.stem):
                    exe = build.build_image(str(llvm / 'clang'), str(llvm / 'ld.lld'),
                                            src.stem, [str(src)], out)
                    self.assertEqual(struct.unpack_from('<H', Path(exe).read_bytes(), 16)[0],
                                     build.ET_SCE_EXEC_ASLR)
                    dis = build.run([str(llvm / 'llvm-objdump'), '-d', '--no-show-raw-insn', exe])
                    insns = {int(m[1], 16): m[2].strip() for m in
                             re.finditer(r'^\s*([0-9a-f]+):\s+(.+)$', dis, re.M)}
                    syms = {m[2]: int(m[1], 16) for m in re.finditer(
                        r'^([0-9a-f]+) \w (\w+)$', build.run([str(llvm / 'llvm-nm'), '-n', exe]), re.M)}
                    if src.stem != 'xlate_bench':
                        native_run = fixture_run(src.stem, 'native1', 10001)
                        writes = [fields for _, _, fields in native_run.rows('entry') if fields[0] == 'write']
                        labels = {'xlate_thr': ['records'], 'xlate_thr_churn': ['mark']*3, 'xlate_regs': ['msg', 'msg', 'records'], 'xlate_min': ['msg', 'msg'],
                                  'xlate_va': ['result'], 'xlate_sig': ['actions'],
                                  'xlate_cpuid': ['records'], 'xlate_sreg': ['records'],
                                  'xlate_mxcsr': ['records', 'mxcsr_results'],
                                  'xlate_flags': ['records'], 'xlate_rdtsc': ['records'],
                                  'xlate_sigcatch': ['caught'], 'xlate_trapcatch': ['caught']}.get(
                                      src.stem, ['msg'] if src.stem.startswith('xlate_trap_') else [])
                        if src.stem == 'xlate_auxv':
                            self.assertEqual([fields[2] for fields in (writes[0], writes[3], writes[4])],
                                             [syms[label] for label in ('argc', 'alignment', 'results')])
                        else:
                            self.assertEqual([fields[2] for fields in writes], [syms[label] for label in labels])
                    native = xl.NATIVE_SIGNALS.get(src.stem)
                    if src.stem.startswith('xlate_trap_') or src.stem == 'xlate_trapcatch':
                        case = src.stem.removeprefix('xlate_trap_')
                        op, advance = {
                            'ud2': ('ud2', 0), 'int3': ('int3', 1), 'int3cd': ('int', 2),
                            'int4': ('int', 2), 'int41': ('int', 0), 'int44': ('int', 0),
                            'de': ('divq', 0), 'hlt': ('hlt', 0), 'icebp': ('<unknown>', 1),
                            'int1cd': ('int', 0), 'noncanon': ('movq', 0), 'ss': ('movq', 0),
                            'xlate_trapcatch': ('ud2', 0)}[case]
                        self.assertEqual(insns[native[3] - advance].split()[0], op)
                        if case == 'icebp':
                            raw = build.run([str(llvm / 'llvm-objdump'), '-d', exe])
                            self.assertRegex(raw, rf'{native[3] - 1:x}:\s+f1\s')
                        if case == 'noncanon':
                            self.assertIn('(%rax), %rax', insns[native[3]])
                        if case == 'ss':
                            self.assertIn('(%rbp), %rax', insns[native[3]])
                            self.assertEqual(syms['trap_site'], native[3])
                    if src.stem == 'xlate_fault_ro':
                        self.assertEqual(native[3], syms['readonly'])
                    if src.stem == 'xlate_fault_nx':
                        self.assertEqual(native[3], syms['noexec'])
                    if src.stem in xl.PGFLT_RIPS:
                        if src.stem in ('xlate_band_exec', 'xlate_hole_exec'):
                            self.assertEqual(xl.PGFLT_RIPS[src.stem], native[3])
                            self.assertIn(f'${native[3]:#x}', dis)
                            self.assertIn('jmpq\t*%rax', insns.values())
                        elif src.stem in ('xlate_fault_xu', 'xlate_fault_nx', 'xlate_fetch_read', 'xlate_fetch_unmapped'):
                            self.assertEqual(xl.PGFLT_RIPS[src.stem], native[3])
                            self.assertIn('jmpq\t*%rax', insns.values())
                        elif src.stem == 'xlate_fault_jnull':
                            self.assertEqual(xl.PGFLT_RIPS[src.stem], 0)
                            self.assertEqual(insns[0x4000ea], 'jmpq\t*%rax')
                        else:
                            self.assertEqual(insns[xl.PGFLT_RIPS[src.stem]].split()[0], 'movq')
                    if src.stem == 'xlate_auxv':
                        self.assertEqual(syms['_start'], 0x4000e8)
                        self.assertIn('retq', insns.values())
                        self.assertTrue(any(op.startswith('callq') for op in insns.values()))
                        ops = list(insns.values())
                        pushed = ops.index('pushq\t%rax')
                        self.assertEqual(ops[pushed+1:pushed+3],
                                         ['xorl\t%eax, %eax', 'popq\t%rax'])
                    if src.stem == 'xlate_cpuid':
                        self.assertEqual(list(insns.values()).count('cpuid'), 8)
                        self.assertEqual(list(insns.values()).count('xgetbv'), 1)
                        self.assertTrue(any(op.startswith('andl\t$0xffffff, %ebx')
                                            for op in insns.values()))
                    if src.stem == 'xlate_sreg':
                        for selector in ('cs', 'ss', 'ds', 'es', 'fs', 'gs'):
                            self.assertRegex(dis, rf'movw\s+%{selector},')
                    if src.stem == 'xlate_flags':
                        self.assertEqual(list(insns.values()).count('iretq'), 1)
                        self.assertEqual(list(insns.values()).count('popfq'), 5)
                        self.assertEqual(list(insns.values()).count('pushfq'), 7)
                        addresses = list(insns)
                        iret = next(i for i, pc in enumerate(addresses) if insns[pc] == 'iretq')
                        self.assertGreater(syms['after_iret'], addresses[iret+1])
                    if src.stem == 'xlate_rdtsc':
                        self.assertEqual(list(insns.values()).count('rdtsc'), 3)
                        self.assertEqual(list(insns.values()).count('rdtscp'), 3)
                        self.assertEqual(sum(op.startswith('rdrandq') for op in insns.values()), 2)
                        self.assertTrue(any(op.startswith('movl\t$0x100000, %ecx')
                                            for op in insns.values()))
                        self.assertEqual(list(insns.values()).count('movl\t$0xa, %ecx'), 2)
                        # Both RNG sites branch on success before DEC changes CF;
                        # failure decrements a bound and retries the same site.
                        addresses = list(insns)
                        for i, pc in enumerate(addresses):
                            if insns[pc].startswith('rdrandq'):
                                self.assertTrue(insns[addresses[i+1]].startswith('jb\t'))
                                self.assertEqual(insns[addresses[i+2]], 'decl\t%ecx')
                                self.assertTrue(insns[addresses[i+3]].startswith(f'jne\t{pc:#x}'))
                    if src.stem == 'xlate_thr':
                        self.assertEqual(syms['records'], xl.THR_RECORDS)
                        for i in range(8):
                            self.assertEqual(syms[f'param{i}'], xl.THR_PARAM+i*120)
                            self.assertEqual(syms[f'state{i}'], xl.THR_STATE+i*120)
                            self.assertEqual(syms[f'stack{i}'], xl.THR_STACK+i*16384)
                    if src.stem in ('xlate_thr_churn', 'xlate_thr_last'):
                        self.assertEqual(syms['param'], 0x404030)
                        self.assertEqual(syms['delay'], 0x404020 if src.stem.endswith('churn') else 0x404008)
                        self.assertEqual(syms['state'], 0x404010 if src.stem.endswith('churn') else 0x404018)
                    if src.stem == 'xlate_regs':
                        # MEASURED: PID 1150 reported LIFT at this instruction.
                        self.assertEqual(insns[0x4001d8], 'stc')
                        self.assertEqual(syms['tls'], xl.REGS_TLS)
                        self.assertEqual(syms['fsbases'], syms['records'] + 11 * 144)
                        self.assertEqual(syms['msg'], 0x4009da)
                        calls = [addr for addr, op in insns.items() if op == 'syscall']
                        self.assertEqual(calls[3] + 2, 0x40041b)
                        # Both queries must use distinct emitted sentinel slots.
                        self.assertIn('0x404658 <fsbases>', dis)
                        self.assertIn('0x404660 <fsbases+0x8>', dis)
                        self.assertEqual(Path(exe).read_bytes().count(b'\xff' * 16), 1)
                    if src.stem == 'xlate_sig':
                        self.assertEqual(syms['handler'], 0x400334)


class XlateLints(unittest.TestCase):
    def test_only_mxcsr_witness_allows_fp_and_keeps_stack_and_fence_rules(self):
        self.assertEqual(build.FP_FIXTURES, {'xlate_mxcsr'})
        for op in ('stmxcsr (%rax)', 'ldmxcsr (%rax)', 'addss %xmm1, %xmm0'):
            build.lint_xlate('xlate_mxcsr', f'400123: {op}')
            for name in set(xl.FIXTURES) - build.FP_FIXTURES:
                with self.subTest(fixture=name, op=op), self.assertRaisesRegex(ValueError, 'integer-only'):
                    build.lint_xlate(name, f'400123: {op}')

    def test_every_fixture_rejects_fences_and_only_named_fixtures_use_stack(self):
        for name in (*xl.FIXTURES, 'xlate_bench'):
            for op in ('mfence', 'lfence', 'sfence'):
                with self.subTest(fixture=name, op=op), self.assertRaisesRegex(ValueError, 'fence-free'):
                    build.lint_xlate(name, f'400123: {op}')
            if name not in build.STACK_FIXTURES:
                with self.subTest(fixture=name), self.assertRaisesRegex(ValueError, 'stackless'):
                    build.lint_xlate(name, '400123: pushq %rax')

    def test_fences_stack_and_fp_vectors_fail_with_address(self):
        for op in ('mfence', 'lfence', 'sfence', 'pushq %rax', 'popq %rbx', 'callq 0x400100',
                   'retq', 'enter $0, $0', 'leave', 'pushfq', 'popfq', 'movq (%rsp), %rax',
                   'movb %al, 8(%esp)', 'movq (%rax,%rsp,2), %rax',
                   'fld1', 'fadd %st(1), %st', 'pxor %xmm0, %xmm0', 'movd %eax, %mm0',
                   'vzeroupper', 'stmxcsr (%rax)', 'ldmxcsr (%rax)', 'fxsave64 (%rax)',
                   'xsave64 (%rax)', 'emms'):
            with self.subTest(op=op), self.assertRaisesRegex(ValueError, '400123:'):
                build.lint_xlate('xlate_regs', f'  400123:  {op}\n')

    def test_prefixes_and_extended_state_mnemonics_do_not_bypass_lints(self):
        for op in ('repne retq', 'repe lfence', 'rex64 pushq %rax', 'bnd callq 0x400100',
                   'notrack callq *%rax', 'MOVQ (%RSP), %RAX', 'xsavec64 (%rax)',
                   'xsaves64 (%rax)', 'xrstors64 (%rax)'):
            with self.subTest(op=op), self.assertRaisesRegex(ValueError, '400123:'):
                build.lint_xlate('xlate_regs', f'400123: {op}')

    def test_rsp_snapshot_integer_instructions_and_stack_exemption(self):
        build.lint_xlate('xlate_regs', '''file: file format elf64-x86-64
0000000000400123 <_start>:
  400123: movq %rsp, 0x4000(%rip)
  400124: lahf
  400125: seto %al
  400126: rep stosb %al, %es:(%rdi)
  400127: movq %fs:0x0, %rax
''')
        self.assertEqual(build.STACK_FIXTURES, {'xlate_stack', 'xlate_auxv', 'xlate_flags',
                                                'xlate_fetch_read', 'xlate_fetch_unmapped'})
        for name in build.STACK_FIXTURES:
            build.lint_xlate(name, '  400123: pushq %rax\n  400124: callq 0x400130\n  400130: retq')
            for op in ('mfence', 'lfence', 'sfence', 'pxor %xmm0, %xmm0'):
                with self.subTest(fixture=name, op=op), self.assertRaises(ValueError):
                    build.lint_xlate(name, f'400123: {op}')


class SonyTrace(unittest.TestCase):
    """All records below are authored from our contract, never Sony captures."""
    def runs(self, image='xlate_lk_empty'):
        runs = {}
        for i, mode in enumerate(('native1', 'native2', 'xlate')):
            r = xl.Run(image, mode, 400+i*100)
            add(r, 'exec', ())
            if mode == 'xlate':
                proof(r, span=(1 << 47) - 0x1000)
                pin = int(Path(run.REPO, 'runtime/orbis-xlate/X86JIT_COMMIT').read_text()[:16], 16)
                r.events = [(t, s, e, (f[0], f[1], pin, f[3])
                             if e == 'xi report' and f[0] == 5 else f) for t, s, e, f in r.events]
            call(r, 'getpid', result=r.pid)
            if image == 'xlate_lk_thr':
                call(r, 'orbis_thr_new', (PC, 104, 0, 0, 0, 0))
                call(r, 'orbis_umtx_op', (PC, 2, 0, 0, 0, 0))
                child = r.pid + 20000
                add(r, 'entry', ('thr_self', PC, 0, 0, 0, 0, 0), child)
                add(r, 'return', ('thr_self', 0, 0, 0), child)
                add(r, 'entry', ('thr_exit', PC, 0, 0, 0, 0, 0), child)
                add(r, 'idwrite', ('thr_exit', 'state', PC, 1), child)
                if mode == 'xlate':
                    add(r, 'return', ('thr_exit', 0, 0, 0), child)
            call(r, 'write', ((1 << 64)-1, PC, 0x4f50, 0, 0, 0), error=9)
            r.status = 7 if image == 'xlate_lk_empty' else 0
            call(r, '_exit', (r.status, 0, 0, 0, 0, 0), returns=False)
            add(r, 'exit', (r.status,))
            runs[image, mode] = r
        return runs

    def out(self, runs, layout='0 1'):
        return evidence(runs) + (f'xl-layout {layout}\n' if layout is not None else '')

    def verdict(self, runs, image='xlate_lk_empty', **kw):
        return xl.sony_verdict(self.out(runs), image, **kw)

    def rdx_runs(self, image='xlate_lk_empty', name='dynlib_get_proc_param', *, legacy=False):
        runs = self.runs(image)
        # Authored register contents, not values from a firmware run. The raw
        # field can vary while the two decoded arguments remain identical.
        for i, mode in enumerate(('native1', 'native2', 'xlate')):
            r = runs[image, mode]
            index = next(j for j, row in enumerate(r.events) if row[2] == 'entry')
            tid = r.events[index][0]
            r.events[index:index] = [
                (tid, 0, 'entry', (name, PC, PC+8, 0, 0, 0, 0, (0x1111 * (i+1)) << 32)),
                (tid, 0, 'return', (name, 0, (0x1111 * (i+1)) << 32, 0))]
            r.events = [(t, j+1, e, f) for j, (t, _, e, f) in enumerate(r.events)]
            if legacy:
                r.events = [(t, s, e, f[:7] if e == 'entry' else f) for t, s, e, f in r.events]
        return runs

    def stop(self, runs, image='xlate_lk_empty', kind='LIFT'):
        r = runs[image, 'xlate']
        cut = next(s for _, s, f in r.rows('entry') if f[0] == 'write')
        r.events = [row for row in r.events if row[1] < cut
                    and not (row[2] == 'xi report' and row[3][0] == 7)]
        # add() timestamps by list length; close the gap left by removing STATS
        # so the stop unambiguously follows the last guest record.
        r.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(r.events)]
        r.status = 70
        if kind == 'LIFT':
            add(r, 'xi report', (4, 0x123abc, 0xdeadbeef, 0xcafebabe))
            add(r, 'xi report', (1, 3, 0x123abc, 0))
        elif kind == 'REFUSED':
            add(r, 'xi refused', (xl.GUEST, 477, 12, 7))
        elif kind == 'CONTAINED':
            add(r, 'xi contained', (11, 1, 0x123abc))
        elif kind == 'TRAP':
            add(r, 'xi trap', (5, 4, 0x123abc, 11))
        return r

    def test_pass_calibration_difference_marker_and_staging_script(self):
        for image in xl.M2T1_IMAGES:
            rs = self.runs(image)
            ok, detail = self.verdict(rs, image, empty_green=True)
            self.assertTrue(ok, detail)
            self.assertIn('neither FP- nor x87-equivalence', detail)
            self.assertIn('not C1:', detail)
            script = xl.xlate_sony(image)
            subprocess.run(['sh', '-n'], input=script, text=True, check=True)
            self.assertIn('xl_timeout=300', script)
            self.assertIn('echo xl-layout', script)
            self.assertIn(f'xl_run {image} xlate', script)
            self.assertEqual(script.count('echo XL-TRACE-BEGIN'), 1)
            self.assertIn('proc:::exec-success', script)
        rs = self.runs()
        r = rs['xlate_lk_empty', 'native2']
        r.events = [(t, s, e, (f[0], 123, *f[2:]) if e == 'return' and f[0] == 'getpid' else f)
                    for t, s, e, f in r.events]
        ok, detail = self.verdict(rs)
        self.assertFalse(ok)
        self.assertIn('calibration: T0 record 1', detail)
        self.assertIn('getpid', detail)
        for translated in (False, True):
            rs = self.runs()
            modes = ('xlate',) if translated else ('native1', 'native2')
            for mode in modes:
                r = rs['xlate_lk_empty', mode]
                r.events = [row for row in r.events if not (row[2] in ('entry', 'return') and row[3][0] == 'write')]
            ok, detail = self.verdict(rs)
            self.assertFalse(ok)
            self.assertIn('marker', detail)

    def test_preserved_rdx_is_general_named_and_leaves_raw_evidence(self):
        for image in xl.M2T1_IMAGES:
            for name in ('dynlib_get_proc_param', 'dynlib_get_info', 'close', 'getuid', 'getgid',
                         'orbis_mprotect'):
                with self.subTest(image=image, name=name):
                    rs = self.rdx_runs(image, name)
                    before = deepcopy(rs)
                    n, n2, t = (rs[image, m] for m in ('native1', 'native2', 'xlate'))
                    self.assertNotEqual(xl._signature(n), xl._signature(n2))
                    self.assertNotEqual(xl._signature(n), xl._signature(t))
                    ok, detail = self.verdict(rs, image, empty_green=True)
                    self.assertTrue(ok, detail)
                    self.assertIn('rule: preserved-caller-rdx', detail)
                    self.assertNotIn('legacy-entry-rdx-unavailable', detail)
                    self.assertEqual(rs, before)

    def object_runs(self, create='orbis_evf_create', use='orbis_evf_set', image='xlate_lk_empty'):
        rs = self.runs(image)
        for i, mode in enumerate(('native1', 'native2', 'xlate')):
            r = rs[image, mode]
            original, r.events = r.events, []
            # Entirely authored IDs. The same raw number in two namespaces
            # must represent two different identities. Budget slots are 4..19.
            value = 4+i*2 if create == 'orbis_budget_create' else 0x11001+i*16
            if create == 'orbis_ioctl':
                args = (3, xl.SONY_HID_REGISTER, PC, 0, 0, 0)
            else:
                args = (PC, 0, 0, 0, 0, 0)
            call(r, create, args, result=value)
            call(r, create, args, result=value+1)
            if use:
                call(r, use, (value, 0, 0, 0, 0, 0))
                call(r, use, (value+1, 0, 0, 0, 0, 0))
            insert = next(j for j, row in enumerate(original) if row[2] == 'entry')
            r.events = original[:insert] + r.events + original[insert:]
            r.events = [(t, j+1, e, f) for j, (t, _, e, f) in enumerate(r.events)]
        return rs

    def test_object_handles_are_bijective_for_every_creator_and_consumer(self):
        for image in xl.M2T1_IMAGES:
            for create, family in xl.SONY_HANDLE_CREATORS.items():
                uses = [name for name, ns in xl.SONY_HANDLE_USES.items() if ns == family]
                for use in uses:
                    with self.subTest(image=image, create=create, use=use):
                        rs = self.object_runs(create, use, image)
                        before = deepcopy(rs)
                        self.assertNotEqual(xl._signature(rs[image, 'native1']),
                                            xl._signature(rs[image, 'native2']))
                        ok, detail = self.verdict(rs, image)
                        self.assertTrue(ok, detail)
                        self.assertIn(xl.SONY_HANDLE_RULE, detail)
                        self.assertEqual(rs, before)
        rs = self.object_runs('orbis_ioctl', None)
        self.assertTrue(self.verdict(rs)[0])

    def test_object_handle_consistent_mapping_is_required_in_both_comparisons(self):
        for mode in ('native2', 'xlate'):
            rs = self.object_runs()
            r = rs['xlate_lk_empty', mode]
            values = [f[1] for _, _, f in r.rows('return') if f[0] == 'orbis_evf_create']
            r.events = [(t, s, e, (f[0], values[1], *f[2:])
                         if e == 'entry' and f[0] == 'orbis_evf_set' and f[1] == values[0] else f)
                        for t, s, e, f in r.events]
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('argument indices differ: [0]', detail)
            self.assertEqual('calibration:' in detail, mode == 'native2')

    def test_object_handle_use_before_creation_fails_even_if_identical(self):
        for mutation in ('unknown', 'before', 'failed-create', 'other-namespace'):
            rs = self.object_runs()
            for r in rs.values():
                if mutation == 'unknown':
                    r.events = [(t, s, e, (f[0], 0x77777, *f[2:])
                                 if e == 'entry' and f[0] == 'orbis_evf_set' else f)
                                for t, s, e, f in r.events]
                elif mutation == 'failed-create':
                    r.events = [(t, s, e, (f[0], 0, f[2], 12)
                                 if e == 'return' and f[0] == 'orbis_evf_create' else f)
                                for t, s, e, f in r.events]
                elif mutation == 'other-namespace':
                    r.events = [(t, s, e, ('orbis_osem_post', *f[1:])
                                 if e in ('entry', 'return') and f[0] == 'orbis_evf_set' else f)
                                for t, s, e, f in r.events]
                else:
                    start = next(j for j, row in enumerate(r.events) if row[2] == 'entry')
                    # Move both uses ahead of their successful creations.
                    block = r.events[start:start+8]
                    r.events[start:start+8] = block[4:] + block[:4]
                    r.events = [(t, j+1, e, f) for j, (t, _, e, f) in enumerate(r.events)]
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('id used before creation', detail)

    def test_impossible_osem_delete_ids_are_exact_rejected_arguments(self):
        # Authored from the allocator's source limits, not a private trace.
        for value in (0, 1 << 31, (1 << 31) + 37, (1 << 32) - 1):
            rs = self.runs()
            for r in rs.values():
                call(r, 'orbis_osem_delete', (value, 0, 0, 0, 0, 0), error=3)
            before = deepcopy(rs)
            ok, detail = self.verdict(rs)
            self.assertTrue(ok, detail)
            self.assertEqual(rs, before)
            # Two impossible inputs still must compare exactly.
            r = rs['xlate_lk_empty', 'native2']
            r.events = [(t, s, e, (f[0], (1 << 31) + 41, *f[2:])
                         if e == 'entry' and f[0] == 'orbis_osem_delete' else f)
                        for t, s, e, f in r.events]
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('argument indices differ: [0]', detail)

    def test_impossible_osem_delete_requires_esrch_in_each_run(self):
        for error in (0, 22):
            rs = self.runs()
            for r in rs.values():
                call(r, 'orbis_osem_delete', ((1 << 31) + 37, 0, 0, 0, 0, 0), error=error)
            self.assertIn('impossible OSEM delete id must return ESRCH', self.verdict(rs)[1])

    def test_allocatable_unknown_osem_delete_ids_still_fail(self):
        for value in (1, (1 << 31) - 1, 407, -1, 1 << 32):
            rs = self.runs()
            for r in rs.values():
                call(r, 'orbis_osem_delete', (value, 0, 0, 0, 0, 0), error=3)
            self.assertIn('id used before creation', self.verdict(rs)[1])
        rs = self.runs()
        for r in rs.values():
            call(r, 'orbis_osem_post', ((1 << 31) + 37, 0, 0, 0, 0, 0), error=3)
        self.assertIn('id used before creation', self.verdict(rs)[1])

    def test_object_handle_duplicate_creation_fails_after_delete_too(self):
        for create in xl.SONY_HANDLE_CREATORS:
            if create == 'orbis_budget_create':
                continue  # Budget slots have a separate sourced reuse rule.
            for after_delete in (False, True):
                rs = self.object_runs(create, None)
                for r in rs.values():
                    value = next(f[1] for _, _, f in r.rows('return') if f[0] == create)
                    r.events = [(t, s, e, (f[0], value, *f[2:])
                                 if e == 'return' and f[0] == create else f)
                                for t, s, e, f in r.events]
                    if after_delete:
                        index = next(j for j, row in enumerate(r.events)
                                     if row[2] == 'return' and row[3][0] == create) + 1
                        original, r.events = r.events, []
                        call(r, create.replace('create', 'delete').replace('open', 'close'),
                             (value, 0, 0, 0, 0, 0))
                        r.events = original[:index] + r.events + original[index:]
                        r.events = [(t, j+1, e, f) for j, (t, _, e, f) in enumerate(r.events)]
                ok, detail = self.verdict(rs)
                self.assertFalse(ok, detail)
                self.assertIn('id reused by another creation', detail)

    def test_object_namespaces_and_threads_share_only_their_own_maps(self):
        rs = self.object_runs()
        for r in rs.values():
            block = [row for row in r.events if row[2] in ('entry', 'return')
                     and row[3][0] in ('orbis_evf_create', 'orbis_evf_set')]
            index = r.events.index(block[-1]) + 1
            sema = [(t, s, e, (f[0].replace('evf_create', 'osem_create')
                              .replace('evf_set', 'osem_post'), *f[1:])) for t, s, e, f in block]
            r.events[index:index] = sema
            # All uses take place on another thread, after the main thread's
            # two allocations, to catch accidental per-thread handle maps.
            r.events = [(t+20000 if e in ('entry', 'return') and f[0] in
                         ('orbis_evf_set', 'orbis_osem_post') else t, j+1, e, f)
                        for j, (t, _, e, f) in enumerate(r.events)]
        ok, detail = self.verdict(rs)
        self.assertTrue(ok, detail)

    def test_handle_numeric_collisions_never_rename_other_fields_or_rdx(self):
        rs = self.object_runs()
        for r in rs.values():
            value = next(f[1] for _, _, f in r.rows('return') if f[0] == 'orbis_evf_create')
            # Even if equal to an ID, event bits remain raw ABI data.
            r.events = [(t, s, e, (f[0], f[1], value, *f[3:])
                         if e == 'entry' and f[0] == 'orbis_evf_set' else f)
                        for t, s, e, f in r.events]
        ok, detail = self.verdict(rs)
        self.assertFalse(ok, detail)
        self.assertIn('argument indices differ: [1]', detail)
        rs = self.object_runs()
        for r in rs.values():
            r.events = [(t, s, e, (f[0], f[1], 99, f[3])
                         if e == 'return' and f[0] == 'orbis_evf_create' else f)
                        for t, s, e, f in r.events]
        self.assertIn('preserved-caller-rdx violation', self.verdict(rs)[1])

    def test_unrecorded_ipmi_outputs_and_hid_inputs_fail_closed(self):
        for name, args, message in (
                ('orbis_ipmimgr_call', (0x400, 17, PC, PC+8, 32, 0),
                 'IPMI creation output not recorded'),
                ('orbis_ioctl', (3, 0x80084803, PC, 0, 0, 0),
                 'HID handle input behind pointer not recorded')):
            rs = self.runs()
            for r in rs.values():
                original, r.events = r.events, []
                if name == 'orbis_ipmimgr_call':
                    call(r, name, (2, 0, PC, PC+8, 24, 0))
                call(r, name, args)
                index = next(j for j, row in enumerate(original) if row[2] == 'entry')
                r.events = original[:index] + r.events + original[index:]
                r.events = [(t, j+1, e, f) for j, (t, _, e, f) in enumerate(r.events)]
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn(message, detail)

    def output_runs(self, op=2, *, context=False, consumer=True):
        rs = self.runs()
        for i, r in enumerate(rs.values()):
            original, r.events = r.events, []
            value = 101 + i*37  # authored, unrelated to any capture
            add(r, 'idout', ('-', 'version', 0, 1))
            call(r, 'orbis_ipmimgr_call', (op, 0, PC, PC+8, 24, 0))
            self.output_packet(r, 'orbis_ipmimgr_call', [('kid', 0, value)])
            if context:
                call(r, 'orbis_ipmimgr_call', (0x241, value, PC, PC+8, 48, 0))
                # Deliberately overlap the separate context and KID namespaces.
                self.output_packet(r, 'orbis_ipmimgr_call', [('context', 0, value)])
            if consumer:
                call(r, 'orbis_ipmimgr_call', (0x400, value, PC, PC+8, 32, 0))
            index = next(j for j, row in enumerate(original) if row[2] == 'entry')
            r.events = original[:index] + r.events + original[index:]
            r.events = [(t, j+1, e, f) for j, (t, _, e, f) in enumerate(r.events)]
        return rs

    @staticmethod
    def output_packet(r, name, outputs, tid=None):
        add(r, 'idout', (name, 'begin', 0, 0), tid)
        for field, slot, value in outputs:
            add(r, 'idout', (name, field, slot, value), tid)
        add(r, 'idout', (name, 'end', 0, 0), tid)

    def test_idout_parser_roundtrip_and_malformed_records(self):
        rs = self.output_runs()
        _, parsed, errors = xl._parse(self.out(rs))
        self.assertFalse(errors)
        self.assertEqual(parsed, rs)
        r = xl.Run('xlate_lk_empty', 'native1', 400)
        xl._parse_trace_line(r, '400 10400 3 idout orbis_ipmimgr_call kid 0 0x1234')
        self.assertEqual(r.events[-1][3], ('orbis_ipmimgr_call', 'kid', 0, 0x1234))
        for tail in ('kid 0', 'kid 0 1 extra', 'kid nope 1', 'kid 0 nope', '123 0 1'):
            with self.subTest(tail=tail), self.assertRaises(ValueError):
                xl._parse_trace_line(r, '400 10400 4 idout orbis_ipmimgr_call ' + tail)

    def test_idout_kids_rename_all_creators_and_keep_raw_evidence(self):
        for op in (0, 2, 4):
            rs = self.output_runs(op, context=True)
            before = deepcopy(rs)
            ok, detail = self.verdict(rs)
            self.assertTrue(ok, detail)
            self.assertEqual(rs, before)
            r = rs['xlate_lk_empty', 'native1']
            outputs = [f for _, _, e, f in xl._sony_handle_events(r)[0] if e == 'idout']
            self.assertIn('ipmi#0', [f[3] for f in outputs])
            self.assertIn('ipmi-context#0', [f[3] for f in outputs])

    def test_idout_same_probe_timestamps_keep_return_packet_order(self):
        rs = self.output_runs()
        for r in rs.values():
            stamp = None
            rows = []
            for tid, timestamp, event, fields in r.events:
                if event == 'return':
                    stamp = timestamp
                if event == 'idout' and fields[1] != 'version':
                    timestamp = stamp
                rows.append((tid, timestamp, event, fields))
            r.events = rows
        ok, detail = self.verdict(rs)
        self.assertTrue(ok, detail)

    def test_idout_missing_packet_or_field_still_fails_on_both_natives(self):
        for remove in ('all', 'kid', 'begin', 'end'):
            rs = self.output_runs(consumer=False)
            for r in rs.values():
                r.events = [row for row in r.events if row[2] != 'idout' or
                            remove != 'all' and row[3][1] != remove]
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('output violation', detail)

    def test_idout_wrong_thread_failed_or_unpaired_return_is_rejected(self):
        for mutation in ('thread', 'failed', 'unpaired', 'duplicate', 'late', 'overflow', 'width'):
            rs = self.output_runs()
            for r in rs.values():
                j = next(j for j, row in enumerate(r.events) if row[2] == 'idout' and row[3][1] == 'kid')
                tid, stamp, event, fields = r.events[j]
                if mutation == 'thread':
                    r.events[j] = tid+1, stamp, event, fields
                elif mutation == 'duplicate':
                    r.events.insert(j, r.events[j])
                elif mutation in ('overflow', 'width'):
                    r.events[j] = tid, stamp, event, (fields[0],
                        'overflow' if mutation == 'overflow' else fields[1], 0,
                        0 if mutation == 'overflow' else 1 << 32)
                elif mutation == 'late':
                    # Move the record itself past its packet, not its clock.
                    r.events.append(r.events.pop(j))
                else:
                    j = next(j for j, row in enumerate(r.events) if row[2] == 'return'
                             and row[3][0] == 'orbis_ipmimgr_call')
                    if mutation == 'unpaired':
                        del r.events[j]
                    else:
                        tid, stamp, event, fields = r.events[j]
                        r.events[j] = tid, stamp, event, (*fields[:3], 22)
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('output violation', detail)

    def test_idout_bijection_rejects_unknown_uses_and_duplicate_creations(self):
        for mutation in ('unknown', 'duplicate', 'context-duplicate'):
            rs = self.output_runs(context=True)
            for r in rs.values():
                value = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'kid')
                if mutation == 'unknown':
                    r.events = [(t, s, e, (f[0], f[1], value+1, *f[3:])
                                 if e == 'entry' and f[:2] == ('orbis_ipmimgr_call', 0x400) else f)
                                for t, s, e, f in r.events]
                else:
                    context = mutation == 'context-duplicate'
                    call(r, 'orbis_ipmimgr_call',
                         (0x241 if context else 2, value if context else 0, PC, PC+8, 48, 0))
                    self.output_packet(r, 'orbis_ipmimgr_call',
                                       [('context' if context else 'kid', 0, value)])
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('used before' if mutation == 'unknown' else 'reused', detail)

    def test_idout_mapping_spans_threads_and_control_output_requires_creation(self):
        rs = self.output_runs()
        for r in rs.values():
            value = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'kid')
            # Move only the consuming call to a second observed thread.
            stamp = next(s for _, s, f in r.rows('entry') if f[:2] == ('orbis_ipmimgr_call', 0x400))
            r.events = [(t+20000 if s in (stamp, stamp+1) else t, s, e, f)
                        for t, s, e, f in r.events]
            call(r, 'orbis_ipmimgr_call', (0x201, value, PC, PC+8, 32, 0))
            self.output_packet(r, 'orbis_ipmimgr_call', [('control-kid', 0, value)])
        ok, detail = self.verdict(rs)
        self.assertTrue(ok, detail)
        for r in rs.values():
            r.events = [(t, s, e, (*f[:3], 9999) if e == 'idout' and f[1] == 'control-kid' else f)
                        for t, s, e, f in r.events]
        self.assertIn('output id used before', self.verdict(rs)[1])

    def test_idout_exact_pointer_fields_never_collide_with_pid_normalizer(self):
        for name, args, outputs in (
                ('dynlib_load_prx', (PC, 0, PC+8, 0, 0, 0), [('handle', 0, 1)]),
                ('dynlib_get_info_ex', (1, 0, PC, 0, 0, 0), [('handle', 0, 1), ('tls-index', 0, 2)]),
                ('socketpair', (1, 1, 0, PC, 0, 0), [('fd', 0, 3), ('fd', 1, 4)]),
                ('ksem_init', (PC, 1, 0, 0, 0, 0), [('semid', 0, 3)]),
                ('ksem_open', (PC, PC+8, 0, 0, 0, 0), [('semid', 0, 3)]),
                ('orbis_ioctl', (3, 0xc0288001, PC, 0, 0, 0), [('dmem-token', 0, 0)])):
            rs = self.runs()
            for r in rs.values():
                call(r, name, args)
                self.output_packet(r, name, outputs)
            self.assertTrue(self.verdict(rs)[0], name)
            for r in rs.values():
                r.events = [(t, s, e, (*f[:3], r.pid) if e == 'idout' and f[1] == outputs[0][0] else f)
                            for t, s, e, f in r.events]
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, (name, detail))

    def test_idout_arrays_validate_count_and_keep_exact_ids(self):
        for name in ('dynlib_get_list', 'dynlib_get_list2', 'recvmsg'):
            rs = self.runs()
            for r in rs.values():
                call(r, name, (PC, 4, PC+8, 0, 0, 0))
                field = 'fd' if name == 'recvmsg' else 'handle'
                self.output_packet(r, name, [('count', 0, 2), (field, 0, 7), (field, 1, 8)])
            self.assertTrue(self.verdict(rs)[0], name)
            for r in rs.values():
                r.events = [row for row in r.events if row[2] != 'idout' or row[3][1:3] != (field, 1)]
            self.assertIn('missing/unexpected idout', self.verdict(rs)[1])

    def test_idout_version_requires_packets_for_exact_output_calls(self):
        for name in ('dynlib_load_prx', 'socketpair', 'cpuset', 'thr_self', 'dynlib_get_list'):
            rs = self.runs()
            for r in rs.values():
                add(r, 'idout', ('-', 'version', 0, 1))
                call(r, name, (PC, 4, PC+8, 0, 0, 0))
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('missing idout packet', detail)

    def test_idout_thread_ids_nullable_fields_cpuset_and_lvd(self):
        rs = self.runs()
        for i, r in enumerate(rs.values()):
            call(r, 'thr_self', (PC, 0, 0, 0, 0, 0))
            self.output_packet(r, 'thr_self', [('tid', 0, r.pid+10000)])
            call(r, 'orbis_thr_new', (PC, 104, 0, 0, 0, 0))
            self.output_packet(r, 'orbis_thr_new', [('child-tid', -1, 0), ('parent-tid', -1, 0)])
            value = 70+i*13
            call(r, 'cpuset', (PC, 0, 0, 0, 0, 0))
            self.output_packet(r, 'cpuset', [('cpuset', 0, value)])
            call(r, 'cpuset_getid', (2, 1, (1 << 64)-1, PC, 0, 0))
            self.output_packet(r, 'cpuset_getid', [('cpuset', 0, value)])
            call(r, 'orbis_ioctl', (3, 0xc0286d00, PC, 0, 0, 0))
            self.output_packet(r, 'orbis_ioctl', [('lvd-unit', 0, value)])
        ok, detail = self.verdict(rs)
        self.assertTrue(ok, detail)
        for r in rs.values():
            r.events = [(t, s, e, (*f[:3], 123456) if e == 'idout' and f[1] == 'tid' else f)
                        for t, s, e, f in r.events]
        self.assertIn('thr_self output differs from its own thread identity', self.verdict(rs)[1])

    def test_thread_output_state_word_is_not_renamed_as_a_tid(self):
        image = 'xlate_lk_thr'
        for both_overwritten in (False, True):
            rs = self.runs(image)
            for r in rs.values():
                # The authored child's exit runs before the parent's output
                # read. V3 has no destination pointers linking these writes.
                # kern_thr.c:335 writes the fixed exit-state word, not a TID.
                value = 1 if both_overwritten or r.mode == 'native1' else r.pid + 20000
                self.output_packet(r, 'orbis_thr_new', [
                    ('child-tid', 0, value), ('parent-tid', 0, value)])
                # Let the child lifecycle interleave between return and read.
                packet = r.events[-4:]
                del r.events[-4:]
                index = next(j for j, row in enumerate(r.events)
                             if row[2] == 'return' and row[3][0] == 'orbis_thr_new') + 1
                child_rows = [row for row in r.events if row[0] == r.pid + 20000]
                r.events = [row for row in r.events if row[0] != r.pid + 20000]
                r.events[index:index] = child_rows + packet
                r.events = [(t, j+1, e, f) for j, (t, _, e, f) in enumerate(r.events)]
            before = deepcopy(rs)
            ok, detail = self.verdict(rs, image)
            self.assertFalse(ok, detail)
            self.assertEqual(rs, before)
            self.assertIn('output child-tid TID has no observed thread identity', detail)
            self.assertIn('output parent-tid TID has no observed thread identity', detail)
            self.assertIn('translated differential not evaluated', detail)
            if not both_overwritten:
                self.assertIn('idout orbis_thr_new field child-tid', detail)
                self.assertIn('output fields differ: value', detail)
            self.assertNotIn(str(PC), detail)

    def test_idout_count_overflow_and_version_errors_fail_independently(self):
        for mutation in ('over-limit', 'capacity', 'negative', 'version', 'duplicate-version'):
            rs = self.runs()
            for r in rs.values():
                if 'version' in mutation:
                    add(r, 'idout', ('-', 'version', 0, 1 if mutation == 'duplicate-version' else 3))
                    if mutation == 'duplicate-version':
                        add(r, 'idout', ('-', 'version', 0, 1))
                else:
                    call(r, 'dynlib_get_list', (PC, 1, PC+8, 0, 0, 0))
                    count = {'over-limit': xl.SONY_ID_ARRAY_LIMIT+1, 'capacity': 2, 'negative': -1}[mutation]
                    self.output_packet(r, 'dynlib_get_list', [('count', 0, count)])
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('output violation', detail)

    def test_idout_probe_reads_are_sized_success_only_and_syscall_bounded(self):
        program = xl._sony_id_dtrace()
        self.assertNotIn('copyin', xl.DTRACE)
        for line in program.splitlines():
            if 'copyin' in line:
                if 'idin ' in line:
                    self.assertIn('orbis_ipmimgr_call:entry', line)
                elif 'idwrite ' in line:
                    self.assertIn('kern_umtx_wake:return', line)
                    self.assertIn('arg1 == 0', line)
                else:
                    self.assertIn(':return ', line)
                    self.assertIn('errno == 0', line)
                self.assertNotIn('syscall:orbis::', line)
                self.assertTrue(all(size in ('4', '8') for size in re.findall(r'copyin\([^,]+, (\d+)\)', line)))
        for op in (0, 2, 4):
            self.assertIn(f'(self->xo_a0 & 0xffffffff) == {op}', program)
        self.assertIn('copyin(self->xo_ptr + 0, 4)', program)
        thread_program = '\n'.join(line for line in program.splitlines()
                                   if 'orbis_thr_new:' in line)
        self.assertNotIn('copyin(self->xo_a0 + 48', thread_program)
        self.assertNotIn('copyin(self->xo_a0 + 56', thread_program)
        self.assertIn('->param.child_tid', program)
        self.assertIn('->param.parent_tid', program)
        self.assertIn('idout %s overflow', program)
        self.assertIn('self->xo_active = 0;', program)

    def test_namedobj_ids_remain_exact_even_when_equal_to_pid(self):
        rs = self.object_runs('orbis_namedobj_create', 'orbis_namedobj_delete')
        for r in rs.values():
            value = next(f[1] for _, _, f in r.rows('return') if f[0] == 'orbis_namedobj_create')
            r.events = [(t, s, e, (f[0], r.pid, *f[2:])
                         if e in ('entry', 'return') and f[0] in
                         ('orbis_namedobj_create', 'orbis_namedobj_delete') and f[1] == value else f)
                        for t, s, e, f in r.events]
        ok, detail = self.verdict(rs)
        self.assertFalse(ok, detail)
        self.assertIn('return fields differ: retval[0]', detail)

    def test_budget_fixed_ids_selectors_getters_and_slot_reuse(self):
        for reuse in (False, True):
            rs = self.object_runs('orbis_budget_create', 'orbis_budget_get')
            for r in rs.values():
                value = next(f[1] for _, _, f in r.rows('return')
                             if f[0] == 'orbis_budget_create')
                original, r.events = r.events, []
                call(r, 'orbis_budget_getid', result=value)
                if reuse:
                    call(r, 'orbis_budget_delete', (value, 0, 0, 0, 0, 0))
                call(r, 'orbis_budget_create', (PC, 0, 0, 0, 0, 0), result=value)
                call(r, 'orbis_budget_set', (value, 0, 0, 0, 0, 0))
                for fixed in (0, 1, 2, 3):
                    call(r, 'orbis_budget_getid', result=fixed)
                    call(r, 'orbis_budget_set', (fixed, 0, 0, 0, 0, 0))
                for selector in range(-5, 0):
                    call(r, 'orbis_budget_get', ((1 << 64)+selector, 0, 0, 0, 0, 0),
                         error=3 if selector == -1 else 0)
                index = next(j for j, row in enumerate(original)
                             if row[2] == 'entry' and row[3][0] == 'getpid')
                r.events = original[:index] + r.events + original[index:]
                r.events = [(t, j+1, e, f) for j, (t, _, e, f) in enumerate(r.events)]
            ok, detail = self.verdict(rs)
            self.assertEqual(ok, reuse, detail)
            if not reuse:
                self.assertIn('id reused by another creation', detail)
        r = rs['xlate_lk_empty', 'native2']
        # Same number of creates, different raw slot reuse/alias pattern.
        last = max(j for j, row in enumerate(r.events)
                   if row[2] == 'return' and row[3][0] == 'orbis_budget_create')
        t, s, e, f = r.events[last]
        r.events[last] = (t, s, e, (f[0], 19, *f[2:]))
        self.assertFalse(self.verdict(rs)[0])

    def test_failed_creation_results_and_hid_reuse_remain_checked(self):
        rs = self.object_runs('orbis_ioctl', None)
        for r in rs.values():
            value = next(f[1] for _, _, f in r.rows('return') if f[0] == 'orbis_ioctl')
            r.events = [(t, s, e, (f[0], value, *f[2:])
                         if e == 'return' and f[0] == 'orbis_ioctl' else f)
                        for t, s, e, f in r.events]
        self.assertIn('id reused by another creation', self.verdict(rs)[1])
        rs = self.object_runs(use=None)
        for r in rs.values():
            r.events = [(t, s, e, (f[0], 123, f[2], 12)
                         if e == 'return' and f[0] == 'orbis_evf_create' else f)
                        for t, s, e, f in r.events]
        self.assertTrue(self.verdict(rs)[0])
        r = rs['xlate_lk_empty', 'native2']
        r.events = [(t, s, e, (f[0], 124, *f[2:])
                     if e == 'return' and f[0] == 'orbis_evf_create' else f)
                    for t, s, e, f in r.events]
        self.assertIn('return fields differ: retval[0]', self.verdict(rs)[1])
        for r in rs.values():
            r.events = [(t, s, e, (f[0], r.pid, *f[2:])
                         if e == 'return' and f[0] == 'orbis_evf_create' else f)
                        for t, s, e, f in r.events]
        self.assertIn('return fields differ: retval[0]', self.verdict(rs)[1])

    def test_preservation_applies_to_errors_and_nonzero_primary_results(self):
        for slot in (1, 3):
            rs = self.rdx_runs()
            for r in rs.values():
                r.events = [(t, s, e, tuple(22 if j == slot else v for j, v in enumerate(f))
                             if e == 'return' and f[0] == 'dynlib_get_proc_param' else f)
                            for t, s, e, f in r.events]
            self.assertTrue(self.verdict(rs)[0])

    def test_other_fields_remain_strict(self):
        for mode in ('native2', 'xlate'):
            for event, slot, value, diagnostic in (
                    ('entry', 1, PC+16, 'argument indices differ: [0]'),
                    ('entry', 2, PC+16, 'argument indices differ: [1]'),
                    ('entry', 3, 1, 'argument indices differ: [2]'),
                    ('return', 1, 1, 'return fields differ: retval[0]'),
                    ('return', 3, 14, 'return fields differ: errno')):
                with self.subTest(mode=mode, event=event, slot=slot):
                    rs = self.rdx_runs()
                    r = rs['xlate_lk_empty', mode]
                    r.events = [(t, s, e, tuple(value if j == slot else v for j, v in enumerate(f))
                                 if e == event and f[0] == 'dynlib_get_proc_param' else f)
                                for t, s, e, f in r.events]
                    ok, detail = self.verdict(rs)
                    self.assertFalse(ok)
                    self.assertIn(diagnostic, detail)
                    self.assertEqual('calibration:' in detail, mode == 'native2')

    def test_all_second_result_writers_compare_across_runs(self):
        self.assertEqual(xl.SONY_RETVAL1_WRITERS, {
            'orbis_fork', 'orbis_vfork', 'orbis_rfork', 'compat10.pipe', 'kmq_timedreceive'})
        for name in xl.SONY_RETVAL1_WRITERS:
            for error in (0, 14):
                with self.subTest(name=name, error=error):
                    rs = self.rdx_runs(name=name)
                    for r in rs.values():
                        r.events = [(t, s, e, (f[0], f[1], f[2], error)
                                     if e == 'return' and f[0] == name else f)
                                    for t, s, e, f in r.events]
                    ok, detail = self.verdict(rs)
                    self.assertFalse(ok)
                    self.assertIn('return fields differ: retval[1]', detail)
                    self.assertNotIn('preserved-caller-rdx violation', detail)
                    # A genuine second result need not equal input RDX.
                    for r in rs.values():
                        r.events = [(t, s, e, (f[0], f[1], 42, f[3])
                                     if e == 'return' and f[0] == name else f)
                                    for t, s, e, f in r.events]
                    self.assertTrue(self.verdict(rs)[0])

    def test_preservation_is_checked_even_when_all_runs_have_same_wrong_rdx(self):
        rs = self.runs()
        for r in rs.values():
            r.events = [(t, s, e, (f[0], f[1], 0x4444, f[3])
                         if e == 'return' and f[0] == 'getpid' else f) for t, s, e, f in r.events]
        ok, detail = self.verdict(rs)
        self.assertFalse(ok)
        self.assertIn('calibration:', detail)
        self.assertIn('preserved-caller-rdx violation for getpid', detail)
        self.assertNotIn(str(0x4444), detail)

    def test_preservation_pairs_threads_and_repeated_invocations(self):
        rs = self.runs('xlate_lk_thr')
        r = rs['xlate_lk_thr', 'native2']
        # Interleave two getpid calls; only T1's second call breaks RDX.
        for tid, rdx in ((r.pid+10000, 11), (r.pid+20000, 22)):
            add(r, 'entry', ('getpid', 0, 0, 0, 0, 0, 0, rdx), tid)
        for tid, rdx in ((r.pid+20000, 22), (r.pid+10000, 11)):
            add(r, 'return', ('getpid', r.pid, rdx, 0), tid)
        add(r, 'entry', ('getpid', 0, 0, 0, 0, 0, 0, 33), r.pid+20000)
        add(r, 'return', ('getpid', r.pid, 22, 0), r.pid+20000)
        failures = xl._sony_rdx_events(r)[1]
        self.assertEqual(len(failures), 1)
        self.assertIn('native2 T1 record', failures[0])

    def test_missing_entry_and_terminal_thr_exit_preservation_cannot_be_hidden(self):
        for terminal in (False, True):
            rs = self.runs('xlate_lk_thr')
            r = rs['xlate_lk_thr', 'xlate']
            if terminal:
                r.events = [(t, s, e, (f[0], f[1], 99, f[3])
                             if e == 'return' and f[0] == 'thr_exit' else f)
                            for t, s, e, f in r.events]
            else:
                r.events = [row for row in r.events if not (
                    row[2] == 'entry' and row[3][0] == 'getpid')]
            ok, detail = self.verdict(rs, 'xlate_lk_thr')
            self.assertFalse(ok)
            self.assertIn('preserved-caller-rdx violation', detail)
            if not terminal:
                self.assertIn('missing matching syscall entry', detail)

    def test_legacy_captures_name_every_unavailable_rdx_exclusion(self):
        for name in ('dynlib_get_proc_param', 'dynlib_get_info', 'close', 'orbis_mprotect', '#635'):
            with self.subTest(name=name):
                rs = self.rdx_runs(name=name, legacy=True)
                ok, detail = self.verdict(rs)
                self.assertFalse(ok, detail)
                self.assertIn('legacy-entry-rdx-unavailable: PASS forbidden for', detail)
                self.assertIn(name + ' (1)', detail)
                self.assertIn('raw entry RDX absent; no lossless arg2', detail)
        calls = xl._sony_legacy_rdx_calls()
        self.assertIn('write', calls)
        self.assertIn('dynlib_dlsym', calls)
        self.assertNotIn('dynlib_get_proc_param', calls)
        self.assertNotIn('orbis_mprotect', calls)  # typed int arg2 loses the upper bits

    def test_legacy_lossless_arg2_checks_preservation_even_on_errors(self):
        rs = self.runs()
        r = rs['xlate_lk_empty', 'native2']
        r.events = [(t, s, e, f[:7] if e == 'entry' else
                     (f[0], f[1], f[2]+1, f[3]) if e == 'return' and f[0] == 'write' else f)
                    for t, s, e, f in r.events]
        ok, detail = self.verdict(rs)
        self.assertFalse(ok)
        self.assertIn('preserved-caller-rdx violation for write', detail)

    def test_review_corrupted_secondary_with_no_raw_entry_rdx_cannot_pass(self):
        for all_legacy in (False, True):
            rs = self.rdx_runs(legacy=all_legacy)
            r = rs['xlate_lk_empty', 'xlate']
            r.events = [(t, s, e, f[:7] if e == 'entry' and f[0] == 'dynlib_get_proc_param' else
                         (f[0], f[1], 0xabcdef, f[3])
                         if e == 'return' and f[0] == 'dynlib_get_proc_param' else f)
                        for t, s, e, f in r.events]
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('legacy-entry-rdx-unavailable', detail)
            self.assertIn('PASS forbidden', detail)
            self.assertEqual('calibration:' in detail, all_legacy)

    def test_identity_input_and_write_parser_preserves_private_raw_records(self):
        r = xl.Run('xlate_lk_empty', 'native1', 400)
        for event, tail in (('idin', 'orbis_ipmimgr_call context 0 0x123'),
                            ('idwrite', 'thr_exit state 0x400240 1')):
            xl._parse_trace_line(r, f'400 10400 3 {event} {tail}')
            self.assertEqual(r.events[-1][2], event)
            for bad in ('', tail + ' 9', tail.replace(' 0x', ' bad! ')):
                with self.assertRaises(ValueError):
                    xl._parse_trace_line(r, f'400 10400 3 {event} {bad}')

    def context_use(self, r, op, kid, context, error=0):
        call(r, 'orbis_ipmimgr_call', (op, kid, PC, PC+8, 40, 0), error=error)
        # Same probe timestamp is valid; entry must precede its input read.
        t, stamp, _, _ = r.events[-2]
        r.events.insert(-1, (t, stamp, 'idin',
                            ('orbis_ipmimgr_call', 'context', 0, context)))

    def test_ipmi_context_consumers_require_inputs_and_creation_on_each_run(self):
        for op in xl.SONY_IPMI_CONTEXT_INPUTS:
            for mutation in ('valid', 'missing', 'unknown', 'duplicate', 'failed-unknown'):
                with self.subTest(op=op, mutation=mutation):
                    rs = self.output_runs(context=True)
                    for r in rs.values():
                        value = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'context')
                        self.context_use(r, op, value, value if mutation not in (
                            'unknown', 'failed-unknown') else 99999,
                            error=2 if mutation == 'failed-unknown' else 0)
                        if mutation == 'missing':
                            r.events = [row for row in r.events if row[2] != 'idin']
                        elif mutation == 'duplicate':
                            r.events.insert(-1, r.events[-2])
                    ok, detail = self.verdict(rs)
                    self.assertEqual(ok, mutation == 'valid', detail)

    def test_review_ipmi_444_without_context_creation_cannot_pass(self):
        for recorded in (False, True):
            rs = self.output_runs()
            for r in rs.values():
                kid = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'kid')
                self.context_use(r, 0x444, kid, 91)
                if not recorded:
                    r.events = [row for row in r.events if row[2] != 'idin']
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn('IPMI context', detail)

    def test_cpuset_setid_renames_argument_two_and_requires_creation(self):
        for mutation in ('valid', 'unknown', 'failed-create', 'wrong-later-use'):
            rs = self.runs()
            for i, r in enumerate(rs.values()):
                value = 70 + i*13
                call(r, 'cpuset', (PC, 0, 0, 0, 0, 0), error=1 if mutation == 'failed-create' else 0)
                if mutation != 'failed-create':
                    self.output_packet(r, 'cpuset', [('cpuset', 0, value)])
                call(r, 'cpuset_setid', (2, 0, 999 if mutation == 'unknown' else value, 0, 0, 0))
                if mutation == 'wrong-later-use':
                    call(r, 'cpuset_setid', (2, 0, value+1, 0, 0, 0))
            ok, detail = self.verdict(rs)
            self.assertEqual(ok, mutation == 'valid', detail)
            if mutation != 'valid':
                self.assertIn('cpuset_setid id used before observed creation', detail)

    def test_global_tid_outputs_and_all_consumers_share_a_bijection(self):
        rs = self.runs()
        for i, r in enumerate(rs.values()):
            value = 200100 + i*700  # a global TID with no stream of its own
            call(r, 'orbis_thr_new', (PC, 104, 0, 0, 0, 0))
            self.output_packet(r, 'orbis_thr_new', [
                ('child-tid', 0, value), ('parent-tid', 0, value)])
            for name, args in (('orbis_thr_kill', (value, 0, 0, 0, 0, 0)),
                               ('thr_kill', (value, 0, 0, 0, 0, 0)),
                               ('thr_wake', (value, 0, 0, 0, 0, 0)),
                               ('orbis_thr_set_name', (value, PC, 0, 0, 0, 0)),
                               ('orbis_thr_get_name', (value, PC, 0, 0, 0, 0)),
                               ('orbis_thr_suspend_ucontext', (value, 0, 0, 0, 0, 0)),
                               ('orbis_thr_resume_ucontext', (value, 0, 0, 0, 0, 0)),
                               ('orbis_thr_get_ucontext', (value, PC, 0, 0, 0, 0)),
                               ('orbis_rtprio_thread', (0, value, PC, 0, 0, 0)),
                               ('rtprio_thread', (0, value, PC, 0, 0, 0))):
                call(r, name, args)
            for width in (32, 64):
                call(r, '_umtx_op', (PC, 4, 0, 0, 0, 0))
                t, stamp, _, _ = r.events[-2]
                r.events.insert(-1, (t, stamp, 'idin',
                    ('_umtx_op', f'owner{width}', 0, value | (1 << (width-1)))))
        before = deepcopy(rs)
        ok, detail = self.verdict(rs)
        self.assertTrue(ok, detail)
        self.assertEqual(rs, before)
        for r in rs.values():
            call(r, 'thr_wake', (999999, 0, 0, 0, 0, 0))
        self.assertIn('TID used before observed identity', self.verdict(rs)[1])

    def test_cpuset_provider_tid_and_tidpid_selectors_validate_identity(self):
        for name in ('cpuset_getid', 'cpuset_getaffinity', 'orbis_cpuset_setaffinity'):
            for which in (1, 9):
                for known in (False, True):
                    with self.subTest(name=name, which=which, known=known):
                        rs = self.runs()
                        for i, r in enumerate(rs.values()):
                            value = 200100+i*700
                            if known:
                                call(r, 'orbis_thr_new', (PC, 104, 0, 0, 0, 0))
                                self.output_packet(r, 'orbis_thr_new', [
                                    ('child-tid', 0, value), ('parent-tid', 0, value)])
                            call(r, name, (2, which, value, 8, PC, 0), error=3)
                        ok, detail = self.verdict(rs)
                        self.assertEqual(ok, known, detail)
                        if not known:
                            self.assertIn('TID used before observed identity', detail)

    def test_cpuset_tidpid_low_pid_and_other_selector_are_not_tid_uses(self):
        for which, value in ((9, 700), (10, 200100)):
            rs = self.runs()
            for r in rs.values():
                call(r, 'orbis_cpuset_setaffinity', (2, which, value, 8, PC, 0), error=3)
                events, failures = xl._sony_handle_events(r)
                self.assertFalse(failures, failures)
                entry = next(f for _, _, e, f in events
                             if e == 'entry' and f[0] == 'orbis_cpuset_setaffinity')
                self.assertEqual(entry[3], value)
            self.assertTrue(self.verdict(rs)[0])

    def test_tid_fixed_selectors_are_syscall_specific(self):
        for value in (-1, (1 << 64)-1):
            for name in ('orbis_thr_set_name', 'orbis_thr_kill', 'thr_kill', 'thr_kill2',
                         'thr_wake', 'thr_set_name', 'orbis_thr_get_ucontext'):
                with self.subTest(name=name, value=value):
                    rs = self.runs()
                    for r in rs.values():
                        args = (0, value, 0, 0, 0, 0) if name == 'thr_kill2' else (value, PC, 0, 0, 0, 0)
                        call(r, name, args)
                    ok, detail = self.verdict(rs)
                    self.assertEqual(ok, name in ('orbis_thr_set_name', 'orbis_thr_kill',
                                                  'thr_kill', 'thr_kill2'), detail)
                    if not ok:
                        self.assertIn('TID used before observed identity', detail)

    def origin_runs(self, overwritten=True):
        rs = self.runs()
        for i, r in enumerate(rs.values()):
            value, dest = 200100+i*700, PC+32
            add(r, 'idout', ('-', 'version', 0, 2))
            call(r, 'orbis_thr_new', (PC, 104, 0, 0, 0, 0))
            birth_stamp = r.events[-2][1] * 10 + 1
            def exit_child():
                add(r, 'entry', ('thr_exit', dest, 0, 0, 0, 0, 0), value)
                add(r, 'idwrite', ('thr_exit', 'state', dest, 1), value)
            if overwritten and r.mode == 'native1':
                exit_child()
            self.output_packet(r, 'orbis_thr_new', [
                ('created-tid', 0, value), ('creation-stamp', 0, birth_stamp),
                ('child-tid-destination', 0, dest),
                ('parent-tid-destination', 0, dest),
                ('child-tid', 0, 1 if overwritten and r.mode == 'native1' else value),
                ('parent-tid', 0, 1 if overwritten and r.mode == 'native1' else value)])
            if not overwritten or r.mode != 'native1':
                exit_child()
            r.events = [(t, s*10, e, f) for t, s, e, f in r.events]
        return rs

    def test_thread_creation_child_before_parent_return_passes(self):
        rs = self.origin_runs()
        r = rs['xlate_lk_empty', 'native1']
        # The source guarantees initialization before child activity, not
        # an ordering between the two threads' syscall return probes.
        child = [row for row in r.events if row[0] != r.pid+10000]
        r.events = [row for row in r.events if row[0] == r.pid+10000]
        ret = next(i for i, row in enumerate(r.events)
                   if row[2] == 'return' and row[3][0] == 'orbis_thr_new')
        r.events[ret:ret] = child
        before = deepcopy(rs)
        ok, detail = self.verdict(rs)
        self.assertTrue(ok, detail)
        self.assertEqual(rs, before)

    def test_thread_creation_timestamps_do_not_define_causality(self):
        # Even the creator can migrate CPUs between entry and initialization.
        # Neither the callback stamp nor any header clock supplies an HB edge.
        for stamp in (1, 20, (1 << 63)-1):
            rs = self.origin_runs(False)
            for r in rs.values():
                r.events = [(t, 1 if t != r.pid+10000 else 100000-s, e,
                             (*f[:3], stamp) if e == 'idout' and f[1] == 'creation-stamp' else f)
                            for t, s, e, f in r.events]
            before = deepcopy(rs)
            ok, detail = self.verdict(rs)
            self.assertTrue(ok, detail)
            self.assertEqual(rs, before)

    def test_thread_creation_still_requires_parent_success(self):
        rs = self.origin_runs(False)
        for r in rs.values():
            r.events = [(t, s, e, (*f[:3], 14)
                         if e == 'return' and f[0] == 'orbis_thr_new' else f)
                        for t, s, e, f in r.events]
        self.assertIn('idout without matching successful return', self.verdict(rs)[1])

    def test_thread_creation_parent_requires_recorded_tid_output_before_use(self):
        for child_output, parent_output in ((False, False), (True, False),
                                            (False, True), (True, True)):
            for use in (False, True):
                with self.subTest(child_output=child_output, parent_output=parent_output,
                                  use=use):
                    rs = self.origin_runs(False)
                    for r in rs.values():
                        birth = next(f[3] for _, _, f in r.rows('idout')
                                     if f[1] == 'created-tid')
                        for field, present in (('child-tid', child_output),
                                               ('parent-tid', parent_output)):
                            if not present:
                                r.events = [(t, s, e, (f[0], f[1], -1, 0)
                                             if e == 'idout' and f[1] == field else
                                             (*f[:3], 0) if e == 'idout' and
                                             f[1] == field+'-destination' else f)
                                            for t, s, e, f in r.events]
                        if use:
                            call(r, 'thr_wake', (birth, 0, 0, 0, 0, 0))
                    ok, detail = self.verdict(rs)
                    self.assertEqual(ok, not use or child_output or parent_output, detail)
                    if not ok:
                        self.assertIn('TID use lacks recorded happens-before path', detail)

    def test_thread_creation_unproven_transfer_fails_regardless_of_clocks(self):
        for use in ('direct', 'cpuset', 'owner'):
            for clock in (1, (1 << 63)-1):
                with self.subTest(use=use, clock=clock):
                    rs = self.origin_runs(False)
                    for r in rs.values():
                        birth = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'created-tid')
                        observer = r.pid+30000
                        name, args = {
                            'direct': ('thr_wake', (birth, 0, 0, 0, 0, 0)),
                            'cpuset': ('orbis_cpuset_setaffinity', (0, 9, birth, 0, PC, 0)),
                            'owner': ('_umtx_op', (PC, 4, 0, 0, 0, 0)),
                        }[use]
                        r.events += [(observer, clock, 'entry', (name, *args, args[2]))]
                        if use == 'owner':
                            r.events.append((observer, clock, 'idin', (name, 'owner32', 0, birth)))
                        r.events.append((observer, clock, 'return', (name, 0, args[2], 0)))
                    self.assertIn('TID use lacks recorded happens-before path', self.verdict(rs)[1])

    def test_thread_creation_parent_and_child_learning_use_own_record_order(self):
        for user in ('parent', 'child'):
            for learned in (False, True):
                with self.subTest(user=user, learned=learned):
                    rs = self.origin_runs(False)
                    for r in rs.values():
                        birth = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'created-tid')
                        tid = r.pid+10000 if user == 'parent' else birth
                        use = (tid, 1, 'entry', ('thr_wake', birth, 0, 0, 0, 0, 0, 0))
                        ret = (tid, 1, 'return', ('thr_wake', 0, 0, 0))
                        if user == 'parent':
                            pos = next(i for i, row in enumerate(r.events)
                                       if row[2] == ('idout' if learned else 'entry')
                                       and row[3][0] == 'orbis_thr_new')
                            if learned:
                                pos = next(i for i, row in enumerate(r.events[pos:], pos)
                                           if row[2] == 'idout' and row[3][1] == 'end') + 1
                            r.events[pos:pos] = [use, ret]
                        else:
                            pos = next(i for i, row in enumerate(r.events) if row[0] == birth)
                            packet = [(birth, 1, 'entry', ('thr_self', PC, 0, 0, 0, 0, 0, 0)),
                                      (birth, 1, 'return', ('thr_self', 0, 0, 0)),
                                      (birth, 1, 'idout', ('thr_self', 'begin', 0, 0)),
                                      (birth, 1, 'idout', ('thr_self', 'tid', 0, birth)),
                                      (birth, 1, 'idout', ('thr_self', 'end', 0, 0))]
                            r.events[pos:pos] = packet+[use, ret] if learned else [use, ret]+packet
                    ok, detail = self.verdict(rs)
                    self.assertEqual(ok, learned, detail)
                    if not learned:
                        self.assertIn('TID use lacks recorded happens-before path', detail)

    def test_thread_cpu_buffer_interleaving_does_not_order_tid_or_exit_evidence(self):
        rs = self.origin_runs()
        before = deepcopy(rs)
        for r in rs.values():
            child = [row for row in r.events if row[0] != r.pid+10000]
            parent = [row for row in r.events if row[0] == r.pid+10000]
            r.events = child+parent if r.mode == 'native2' else parent+child
        ok, detail = self.verdict(rs)
        self.assertTrue(ok, detail)
        for key, r in rs.items():
            self.assertEqual(xl._sony_signature(r), xl._sony_signature(before[key]))

    def test_thread_exit_transition_needs_original_tid_destination_and_write(self):
        for mutation in ('valid', 'missing-write', 'wrong-destination', 'wrong-word',
                         'wrong-tid', 'missing-origin', 'late-write', 'duplicate-write',
                         'invalid-stamp', 'null-destination', 'reverted-output'):
            rs = self.origin_runs()
            for r in rs.values():
                if mutation == 'missing-write':
                    r.events = [row for row in r.events if row[2] != 'idwrite']
                elif mutation in ('wrong-destination', 'wrong-word'):
                    r.events = [(t, s, e, (f[0], f[1], PC+40 if mutation == 'wrong-destination' else f[2],
                                          9 if mutation == 'wrong-word' else f[3]) if e == 'idwrite' else f)
                                for t, s, e, f in r.events]
                elif mutation == 'wrong-tid':
                    r.events = [(t, s, e, (*f[:3], 900000) if e == 'idout' and f[1] == 'created-tid' else f)
                                for t, s, e, f in r.events]
                elif mutation == 'reverted-output':
                    birth = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'created-tid')
                    r.events = [(t, s, e, (*f[:3], birth) if e == 'idout' and f[1] == 'parent-tid' else f)
                                for t, s, e, f in r.events]
                elif mutation in ('invalid-stamp', 'null-destination'):
                    field = 'creation-stamp' if mutation == 'invalid-stamp' else 'child-tid-destination'
                    r.events = [(t, s, e, (*f[:3], 0) if e == 'idout' and f[1] == field else f)
                                for t, s, e, f in r.events]
                elif mutation == 'missing-origin':
                    r.events = [row for row in r.events if not (row[2] == 'idout' and row[3][1] == 'created-tid')]
                elif mutation == 'late-write':
                    r.events = [row for row in r.events if row[2] != 'idwrite'] + [
                        (t, max(s for _, s, _, _ in r.events)+1, e, f)
                        for t, s, e, f in r.events if e == 'idwrite']
                elif mutation == 'duplicate-write':
                    row = next(row for row in r.events if row[2] == 'idwrite')
                    r.events.insert(r.events.index(row)+1, row)
            ok, detail = self.verdict(rs)
            self.assertEqual(ok, mutation in ('valid', 'late-write'), detail)

    def test_thread_origin_capture_is_before_runnable_and_missing_probes_fail(self):
        program = xl._sony_id_dtrace()
        for callback in ('sce_thr_init', 'sce_thr_adopt_init'):
            self.assertIn(f'fbt::{callback}:entry', program)
            self.assertIn(f'fbt::{callback}:return', program)
        self.assertIn('self->xo_birth == 0', program)
        self.assertIn('idwrite thr_exit state', program)
        self.assertIn('arg2 == 2147483647 && arg3 == 0', program)
        for op, offset in xl.SONY_IPMI_CONTEXT_INPUTS.items():
            line = next(line for line in program.splitlines() if 'idin ' in line and f'== {op}/' in line)
            self.assertIn(f'copyin(arg3 + {offset}, 4)', line)

    def test_return_diagnostics_separate_native_calibration_from_translated_stop(self):
        for mode in ('native2', 'xlate'):
            with self.subTest(mode=mode):
                rs = self.runs()
                self.stop(rs)
                r = rs['xlate_lk_empty', mode]
                r.events = [(t, s, e, (f[0], f[1], 0x4444, f[3])
                             if e == 'return' and f[0] == 'getpid' else f) for t, s, e, f in r.events]
                private = []
                ok, detail = self.verdict(rs, private_details=private)
                self.assertFalse(ok)
                self.assertIn('stop class LIFT; status 70', detail)
                self.assertIn(f'{mode} T0 record 1: preserved-caller-rdx violation for getpid', detail)
                self.assertIn('return fields differ: retval[1]', detail)
                self.assertNotIn('0x4444', detail)
                self.assertNotIn(str(0x4444), detail)
                self.assertIn(str(0x4444), private[0])
                if mode == 'native2':
                    self.assertIn('native1 vs native2 failed; translated differential not evaluated', detail)
                    self.assertNotIn('T0 common prefix', detail)
                else:
                    self.assertNotIn('calibration:', detail)
                    self.assertIn('T0 common prefix', detail)

    def test_span_proof_exact_tunables_pin_flags_and_stats(self):
        for lower in (0, 1):
            rs = self.runs()
            r = rs['xlate_lk_empty', 'xlate']
            r.events = [(t, s, e, (5, (1 << 47)-lower*0x1000, f[2], f[3])
                         if e == 'xi report' and f[0] == 5 else f) for t, s, e, f in r.events]
            self.assertTrue(xl.sony_verdict(self.out(rs, f'0 {lower}'), 'xlate_lk_empty')[0])
        for layout in ('0 0', '1 1', None, '0 2'):
            self.assertFalse(xl.sony_verdict(self.out(self.runs(), layout), 'xlate_lk_empty')[0])
        for field in (2, 3):
            rs = self.runs()
            r = rs['xlate_lk_empty', 'xlate']
            r.events = [(t, s, e, tuple(123 if i == field else value for i, value in enumerate(f))
                         if e == 'xi report' and f[0] == 5 else f) for t, s, e, f in r.events]
            self.assertFalse(self.verdict(rs)[0])
        rs = self.runs()
        r = rs['xlate_lk_empty', 'xlate']
        r.events = [row for row in r.events if not (row[2] == 'xi report' and row[3][0] == 7)]
        self.assertFalse(self.verdict(rs)[0])

    def test_stops_show_progress_without_lift_bytes_or_rip(self):
        for kind in ('LIFT', 'REFUSED', 'CONTAINED', 'TRAP'):
            rs = self.runs()
            self.stop(rs, kind=kind)
            ok, detail = self.verdict(rs)
            self.assertFalse(ok, detail)
            self.assertIn(kind, detail)
            self.assertIn('T0 common prefix 2/5; marker reached: no', detail)
            for secret in (0x123abc, 0xdeadbeef, 0xcafebabe):
                self.assertNotIn(str(secret), detail)
                self.assertNotIn(f'{secret:x}', detail)
            if kind == 'LIFT':
                self.assertIn('EXIT UNKNOWN_INSN', detail)
                self.assertIn('LIFT count 1', detail)
                self.assertIn('report record', detail)
        rs = self.runs()
        rs['xlate_lk_empty', 'xlate'].native['execve'] = 1
        ok, detail = self.verdict(rs)
        self.assertFalse(ok)
        self.assertIn('unlisted native call', detail)
        self.assertIn('T0 common prefix 5/5', detail)

    def test_init_and_exit_stops_name_class_without_payloads(self):
        for number, name in ((1, 'REGISTER'), (2, 'START'), (3, 'MAP'), (4, 'BAND'), (5, 'SPAN')):
            with self.subTest(init=name):
                rs = self.runs()
                r = self.stop(rs, kind='INIT')
                add(r, 'xi report', (2, number, 0x123abc, 0xdeadbeef))
                # Early INIT may precede registration and CONFIG entirely.
                if number == 1:
                    r.events = [e for e in r.events if e[2] != 'xi register-process'
                                and not (e[2] == 'xi report' and e[3][0] == 5)]
                ok, detail = self.verdict(rs)
                self.assertFalse(ok)
                self.assertIn('stop class INIT; status 70', detail)
                self.assertIn(f'INIT {name}; INIT count 1', detail)
                self.assertIn('LIFT count 0', detail)
                self.assertIn('T0 common prefix 2/5; marker reached: no', detail)
                for value in (0x123abc, 0xdeadbeef):
                    self.assertNotIn(str(value), detail)
                    self.assertNotIn(f'{value:x}', detail)
        rs = self.runs()
        r = self.stop(rs, kind='EXIT')
        add(r, 'xi report', (1, 2, 0x123abc, 0xdeadbeef))
        ok, detail = self.verdict(rs)
        self.assertFalse(ok)
        self.assertIn('stop class EXIT; status 70; EXIT UNMAPPED; LIFT count 0', detail)

    def test_harness_parse_failure_names_safe_reason_and_retains_private_error(self):
        out = self.out(self.runs())
        for malformed, reason in (
                (out.split('xl-dtrace-rc=')[0], 'missing dtrace status'),
                (out.replace('XL-TRACE-END', ''), 'expected one trace marker pair'),
                (out.replace('XL-READY', '0x123abc secret'), 'trace missing ready line'),
                (out.replace('XL-READY', 'XL-READY\n0x123abc secret'), 'malformed trace/run evidence')):
            with self.subTest(reason=reason):
                private = []
                ok, detail = xl.sony_verdict(malformed, 'xlate_lk_empty', private_details=private)
                self.assertFalse(ok)
                self.assertIn('stop class HARNESS_PARSE: ' + reason, detail)
                self.assertNotIn('123abc', detail)
                self.assertNotIn('secret', detail)
                self.assertTrue(private)
        rs = self.runs()
        self.stop(rs)
        malformed = self.out(rs).replace('4 1194684 3735928559 3405691582', '4 1194684 3735928559')
        private = []
        ok, detail = xl.sony_verdict(malformed, 'xlate_lk_empty', private_details=private)
        self.assertFalse(ok)
        self.assertIn('xlate evidence; stop class HARNESS_PARSE', detail)
        self.assertNotIn('3735928559', detail)
        self.assertIn('3735928559', private[0])

    def test_panic_and_stop_before_config_or_native_calibration_are_visible(self):
        rs = self.runs()
        r = self.stop(rs, kind='PANIC')
        add(r, 'xi report', (3, 0x123abc, 0xdeadbeef, 0xcafebabe))
        r.events = [row for row in r.events if row[2] != 'xi register-process'
                    and not (row[2] == 'xi report' and row[3][0] == 5)]
        ok, detail = self.verdict(rs)
        self.assertFalse(ok)
        self.assertIn('stop class PANIC; status 70', detail)
        self.assertIn('PANIC count 1; CONFIG count 0', detail)
        for value in (0x123abc, 0xdeadbeef, 0xcafebabe):
            self.assertNotIn(str(value), detail)
            self.assertNotIn(f'{value:x}', detail)

        rs = self.runs()
        self.stop(rs)
        n2 = rs['xlate_lk_empty', 'native2']
        n2.events = [row for row in n2.events if not (row[2] == 'entry' and row[3][0] == 'write')]
        ok, detail = self.verdict(rs)
        self.assertFalse(ok)
        self.assertIn('stop class LIFT; status 70', detail)
        self.assertIn('CONFIG count 1', detail)
        self.assertIn('calibration: T0 record 2', detail)

    def test_only_terminal_successful_child_thr_exit_returns_are_removed(self):
        image = 'xlate_lk_thr'
        self.assertTrue(self.verdict(self.runs(image), image)[0])
        for bad in ('error', 'nonterminal', 'main'):
            rs = self.runs(image)
            r = rs[image, 'xlate']
            index = next(i for i, row in enumerate(r.events) if row[2:] == ('return', ('thr_exit', 0, 0, 0)))
            t, s, e, f = r.events[index]
            if bad == 'error':
                r.events[index] = (t, s, e, ('thr_exit', 0, 0, 22))
            elif bad == 'main':
                r.events[index] = (r.pid+10000, s, e, f)
            else:
                add(r, 'entry', ('getpid', 0, 0, 0, 0, 0, 0), t)
            self.assertFalse(self.verdict(rs, image)[0])

    def test_sony_mmap_returns_are_independent_census_evidence(self):
        for image in xl.M2T1_IMAGES:
            for change in ('none', 'missing', 'outside', 'low-count', 'high-count', 'native'):
                with self.subTest(image=image, change=change):
                    rs = self.runs(image)
                    r = rs[image, 'xlate']
                    del r.native['mmap']
                    if change == 'missing':
                        r.events = [row for row in r.events if row[2] != 'mmap']
                    elif change == 'outside':
                        add(r, 'mmap', (PC, 0))
                    elif change in ('low-count', 'high-count'):
                        r.native['mmap'] = 1 if change == 'low-count' else 3
                    elif change == 'native':
                        add(rs[image, 'native1'], 'mmap', (PC, 0))
                    before = deepcopy(rs)
                    ok, detail = self.verdict(rs, image)
                    self.assertEqual(ok, change == 'none', detail)
                    self.assertEqual(rs, before)

    def join_runs(self, waits=1):
        """Authored identities/addresses; creation output and exit word differ."""
        image = 'xlate_lk_thr'
        rs = {}
        for i, r in enumerate(self.runs().values()):
            r.fixture, r.status = image, 0
            marker = next(j for j, row in enumerate(r.events)
                          if row[2] == 'entry' and row[3][0] == 'write')
            tail, r.events = r.events[marker:], r.events[:marker]
            child = 200100 + i*700
            add(r, 'idout', ('-', 'version', 0, 2))
            call(r, 'orbis_thr_new', (PC, 104, 0, 0, 0, 0))
            self.output_packet(r, 'orbis_thr_new', [
                ('created-tid', 0, child), ('creation-stamp', 0, 1),
                ('child-tid-destination', 0, PC+32),
                ('parent-tid-destination', 0, PC+32),
                ('child-tid', 0, child), ('parent-tid', 0, child)])
            if r.mode == 'xlate':
                for _ in range(waits):
                    call(r, 'orbis_umtx_op', (PC+64, 2, child, 0, 0, 0))
            add(r, 'entry', ('thr_exit', PC+64, 0, 0, 0, 0, 0), child)
            add(r, 'idwrite', ('thr_exit', 'state', PC+64, 1), child)
            if r.mode == 'xlate':
                add(r, 'return', ('thr_exit', 0, 0, 0), child)
            r.events += tail
            r.events = [(t, j+1, e, (f[0], 0, *f[2:]) if e == 'entry' and f[0] == '_exit'
                         else (0,) if e == 'exit' else f)
                        for j, (t, _, e, f) in enumerate(r.events)]
            rs[image, r.mode] = r
        return rs

    def test_join_normalization_is_named_and_keeps_raw_evidence(self):
        image = 'xlate_lk_thr'
        for waits in (1, 3):
            rs = self.join_runs(waits)
            before = deepcopy(rs)
            with patch.dict(xl.SONY_JOIN_NORMALIZATION, {}, clear=True):
                self.assertFalse(self.verdict(rs, image)[0])
            ok, detail = self.verdict(rs, image, empty_green=True)
            self.assertTrue(ok, detail)
            self.assertIn('join normalization: join-exit-word-wait-v6d', detail)
            self.assertEqual(rs, before)
            # Native calibration can have the same optional timing variability.
            r = rs[image, 'native2']
            marker = next(i for i, row in enumerate(r.events)
                          if row[2] == 'entry' and row[3][0] == 'write')
            child = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'created-tid')
            tail, r.events = r.events[marker:], r.events[:marker]
            call(r, 'orbis_umtx_op', (PC+64, 2, child, 0, 0, 0))
            r.events += tail
            r.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(r.events)]
            self.assertTrue(self.verdict(rs, image)[0])

    def test_join_normalization_keeps_every_unmeasured_argument_and_result_exact(self):
        mutations = [(index, value) for index, value in
                     ((1, PC+32), (1, PC+72), (2, 3), (2, 4), (2, 11), (2, 15),
                      (2, 16), (2, 99), (3, 0), (4, PC), (5, PC), (6, 1), (7, 123))]
        mutations += [('return', (name, result, error))
                      for name, result, error in (('orbis_umtx_op', 1, 0),
                          ('orbis_umtx_op', 0, 4), ('orbis_umtx_op', 0, 35), ('getpid', 0, 0))]
        for index, value in mutations:
            with self.subTest(index=index, value=value):
                rs = self.join_runs()
                r = rs['xlate_lk_thr', 'xlate']
                pos = next(i for i, row in enumerate(r.events)
                           if row[2] == 'entry' and row[3][0] == 'orbis_umtx_op')
                if index == 'return':
                    name, result, error = value
                    r.events[pos+1] = (*r.events[pos+1][:3],
                                       (name, result, r.events[pos+1][3][2], error))
                else:
                    fields = list(r.events[pos][3])
                    fields[index] = value
                    r.events[pos] = (*r.events[pos][:3], tuple(fields))
                self.assertFalse(self.verdict(rs, 'xlate_lk_thr')[0])

    def test_join_normalization_requires_creation_completion_and_marker_window(self):
        for change in ('no-origin', 'no-write', 'wrong-writer', 'wrong-word', 'failed-create',
                       'before-create', 'after-marker', 'other-thread', 'intervening-call',
                       'surrounding-call', 'stdout', 'status'):
            with self.subTest(change=change):
                rs = self.join_runs()
                r = rs['xlate_lk_thr', 'xlate']
                pos = next(i for i, row in enumerate(r.events)
                           if row[2] == 'entry' and row[3][0] == 'orbis_umtx_op')
                if change == 'no-origin':
                    r.events = [row for row in r.events if not (
                        row[2] == 'idout' and row[3][1] == 'created-tid')]
                elif change == 'no-write':
                    r.events = [row for row in r.events if row[2] != 'idwrite']
                elif change in ('wrong-writer', 'wrong-word'):
                    j = next(i for i, row in enumerate(r.events) if row[2] == 'idwrite')
                    t, s, e, f = r.events[j]
                    r.events[j] = (r.pid+10000 if change == 'wrong-writer' else t, s, e,
                                   (*f[:3], 2) if change == 'wrong-word' else f)
                elif change == 'failed-create':
                    j = next(i for i, row in enumerate(r.events)
                             if row[2] == 'return' and row[3][0] == 'orbis_thr_new')
                    r.events[j] = (*r.events[j][:3], ('orbis_thr_new', 0, 0, 22))
                elif change in ('before-create', 'after-marker', 'other-thread'):
                    pair = r.events[pos:pos+2]
                    del r.events[pos:pos+2]
                    if change == 'other-thread':
                        child = next(f[3] for _, _, f in r.rows('idout') if f[1] == 'created-tid')
                        pair = [(child, s, e, f) for _, s, e, f in pair]
                        j = next(i for i, row in enumerate(r.events) if row[2] == 'entry'
                                 and row[3][0] == 'thr_exit')
                    else:
                        name = 'orbis_thr_new' if change == 'before-create' else '_exit'
                        j = next(i for i, row in enumerate(r.events) if row[2] == 'entry'
                                 and row[3][0] == name)
                    r.events[j:j] = pair
                elif change in ('intervening-call', 'surrounding-call'):
                    j = next(i for i, row in enumerate(r.events)
                             if row[2] == 'entry' and row[3][0] == 'write')
                    t = r.events[j][0]
                    r.events[j:j] = [(t, 0, 'entry', ('getpid', 0, 0, 0, 0, 0, 0, 0)),
                                     (t, 0, 'return', ('getpid', r.pid, 0, 0))]
                    if change == 'intervening-call':
                        # Equal extra calls in every run still cannot widen the window.
                        for mode in ('native1', 'native2'):
                            n = rs['xlate_lk_thr', mode]
                            k = next(i for i, row in enumerate(n.events)
                                     if row[2] == 'entry' and row[3][0] == 'write')
                            t = n.events[k][0]
                            n.events[k:k] = [(t, 0, 'entry', ('getpid', 0, 0, 0, 0, 0, 0, 0)),
                                             (t, 0, 'return', ('getpid', n.pid, 0, 0))]
                elif change == 'stdout':
                    r.stdout = b'bad'
                else:
                    r.status = 1
                for n in rs.values():
                    n.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(n.events)]
                self.assertFalse(self.verdict(rs, 'xlate_lk_thr')[0])

    def test_three_thread_states_and_exact_accepted_stop(self):
        image = 'xlate_lk_thr'
        self.assertIn('differential', xl.sony_check_name(image))
        with patch.object(xl, 'SONY_TRANSLATED', {'xlate_lk_empty'}):
            rs = self.runs(image)
            del rs[image, 'xlate']
            self.assertTrue(self.verdict(rs, image)[0])
            self.assertIn('no translated claim', self.verdict(rs, image)[1])
            self.assertIn('O2b', xl.sony_check_name(image))
            self.assertNotIn(f'xl_run {image} xlate', xl.xlate_sony(image))
        rs = self.runs(image)
        r = self.stop(rs, image)
        index = xl._sony_progress(rs[image, 'native1'], r)[0]
        accepted = xl.SonyAccepted('op-authored', 'LIFT', 3, index)
        with patch.dict(xl.SONY_ACCEPTED, {image: accepted}):
            self.assertIn('expected divergence (bead op-authored)', xl.sony_check_name(image))
            ok, detail = self.verdict(rs, image)
            self.assertTrue(ok, detail)
            self.assertIn('accepted stop', detail)
            self.assertFalse(self.verdict(self.runs(image), image)[0])
            for changed in ('class', 'kind', 'index', 'status'):
                other = deepcopy(rs)
                rr = other[image, 'xlate']
                if changed == 'class':
                    rr.events = [row for row in rr.events if not (row[2] == 'xi report' and row[3][0] == 4)]
                elif changed == 'kind':
                    rr.events = [(t, s, e, (1, 2, 0, 0) if e == 'xi report' and f[0] == 1 else f)
                                 for t, s, e, f in rr.events]
                elif changed == 'index':
                    rr.events = [row for row in rr.events if not (row[2] == 'return' and row[3][0] == 'getpid')]
                else:
                    rr.status = 71
                self.assertFalse(self.verdict(other, image)[0])

    def reject_changed_accepted_stop(self, change):
        image = 'xlate_lk_thr'
        rs = self.runs(image)
        r = self.stop(rs, image)
        index = xl._sony_progress(rs[image, 'native1'], r)[0]
        accepted = xl.SonyAccepted('op-authored', 'LIFT', 3, index)
        with patch.dict(xl.SONY_ACCEPTED, {image: accepted}):
            self.assertTrue(self.verdict(rs, image)[0])
            change(r)
            ok, detail = self.verdict(rs, image)
            self.assertFalse(ok, detail)

    def test_accepted_lift_rejects_changed_stdout(self):
        self.reject_changed_accepted_stop(lambda r: setattr(r, 'stdout', b'corrupted'))

    def test_accepted_lift_rejects_corrupted_child_return(self):
        def corrupt(r):
            r.events = [(t, s, e, ('thr_self', 123, 0, 0)
                         if e == 'return' and f[0] == 'thr_self' else f)
                        for t, s, e, f in r.events]
        self.reject_changed_accepted_stop(corrupt)

    def test_accepted_lift_rejects_added_panic(self):
        self.reject_changed_accepted_stop(lambda r: add(r, 'xi report', (3, 123, 0, 0)))

    def test_accepted_lift_rejects_missing_child_stream(self):
        self.reject_changed_accepted_stop(lambda r: setattr(
            r, 'events', [row for row in r.events if row[0] != r.pid + 20000]))

    def test_accepted_stop_rejects_extra_stops_and_post_stop_records(self):
        for event, fields in (
                ('xi report', (4, 0x123abc, 0, 0)),
                ('xi report', (1, 3, 0x123abc, 0)),
                ('xi refused', (xl.GUEST, 477, 12, 7)),
                ('xi contained', (11, 1, 0x123abc)),
                ('xi trap', (5, 4, 0x123abc, 11)),
                ('entry', ('getpid', 0, 0, 0, 0, 0, 0)),
                ('entry', ('thr_self', PC, 0, 0, 0, 0, 0))):
            with self.subTest(event=event, fields=fields):
                self.reject_changed_accepted_stop(lambda r: add(r, event, fields))

    def test_accepted_stop_allows_final_stats_and_process_exit(self):
        image = 'xlate_lk_thr'
        rs = self.runs(image)
        r = self.stop(rs, image)
        index = xl._sony_progress(rs[image, 'native1'], r)[0]
        add(r, 'xi report', (xl.REPORT_MEM, 4, 8192, 1))
        add(r, 'xi report', (xl.REPORT_TIME, 1, 123, 1))
        add(r, 'xi report', (7, 123, 3, 0))
        add(r, 'exit', (70,))
        with patch.dict(xl.SONY_ACCEPTED, {image: xl.SonyAccepted('op-authored', 'LIFT', 3, index)}):
            ok, detail = self.verdict(rs, image)
            self.assertTrue(ok, detail)

    def test_accepted_stop_uses_t0_record_order_with_skewed_child_clock(self):
        image = 'xlate_lk_thr'
        rs = self.runs(image)
        r = self.stop(rs, image)
        index = xl._sony_progress(rs[image, 'native1'], r)[0]
        r.events = [(t, 100000-s if t == r.pid+10000 else 200000+s, e, f)
                    for t, s, e, f in r.events]
        with patch.dict(xl.SONY_ACCEPTED, {image: xl.SonyAccepted('op-authored', 'LIFT', 3, index)}):
            ok, detail = self.verdict(rs, image)
            self.assertTrue(ok, detail)

    def test_sony_band_full_uses_same_thread_record_order(self):
        r = self.runs()['xlate_lk_empty', 'xlate']
        # A post-check can have the same or a lower clock value after migration.
        add(r, 'mmap', (xl.XI_AMD64_BAND_LO+0x8000, 0))
        add(r, 'xi refused', (0, 477, 12, 12))
        r.native['mmap'] += 1
        r.events = [(t, 1, e, f) for t, _, e, f in r.events]
        self.assertGreater(xl._census(r), 0)

    def test_pointer_mismatch_is_private_in_calibration_and_translation(self):
        pointer = 0x76543210abcd
        for mode in ('native2', 'xlate'):
            for event in ('entry', 'return'):
                with self.subTest(mode=mode, event=event), tempfile.TemporaryDirectory(prefix='0xabc-') as out:
                    rs = self.runs()
                    r = rs['xlate_lk_empty', mode]
                    r.events = [(t, s, e, (f[0], pointer, *f[2:])
                                 if e == event and f[0] == 'getpid' else f)
                                for t, s, e, f in r.events]
                    private = []
                    ok, detail = self.verdict(rs, private_details=private)
                    self.assertFalse(ok)
                    runner = run.Run(None)
                    runner.group('xlate')
                    runner.out = out
                    output = io.StringIO()
                    with contextlib.redirect_stdout(output):
                        runner.check('Sony pointer mismatch', ok, detail, private_detail='\n'.join(private))
                    for text in (output.getvalue(), runner.results[0][2]):
                        self.assertNotIn(str(pointer), text)
                        self.assertNotIn(f'{pointer:x}', text)
                        # An artifact path can contain hex-like text; only the
                        # diagnostic must omit addresses. Check the exact secret
                        # against the entire output, including the path, above.
                        self.assertNotRegex(text.partition('; private detail: ')[0], r'0x[0-9a-fA-F]+')
                        self.assertIn('getpid', text)
                        self.assertIn('xlate-checks.log', text)
                        self.assertIn('argument indices differ: [0]' if event == 'entry' else 'return getpid ok', text)
                    self.assertIn(str(pointer), Path(out, 'xlate-checks.log').read_text())

    def test_runner_saves_sony_pass_measurements_and_normalization(self):
        image = 'xlate_lk_thr'
        for stopped in (False, True):
            with self.subTest(stopped=stopped), tempfile.TemporaryDirectory() as out:
                rs = self.runs(image)
                accepted = {}
                if stopped:
                    r = self.stop(rs, image)
                    index = xl._sony_progress(rs[image, 'native1'], r)[0]
                    accepted[image] = xl.SonyAccepted('op-authored', 'LIFT', 3, index)
                    add(r, 'exit', (70,))
                replies = [
                    'orbis-xlate smoke: jit ok\nxl-smoke-rc=0', evidence(),
                    self.out(self.runs()), self.out(rs),
                    *[evidence(M3Integrity().runs(name)) for name in xl.M3_IMAGES], '',
                ]
                runner = run.Run(None, selected={'xlate'})
                runner.out = out
                output = io.StringIO()
                with patch.object(runner, 'sh', side_effect=replies), \
                        patch.dict(xl.SONY_ACCEPTED, accepted), \
                        patch.object(xl, 'SONY_IMAGES', xl.M2T1_IMAGES), \
                        patch.dict(xl.SONY_JOIN_NORMALIZATION, {image: 'authored join evidence'}), \
                        contextlib.redirect_stdout(output):
                    run.guest_checks(runner, {'title': {'staged': True}})
                self.assertFalse([name for name, ok, _ in runner.results if not ok])
                saved = Path(out, 'xlate-checks.log').read_text()
                self.assertIn('join normalization: authored join evidence', saved)
                self.assertIn('T0 common prefix', saved)
                self.assertIn('exec→exit=', saved)
                self.assertIn('accepted stop' if stopped else 'compile=', saved)
                summary = next(line for line in output.getvalue().splitlines()
                               if line.startswith('PASS') and image in line)
                self.assertIn('T0 common prefix', summary)
                self.assertIn('exec→exit=', summary)
                self.assertIn('xlate-checks.log', summary)

    def test_runner_retains_raw_sony_evidence_even_on_parse_failure(self):
        # Authored records only. Preserve opaque report payloads without
        # decoding them, including when the parser cannot recover the session.
        rs = self.runs()
        r = self.stop(rs)
        add(r, 'xi report', (2, 3, 0x123abc, 0))
        add(r, 'xi trap', (5, 4, 0x123abc, 11))
        add(r, 'xi refused', (xl.GUEST, 477, 12, 7))
        raw = self.out(rs) + 'xl-kernel-rc=0\nXL-KERNEL-BEGIN\nprivate kernel 0x123abc\nXL-KERNEL-END\n'
        for malformed in (False, True):
            with self.subTest(malformed=malformed), tempfile.TemporaryDirectory() as out:
                captured = raw.replace('XL-TRACE-END', '') if malformed else raw
                replies = ['orbis-xlate smoke: jit ok\nxl-smoke-rc=0', evidence(),
                           captured, self.out(self.runs('xlate_lk_thr')), *[''] * (len(xl.M3_IMAGES) + 1)]
                runner = run.Run(None, selected={'xlate'})
                runner.out = out
                output = io.StringIO()
                with patch.object(runner, 'sh', side_effect=replies), \
                        patch.object(xl, 'SONY_IMAGES', xl.M2T1_IMAGES), contextlib.redirect_stdout(output):
                    run.guest_checks(runner, {'title': {'staged': True}})
                path = Path(out, 'xlate-checks.log')
                saved = path.read_text()
                self.assertIn(captured, saved)
                for kind in (1, 2, 4, 5):
                    self.assertIn(f'xi report {kind} ', saved)
                self.assertIn('xi trap ', saved)
                self.assertIn('xi refused ', saved)
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
                public = output.getvalue() + repr(runner.results)
                for secret in ('0x123abc', '1194684', '3735928559', 'private kernel'):
                    self.assertNotIn(secret, public)
                self.assertIn('stop class HARNESS_PARSE' if malformed else 'stop class INIT', public)

    def test_complete_sony_transcript_and_orphan_pid_are_scoped(self):
        rs = self.runs()
        out = self.out(rs)
        v2, parsed, errors = xl._parse(out)
        self.assertTrue(v2)
        self.assertFalse(errors)
        self.assertEqual(set(parsed), set(rs))
        r = rs['xlate_lk_empty', 'xlate']
        orphan = out.replace(f'XL-PID xlate_lk_empty xlate {r.pid}\n', '')
        _, _, errors = xl._parse(orphan)
        self.assertIn(('xlate_lk_empty', 'xlate'), errors)
        self.assertIn('orphan trace pid', errors['xlate_lk_empty', 'xlate'])
        self.assertFalse(xl.sony_verdict(orphan, 'xlate_lk_empty')[0])
        # A malformed LIFT must not leak through the parser's raw-line error.
        stopped = self.runs()
        self.stop(stopped)
        malformed = self.out(stopped).replace('4 1194684 3735928559 3405691582', '4 1194684 3735928559')
        ok, detail = xl.sony_verdict(malformed, 'xlate_lk_empty')
        self.assertFalse(ok)
        self.assertNotIn('3735928559', detail)

    def test_sony_reuses_fixture_cleanup_and_omits_bench(self):
        # XLATE is intentionally shared by extraction, never rewritten in place.
        for image in xl.SONY_IMAGES:
            script = xl.xlate_sony(image)
            self.assertIn('trap \'xl_cleanup\' EXIT', script)
            self.assertIn('xl_cleanup\necho xl-cleanup-rc=$?', script)
            self.assertNotIn('xl_run xlate_bench', script)

    def test_noninteractive_sony_session_flushes_trace_and_restores_knobs(self):
        # Authored host stand-ins, no firmware or guest. Like FreeBSD dtrace's
        # installsighands(), preserve SIG_IGN inherited from a background sh.
        # The old INT shutdown hangs before emitting any trace/cleanup markers.
        for image in xl.M2T1_IMAGES:
            with self.subTest(image=image), tempfile.TemporaryDirectory(prefix='s32-sony-session-') as directory:
                root = Path(directory)
                (root / image).touch()
                (root / 'program').write_text(xl.DTRACE_SONY + '\n')
                (root / 'records').touch()
                scripts = {
                    'dtrace': f'''#!{sys.executable}
import os, signal, sys
from pathlib import Path
args = sys.argv[1:]
Path('dtrace-pid').write_text(str(os.getpid()))
assert Path(args[args.index('-s')+1]).read_text() == Path('program').read_text()
out = Path(args[args.index('-o')+1])
def finish(signo, frame):
    with out.open('a') as stream:
        stream.write(Path('records').read_text())
    sys.exit(0)
for signo in (signal.SIGINT, signal.SIGTERM):
    if signal.getsignal(signo) != signal.SIG_IGN:
        signal.signal(signo, finish)
assert signal.getsignal(signal.SIGINT) == signal.SIG_IGN
out.write_text('XL-READY\\n')
while True:
    signal.pause()
''',
                    'proccontrol': f'''#!{sys.executable}
import os, sys
from pathlib import Path
assert Path(sys.argv[-1]).is_file()
pid = os.getpid()
translated = Path('match').read_text().strip() != ''
with Path('records').open('a') as stream:
    stream.write(f'{{pid}} {{pid}} 1 exec \\n')
    if translated:
        stream.write(f'{{pid}} {{pid}} 2 xi report 2 3 12 0\\n')
        stream.write(f'{{pid}} {{pid}} 3 xi report 5 4096 123 0\\n')
        stream.write(f'{{pid}} {{pid}} 4 xi report 4 1194684 3735928559 3405691582\\n')
        stream.write(f'{{pid}} {{pid}} 5 xi report 1 3 1194684 0\\n')
        stream.write(f'{{pid}} {{pid}} 6 xi trap 5 4 1194684 11\\n')
        stream.write(f'{{pid}} {{pid}} 7 xi refused 1481179137 477 12 7\\n')
sys.exit(70 if translated else {7 if image == 'xlate_lk_empty' else 0})
''',
                    'timeout': '#!/bin/sh\nshift 3\nexec "$@"\n',
                    'dmesg': f'''#!{sys.executable}
print('\\n'.join(f'authored kernel line {{i}}' for i in range(100)))
print('sce: xi: private authored report')
''',
                }
                for name, contents in scripts.items():
                    path = root / name
                    path.write_text(contents)
                    path.chmod(0o755)
                prelude = r'''
kldload() { :; }
sysctl() {
    if [ "$1" = -n ]; then
        case "$2" in
            debug.sce_xlate.match|debug.sce_xlate.exec_manifest) printf '\n';;
            debug.sce_xlate.translator) echo /saved-translator;;
            debug.sce_xlate.start_flags|debug.sce_xlate.guest_signals|vm.pmap.la57) echo 0;;
            *) echo 1;;
        esac
    else
        printf '%s\n' "$@" >> knobs
        for setting do
            case "$setting" in debug.sce_xlate.match=*)
                printf '%s\n' "${setting#*=}" > match;;
            esac
        done
    fi
}
sleep() { command sleep 0.01; }
'''
                script = xl.xlate_sony(image).replace('/root/orbis', shlex.quote(str(root)))
                script = script.replace('/tmp/xl', str(root / 'xl'))
                try:
                    result = subprocess.run(['sh', '-c', prelude + script], cwd=root,
                                            text=True, capture_output=True, timeout=5,
                                            env={**os.environ, 'PATH': f'{root}:' + os.environ['PATH']})
                except subprocess.TimeoutExpired:
                    # Stop the background stand-in if a regression hangs.
                    # Its stdout/stderr belong to the captured pipe until exit.
                    if (root / 'dtrace-pid').exists():
                        try:
                            os.kill(int((root / 'dtrace-pid').read_text()), signal.SIGTERM)
                        except ProcessLookupError:
                            pass
                    raise
                self.assertEqual(result.returncode, 0, result.stderr)
                v2, parsed, errors = xl._parse(result.stdout)
                self.assertTrue(v2)
                self.assertFalse(errors)
                self.assertEqual(set(parsed), {(image, m) for m in ('native1', 'native2', 'xlate')})
                for r in parsed.values():
                    self.assertEqual(len(r.rows('exec')), 1)
                self.assertEqual(xl._reports(parsed[image, 'xlate'], 2), [(3, 12, 0)])
                translated = parsed[image, 'xlate']
                self.assertEqual([f[0] for _, _, f in translated.rows('xi report')], [2, 5, 4, 1])
                self.assertEqual(len(translated.rows('xi trap')), 1)
                self.assertEqual(len(translated.rows('xi refused')), 1)
                self.assertIn('xl-dtrace-rc=0\n', result.stdout)
                self.assertIn('xl-kernel-rc=0\n', result.stdout)
                excerpt = result.stdout.split('XL-KERNEL-BEGIN\n')[1].split('XL-KERNEL-END\n')[0]
                self.assertEqual(len(excerpt.splitlines()), 80)
                self.assertTrue(excerpt.endswith('sce: xi: private authored report\n'))
                self.assertNotIn('No such file', result.stderr)
                self.assertTrue((root / 'knobs').read_text().endswith(
                    'debug.sce_xlate.exec_manifest=\ndebug.sce_xlate.match=\ndebug.sce_xlate.translator=/saved-translator\n'
                    'debug.sce_xlate.start_flags=0\ndebug.sce_xlate.guest_signals=0\nkern.coredump=1\n'))

    def test_own_dynamic_images_link_with_sdk_dependencies_and_thread_tls(self):
        from dynlib_oracle import Image
        sdk = Path(os.environ.get('ORBSDK', str(Path.home() / 'src/orbis-ports/orbsdk')))
        if not (sdk / 'build/sysroot/usr/lib/crt1.o').is_file():
            self.skipTest('orbsdk CRT/import stubs are not installed')
        try:
            binp = Path(build.llvm_bin())
        except SystemExit as error:
            self.skipTest(str(error))
        with tempfile.TemporaryDirectory(prefix='xlate-sony-own-images-') as out:
            for name in xl.M2T1_IMAGES:
                exe = build.build_orbsdk_image(str(binp/'clang'), str(binp/'ld.lld'),
                                               str(sdk), out, name+'.c', name)
                image = Image(exe)
                self.assertEqual(struct.unpack_from('<H', image.d, 16)[0], build.ET_SCE_EXEC_ASLR)
                self.assertEqual([image.cstr(v) for t, v in image.tags if t == 1],
                                 ['libSceLibcInternal.prx', 'libkernel.prx'])
                self.assertEqual(image.tls is not None, name == 'xlate_lk_thr')


class M3Integrity(unittest.TestCase):
    """Authored traces only; no builds, firmware, kernels or guests."""
    def test_normal_memory_reports_preserve_m3_verdicts(self):
        runs = self.runs()
        for (_, mode), run in runs.items():
            if mode not in ('native1', 'native2'):
                add(run, 'xi report', (xl.REPORT_MEM, 4, 8192, 1))
                add(run, 'xi report', (xl.REPORT_TIME, 1, 123, 1))
        ok, detail = self.verdict(runs)
        self.assertTrue(ok, detail)

    def test_multiple_routed_faults_for_one_frame_require_every_host_boundary(self):
        runs = self.runs()
        r = runs['xlate_exact_fault', 'interpreter']
        i = next(i for i, row in enumerate(r.events)
                 if row[2] == 'm3' and row[3][3:5] == ('x87-helper', 'host'))
        tid = r.events[i][0]
        extra = [(tid, 900, 'signal', (11, 1, 12, 0x7e0000000123)), *[
            (tid, 901+j, 'm3', (1, 0, 'exact', 'x87-helper', kind, *fields))
            for j, (kind, fields) in enumerate((('host', (900, 1)),
                ('host-return', (900, 0)), ('recover', (5, 'fixup'))))]]
        r.events[i:i] = extra
        ordinal = 0
        for j, (t, s, e, f) in enumerate(r.events):
            if e == 'm3':
                ordinal += 1
                r.events[j] = t, s, e, (f[0], ordinal, *f[2:])
        ok, detail = self.verdict(runs)
        self.assertTrue(ok, detail)
        # Removing just one recovery still leaves >=1 path for the frame,
        # but loses a host boundary and must fail.
        r.events.pop(i+3)
        ok, detail = self.verdict(runs)
        self.assertFalse(ok)

    def test_rmw_prot_none_trap_is_the_faulting_read_not_the_later_write(self):
        runs = self.runs()
        r = runs['xlate_exact_fault', 'block']
        traps = [i for i, row in enumerate(r.events) if row[2] == 'xi trap']
        for cell in ('rmw', 'deadflags-rmw'):
            i = traps[xl.m3.EXACT.index(cell)]
            t, s, e, f = r.events[i]
            self.assertEqual(f[1], 1)
            r.events[i] = t, s, e, (f[0], 2, *f[2:])
            self.assertIn('M3 unexpected/missing XI trap record', self.verdict(runs)[1])
            r.events[i] = t, s, e, f

    def test_async_execution_and_host_return_do_not_supply_compiler_deferral(self):
        image = 'xlate_sig_async'
        runs = self.runs(image)
        r = runs[image, 'interpreter']
        r.events = [row for row in r.events if not (row[2] == 'm3' and row[3][4] == 'interruption')]
        ordinal = 0
        for j, (t, s, e, f) in enumerate(r.events):
            if e == 'm3':
                ordinal += 1
                r.events[j] = t, s, e, (f[0], ordinal, *f[2:])
        ok, detail = self.verdict(runs, image)
        self.assertFalse(ok)
        self.assertIn('missing compilation critical-section deferral proof', detail)

    def test_async_deferral_rejects_wrong_kinds_counts_admissions_and_tokens(self):
        image = 'xlate_sig_async'
        for index, value in [(0, 99), (1, 999), (2, 0), (3, 1), (3, 4),
                             (3, 8), (3, 16), (3, 32), (4, 0), (4, 2**48)]:
            with self.subTest(index=index, value=value):
                runs = self.runs(image)
                r = runs[image, 'interpreter']
                j = next(j for j, row in enumerate(r.events)
                         if row[2] == 'm3' and row[3][4] == 'interruption')
                t, stamp, kind, fields = r.events[j]
                payload = list(fields)
                payload[5+index] = value
                r.events[j] = t, stamp, kind, tuple(payload)
                self.assertFalse(self.verdict(runs, image)[0])
        # A saved historical marker still decodes, but cannot supply compile proof.
        runs = self.runs(image)
        r = runs[image, 'interpreter']
        j = next(j for j, row in enumerate(r.events)
                 if row[2] == 'm3' and row[3][4] == 'interruption')
        t, stamp, kind, fields = r.events[j]
        r.events[j] = t, stamp, kind, (*fields[:4], 'deferred', fields[5])
        self.assertIn('missing compilation critical-section deferral proof', self.verdict(runs, image)[1])

    def test_guest_map_protocol_and_n2_stops_remain_named_failures(self):
        for diagnostic, name in ((0x52300007, 'XI_BAD_GUEST_MAP'),
                                 (0x52300008, 'XI_GUEST_MAP_N2')):
            with self.subTest(name=name):
                runs = self.runs()
                add(runs['xlate_exact_fault', 'interpreter'],
                    'xi report', (1, 3, PC, diagnostic))
                ok, detail = self.verdict(runs)
                self.assertFalse(ok)
                self.assertIn('M3 runtime stop: ' + name, detail)

    def test_compiled_async_site_must_cover_the_authored_spin(self):
        image = 'xlate_sig_async'
        runs = self.runs(image)
        self.assertTrue(self.verdict(runs, image)[0])
        r = runs[image, 'block']
        i = next(i for i, row in enumerate(r.events)
                 if row[2] == 'm3' and row[3][4] == 'profile')
        t, s, e, f = r.events[i]
        # Still a valid high guest address and compiled witness shape, but a
        # different compiled unit cannot prove execution of this spin chain.
        r.events[i] = t, s, e, (*f[:-1], 0x110000000)
        ok, detail = self.verdict(runs, image)
        self.assertFalse(ok)
        self.assertIn('compiled async site outside authored boundaries', detail)

    def fetch_policy_runs(self, image='xlate_exact_fault', verdict=2, present=False):
        """Own synthetic policy boundary; saved VM captures are never modified."""
        return self.apply_fetch_policy(self.runs(image), verdict, present)

    def apply_fetch_policy(self, runs, verdict=2, present=False):
        pc, denied = 0x110008fff, 0x110009000
        pf_error, si_code = 20 | int(present), 2 if verdict == 1 else 1
        for (_, mode), run in runs.items():
            native, active, ordinal, rewritten = mode.startswith('native'), None, 0, []
            for t, s, kind, fields in run.events:
                if kind == 'm3':
                    active = fields[2:4]
                if active == ('exact', 'fetch-straddle'):
                    if kind == 'signal':
                        if fields == (11, 1, 12, 0x7e0000000123):
                            continue
                        fields = (11, si_code, 12, denied)
                    elif kind == 'xi trap':
                        fields = (5, 4, pc, 11)
                    elif kind == 'm3':
                        f = list(fields)
                        if f[4] in ('host', 'host-return', 'recover', 'fetch-refuse'):
                            continue
                        if f[4] == 'profile':
                            f[-1] = pc
                            f[6] = 0
                        if f[4] == 'path':
                            f[5:11] = [5, 0, denied, pc, 0, 0]
                        if f[4] == 'admit' and not native:
                            ordinal += 1
                            rewritten.append((t, s, 'm3', (1, ordinal, *active,
                                'fetch-refuse', f[5], 1, denied, verdict, pc, pf_error)))
                        if f[4] == 'state':
                            for field, value in (('rip', pc), ('addr', denied),
                                    ('si-addr', denied), ('trapno', 12), ('si-trapno', 12),
                                    ('si-code', si_code), ('err', pf_error)):
                                f[8 + xl.M3_STATE_FIELDS.index(field)] = value
                        fields = tuple(f)
                if kind == 'm3':
                    ordinal += 1
                    fields = (fields[0], ordinal, *fields[2:])
                rewritten.append((t, s, kind, fields))
            run.events = rewritten
        return runs

    def test_fetch_policy_refusal_is_an_exact_alternative_to_host_recovery(self):
        for image in ('xlate_exact_fault', 'xlate_exact_fault_public'):
            for verdict, present in ((1, False), (1, True), (2, False)):
                with self.subTest(image=image, verdict=verdict, present=present):
                    runs = self.fetch_policy_runs(image, verdict, present)
                    self.assertTrue(self.verdict(runs, image)[0], self.verdict(runs, image)[1])

    def test_fetch_refusal_mutations_remain_red(self):
        for mutation in ('missing', 'duplicate', 'data-cell', 'not-fetch', 'wrong-byte',
                         'unaligned-site', 'wrong-verdict', 'allow', 'wrong-event',
                         'mixed-host', 'late', 'wrong-frame-error', 'wrong-trap', 'wrong-refusal-error',
                         'absent-with-p', 'wrong-si-code'):
            with self.subTest(mutation=mutation):
                runs = self.fetch_policy_runs()
                run = runs['xlate_exact_fault', 'interpreter']
                i = next(i for i, r in enumerate(run.events) if r[2] == 'm3' and r[3][4] == 'fetch-refuse')
                t, s, k, f = run.events[i]
                f = list(f)
                if mutation == 'missing': run.events.pop(i)
                elif mutation == 'duplicate': run.events.insert(i, (t,s,k,tuple(f)))
                elif mutation == 'data-cell': f[3] = 'load'
                elif mutation == 'not-fetch': f[6] = 0
                elif mutation == 'wrong-byte': f[7] += 1
                elif mutation == 'unaligned-site': f[9] -= 1
                elif mutation == 'wrong-verdict': f[8] = 1
                elif mutation == 'wrong-refusal-error': f[10] = 4
                elif mutation == 'absent-with-p': f[10] = 21
                elif mutation == 'wrong-si-code':
                    j = next(j for j,r in enumerate(run.events) if r[2]=='m3' and r[3][3:6]==('fetch-straddle','state','handler'))
                    a,b,c,d=run.events[j]; d=list(d); d[8+xl.M3_STATE_FIELDS.index('si-code')]=2
                    run.events[j]=(a,b,c,tuple(d))
                elif mutation == 'allow': f[8] = 0
                elif mutation == 'wrong-event': f[5] += 1
                elif mutation == 'mixed-host':
                    run.events[i:i] = [(t,s,k,(1,0,*f[2:4],kind,*payload)) for kind,payload in
                        (('host',(900,1)),('host-return',(900,0)),('recover',(f[5],'fixup')))]
                elif mutation == 'late':
                    run.events[i], run.events[i+1] = run.events[i+1], run.events[i]
                elif mutation == 'wrong-frame-error':
                    j = next(j for j,r in enumerate(run.events) if r[2]=='m3' and r[3][3:6]==('fetch-straddle','state','handler'))
                    a,b,c,d=run.events[j]; d=list(d); d[8+xl.M3_STATE_FIELDS.index('err')]=21
                    run.events[j]=(a,b,c,tuple(d))
                elif mutation == 'wrong-trap':
                    j = next(j for j,r in enumerate(run.events[i:],i) if r[2]=='xi trap')
                    a,b,c,d=run.events[j]; run.events[j]=(a,b,c,(5,1,*d[2:]))
                if mutation in ('data-cell','not-fetch','wrong-byte','unaligned-site','wrong-verdict','allow','wrong-event','wrong-refusal-error','absent-with-p'):
                    run.events[i]=(t,s,k,tuple(f))
                ordinal=0
                for j,(a,b,c,d) in enumerate(run.events):
                    if c=='m3':
                        ordinal+=1; run.events[j]=(a,b,c,(d[0],ordinal,*d[2:]))
                self.assertFalse(self.verdict(runs)[0])

    def test_fetch_refusal_matching_translated_p_still_compares_native_error_exactly(self):
        runs = self.fetch_policy_runs(verdict=1, present=False)
        for (_, mode), run in runs.items():
            if mode.startswith('native'):
                continue
            for i, (t, s, kind, fields) in enumerate(run.events):
                if kind != 'm3' or fields[2:4] != ('exact', 'fetch-straddle'):
                    continue
                f = list(fields)
                if f[4] == 'fetch-refuse':
                    f[10] = 21
                elif f[4] == 'state':
                    f[8 + xl.M3_STATE_FIELDS.index('err')] = 21
                run.events[i] = t, s, kind, tuple(f)
        ok, detail = self.verdict(runs)
        self.assertFalse(ok)
        self.assertIn('M3 exact-state divergence: err', detail)

    def runs(self, image='xlate_exact_fault'):
        cells = xl._m3_cells(image)
        result = {}
        for index, mode in enumerate(xl.m3_modes(image)):
            r = xl.Run(image, mode, 7000 + index * 100, status=0)
            add(r, 'exec', ())
            native = mode in ('native1', 'native2')
            if not native:
                proof(r)
            ordinal, token, next_event = 0, 100, 1
            def observer(c, kind, *payload):
                nonlocal ordinal
                ordinal += 1
                add(r, 'm3', (1, ordinal, c.fixture, c.name, kind, *payload))
            lines = []
            if cells[0].fixture in ('exact', 'edit'):
                lines.append(f'M3T1 1 {cells[0].fixture} features avx\n')
            for cell in cells:
                observer(cell, 'observe')
                lines += [f'M3T1 1 {cell.fixture} {cell.name} {phase}\n' for phase in cell.phases]
                tier = mode.replace('_', '-')
                if tier not in cell.tiers:
                    tier = 'block'
                pc = (0x400200 if cell.fixture == 'async' else 0x400300 if cell.fatal_signal
                      else 0x110000000 + next_event * 0x100)
                if not native:
                    observer(cell, 'profile', tier, 0 if tier in ('interpreter', 'lifter-fetch') else 1, 1, pc)
                events = list(range(next_event, next_event + cell.handlers))
                next_event += cell.handlers
                def signo_for(event):
                    if cell.fixture == 'exact': return 11
                    if cell.fixture == 'edit': return 4
                    if cell.fixture == 's28': return (11, 30)[events.index(event)]
                    if cell.name == 'altstack': return (30, 31, 11)[events.index(event)]
                    if cell.name == 'same-ast': return (30, 31)[events.index(event)]
                    return 30
                def admit(event):
                    nonlocal token
                    signo = signo_for(event)
                    if not native and cell.fixture == 'exact':
                        add(r, 'signal', (11, 1, 12, 0x7e0000000123))
                        observer(cell, 'host', token, 1)
                        observer(cell, 'host-return', token, 0)
                        token += 1
                        path = ('fixup' if tier == 'interpreter' or cell.name in ('x87-helper', 'rep-progress') else
                                'fixup-fetch' if tier == 'lifter-fetch' else 'landing')
                        observer(cell, 'recover', event, path)
                    if not native and signo in (4, 10, 11):
                        caller = 1 if tier == 'interpreter' else 3 if tier == 'region' else 2
                        descriptor = caller
                        host, entry, site, width = (0 if caller == 1 else 0x70010000 + next_event * 0x10000), (pc if caller == 3 else 0), 0, 0
                        if cell.name in ('x87-helper', 'rep-progress'):
                            descriptor = 4 | ((1 if cell.name == 'x87-helper' else 3) << 8) | (caller << 16)
                        elif tier == 'lifter-fetch':
                            descriptor, host, entry = 5, 0, (pc & ~4095) + 4096
                        elif caller != 1 and signo in (10, 11) and cell.name != 'altstack' and cell.fixture != 's28':
                            site, width = pc, 8
                        if caller == 3:
                            add(r, 'm3-unit', (entry, host, 4096))
                        observer(cell, 'path', descriptor, host, entry, pc, site, width, event)
                    observer(cell, 'admit', event, signo)
                    if not native and cell.fixture == 'async' and event == events[0]:
                        observer(cell, 'host', token, 2)
                        observer(cell, 'host-return', token, 0)
                        caller = 1 if tier == 'interpreter' else 3 if tier == 'region' else 2
                        if caller != 1:
                            add(r, 'm3-unit', (pc, 0x70010000, 4096))
                        observer(cell, 'interrupted-path', event, token, caller, 0 if caller == 1 else 0x70010000,
                                 pc if caller == 3 else 0, pc, 0, 0, 0, 0 if caller == 1 else pc)
                        observer(cell, 'interruption', event, token, 1, 6, 2)
                        token += 1
                def state(stage, event):
                    words = [0x1010 + i * 0x1111 for i in range(len(xl.M3_STATE_FIELDS))]
                    words[xl.M3_STATE_FIELDS.index('rip')] = pc
                    words[xl.M3_STATE_FIELDS.index('rflags')] = 0x646
                    words[xl.M3_STATE_FIELDS.index('signo')] = signo_for(event)
                    if (cell.name == 'altstack' or cell.fixture == 's28') and signo_for(event) == 11:
                        for field, value in (('addr', 0), ('si-addr', 0), ('err', 4),
                                             ('trapno', 12), ('si-trapno', 12), ('si-code', 1)):
                            words[xl.M3_STATE_FIELDS.index(field)] = value
                    if stage == 'handler' and signo_for(event) in (4, 10, 11):
                        if not native:
                            form, detail = ((1, 6) if cell.fixture == 'edit' else
                                (5, 4 if cell.name == 'fetch-straddle' else
                                 2 if cell.name in ('store', 'split-store') else 1))
                            add(r, 'xi trap', (form, detail, pc, signo_for(event)))
                        add(r, 'signal', tuple(words[xl.M3_STATE_FIELDS.index(field)]
                            for field in ('signo', 'si-code', 'si-trapno', 'si-addr')))
                    observer(cell, 'state', stage, event, 1, *words, '01'*512, '02'*256)
                def build_event(event, parent=0):
                    observer(cell, 'build', event, parent)
                    if not native:
                        observer(cell, 'deliver', event)
                def handler(event):
                    nonlocal token
                    state('handler', event)
                def ret(event):
                    state('context', event)
                    observer(cell, 'return417', event, 0, 4)
                    call(r, 'orbis_sigreturn', (PC, 0, 0, 0, 0, 0), error=-2 if native else 0)
                    state('resume', event)
                if cell.name == 'same-ast':
                    for event in events:
                        admit(event)
                    build_event(events[0]); build_event(events[1], events[0])
                    for event in reversed(events):
                        handler(event); ret(event)
                elif cell.name in ('altstack', 'nodefer'):
                    admit(events[0]); build_event(events[0]); handler(events[0])
                    for event in events[1:]:
                        admit(event); build_event(event, events[0]); handler(event)
                        if cell.name == 'altstack':
                            ret(event)
                    if cell.name == 'nodefer':
                        ret(events[1])
                    ret(events[0])
                else:
                    for event in events:
                        admit(event); build_event(event); handler(event); ret(event)
            if cells[0].fixture == 's28':
                names = ('Sony signal handlers installed', 'Sony signal mask setup',
                         'Sony signal saved FS base setup',
                         '417 Sony signal context returns to edited RIP with preserved state',
                         'Sony alternate stack setup', 'Sony self signal uses alternate stack',
                         '433 self signal handler returns normally through 417',
                         'Sony self signal restores original mask', 'Sony signal frame complete')
                lines = ['ok   ' + name + '\n' for name in names]
            r.stdout = ''.join(lines).encode()
            if cells[0].fatal_signal:
                r.status = 128 + cells[0].fatal_signal
                if cells[0].fatal_signal == 11:
                    if not native:
                        caller = 1 if tier == 'interpreter' else 3 if tier == 'region' else 2
                        if caller == 3:
                            add(r, 'm3-unit', (pc, 0x70010000, 4096))
                        observer(cell, 'path', caller, 0 if caller == 1 else 0x70010000,
                                 pc if caller == 3 else 0, pc, 0, 0, next_event)
                        add(r, 'xi trap', (5, 1, pc, 11))
                    add(r, 'signal', (11, 1, 12, 0))
                    add(r, 'fatal-site', (pc if native else 0x7e0000000123,))
            for line in r.stdout.splitlines(keepends=True):
                sizes = ((5, len(line)-6, 1) if image.startswith('signal_frame') else (len(line),))
                for size in sizes:
                    call(r, 'write', (1, PC, size, 0, 0, 0), result=size)
            if not cells[0].fatal_signal:
                call(r, '_exit', returns=False)
            # Raw entry RDX is mandatory for M3 same-run return checks.
            r.events = [(t, s, e, (*f, f[3]) if e == 'entry' and len(f) == 7 else f)
                        for t, s, e, f in r.events]
            result[image, mode] = r
        return self.apply_fetch_policy(result) if image.startswith('xlate_exact_fault') else result

    def verdict(self, runs, image='xlate_exact_fault'):
        return xl.m3_verdict(evidence(runs), image)

    def partial(self, image='xlate_exact_fault'):
        runs = self.runs(image)
        missing = [mode for mode in xl.m3_modes(image)[2:] if mode not in ('interpreter', 'block')]
        for mode in missing:
            del runs[image, mode]
        suffix = ''.join(f'XL-M3-NOT-EXERCISED {image} {mode}\n' for mode in missing)
        return runs, suffix

    def test_opaque_host_tokens_preserve_all_64_bits(self):
        image = 'xlate_exact_fault'
        runs = self.runs(image)
        for r in runs.values():
            rows = []
            for t, stamp, kind, words in r.events:
                if kind == 'm3' and words[4] in ('host', 'host-return'):
                    words = (*words[:5], int(words[5]) - (1 << 63), *words[6:])
                rows.append((t, stamp, kind, words))
            r.events = rows
        self.assertTrue(self.verdict(runs, image)[0])
        out = evidence(runs)
        for token in (-(1 << 63)-1, 1 << 64):
            bad = re.sub(r'(host-return|host) -?\d+', lambda m: m[1]+' '+str(token), out)
            self.assertIn('malformed/truncated trace', xl.m3_verdict(bad, image)[1])
            with self.assertRaisesRegex(ValueError, 'invalid host token width'):
                xl._m3_parse_record(['1', '1', 'exact', 'load', 'host', str(token), '1'])
        bad = out.replace('host-return -', 'host-return 1', 1)
        self.assertFalse(xl.m3_verdict(bad, image)[0])

    def test_self_tid_relation_keeps_wrong_target_and_handler_edits_red(self):
        image = 'xlate_sig_shadow'
        runs = self.runs(image)
        offset = 8 + xl.M3_STATE_FIELDS.index('rdi')
        def change(r, value, stage=None):
            rows = []
            for t, stamp, kind, words in r.events:
                if kind == 'm3' and words[4] == 'state' and (stage is None or words[5] == stage):
                    words = (*words[:offset], value, *words[offset+1:])
                rows.append((t, stamp, kind, words))
            r.events = rows
        for r in runs.values():
            change(r, r.pid + 10000)
            call(r, 'orbis_thr_kill', (r.pid + 10000, 30, 0, 0, 0, 0))
            r.events[-2] = (*r.events[-2][:3], (*r.events[-2][3], 0))
        self.assertTrue(self.verdict(runs, image)[0])
        unproven = deepcopy(runs)
        r = unproven[image, 'native2']
        r.events = [row for row in r.events if not (row[2] in ('entry', 'return')
                    and row[3][0] == 'orbis_thr_kill')]
        self.assertFalse(self.verdict(unproven, image)[0])
        wrong = deepcopy(runs)
        change(wrong[image, 'block'], 123456)
        self.assertIn('divergence: rdi', self.verdict(wrong, image)[1])
        wrong = deepcopy(runs)
        change(wrong[image, 'native2'], 123456, 'handler')
        self.assertIn('native exact-state calibration differs: rdi', self.verdict(wrong, image)[1])
        self.assertNotIn('M3 exact-state divergence:', self.verdict(wrong, image)[1])

    def test_unsupported_tiers_do_not_hide_supported_cell_passes(self):
        runs, suffix = self.partial()
        rows = []
        ok, detail = xl.m3_verdict(evidence(runs) + suffix, 'xlate_exact_fault', cell_results=rows)
        self.assertFalse(ok)
        self.assertIn('M3 NOT EXERCISED: region, compiled-helper, lifter-fetch', detail)
        for row in rows:
            self.assertEqual(row['status'], 'PASS' if row['tier'] in
                             ('native1', 'native2', 'interpreter', 'block') else 'NOT EXERCISED')
        self.assertEqual(len(rows), len(xl._m3_cells('xlate_exact_fault')) * 7)

    def test_cell_and_tier_failures_do_not_hide_later_checks(self):
        image = 'xlate_exact_fault'
        runs, suffix = self.partial(image)
        for mode, cell, field in [('interpreter', 'load', 'rax'), ('block', 'store', 'rbx')]:
            r = runs[image, mode]
            i = next(i for i, (_, _, e, f) in enumerate(r.events)
                     if e == 'm3' and f[3] == cell and f[4:6] == ('state', 'handler'))
            t, s, e, f = r.events[i]
            f = list(f); f[8 + xl.M3_STATE_FIELDS.index(field)] ^= 1
            r.events[i] = t, s, e, tuple(f)
        rows = []
        ok, detail = xl.m3_verdict(evidence(runs) + suffix, image, cell_results=rows)
        self.assertFalse(ok)
        for mode, cell, field in [('interpreter', 'load', 'rax'), ('block', 'store', 'rbx')]:
            row = next(r for r in rows if r['tier'] == mode and r['cell'] == cell)
            self.assertEqual(row['status'], 'FAIL')
            self.assertIn('M3 exact-state divergence: ' + field, row['reasons'])
        self.assertTrue(any(r['status'] == 'PASS' and r['tier'] == 'block' for r in rows))

    def test_observer_status_belongs_to_its_own_leg(self):
        runs, suffix = self.partial()
        out = evidence(runs) + suffix
        r = runs['xlate_exact_fault', 'block']
        marker = f'XL-PID {r.fixture} {r.mode} {r.pid}'
        out = out.replace(marker, 'xl-m3-observer-rc=137\n' + marker)
        rows = []
        self.assertFalse(xl.m3_verdict(out, 'xlate_exact_fault', cell_results=rows)[0])
        self.assertTrue(all(r['status'] == 'PASS' for r in rows if r['tier'] in
                            ('native1', 'native2', 'interpreter')))
        self.assertTrue(all('M3 observer failed' in r['reasons'] for r in rows if r['tier'] == 'block'))

    def test_failed_observer_still_reports_all_cells_and_keeps_them_red(self):
        runs, suffix = self.partial()
        out = evidence(runs).replace('xl-dtrace-rc=0', 'xl-dtrace-rc=1') + suffix
        out += 'xl-m3-observer-rc=1\n'
        rows = []
        self.assertFalse(xl.m3_verdict(out, 'xlate_exact_fault', cell_results=rows)[0])
        self.assertTrue(rows)
        for row in rows:
            if row['tier'] in ('interpreter', 'block'):
                self.assertEqual(row['status'], 'FAIL')
                self.assertIn('M3 observer failed', row['reasons'])
                self.assertIn('M3 dtrace failed', row['reasons'])

    def test_missing_profile_does_not_hide_state_comparison(self):
        image = 'xlate_sig_edit'
        runs, suffix = self.partial(image)
        r = runs[image, 'block']
        i = next(i for i, (_, _, e, f) in enumerate(r.events)
                 if e == 'm3' and f[4:6] == ('state', 'handler'))
        t, s, e, f = r.events[i]
        f = list(f); f[8 + xl.M3_STATE_FIELDS.index('rax')] ^= 1
        r.events[i] = t, s, e, tuple(f)
        # A wrong tier must not skip the otherwise available state comparison.
        i = next(i for i, (_, _, e, f) in enumerate(r.events) if e == 'm3' and f[4] == 'profile')
        t, s, e, f = r.events[i]
        r.events[i] = t, s, e, (*f[:5], 'interpreter', *f[6:])
        rows = []
        self.assertFalse(xl.m3_verdict(evidence(runs) + suffix, image, cell_results=rows)[0])
        row = next(row for row in rows if row['tier'] == 'block')
        self.assertIn('M3 missing required fault path witness', row['reasons'])
        self.assertIn('M3 exact-state divergence: rax', row['reasons'])

    def test_unsupported_profile_records_are_strict(self):
        image = 'xlate_sig_edit'
        runs, suffix = self.partial(image)
        out = evidence(runs)
        for bad in (suffix * 2, suffix + 'XL-M3-NOT-EXERCISED broken\n',
                    suffix.replace('region', 'block'), suffix.replace(image, 'signal_frame')):
            self.assertFalse(xl.m3_verdict(out + bad, image)[0])
        self.assertFalse(xl.m3_verdict(evidence(self.runs(image)) + suffix, image)[0])

    def test_public_preamble_is_retained_but_is_not_an_authored_marker(self):
        for image in ('signal_frame_public', 'xlate_sig_edit_public'):
            runs = self.runs(image)
            for r in runs.values():
                prefix = b'authored module startup\n'
                r.stdout = prefix + r.stdout
                extra = xl.Run(image, r.mode, r.pid)
                call(extra, 'write', (2, PC, 7, 0, 0, 0), result=7)
                call(extra, 'write', (1, PC, len(prefix), 0, 0, 0), result=len(prefix))
                extra.events = [(t, s, e, (*f, f[3]) if e == 'entry' else f)
                                for t, s, e, f in extra.events]
                # Put startup calls ahead of fixture writes in this thread.
                r.events = extra.events + [(t, s + len(extra.events), e, f) for t, s, e, f in r.events]
            self.assertTrue(self.verdict(runs, image)[0])
            r = runs[image, 'block']
            r.stdout = r.stdout.replace(b'authored module startup', b'altered  module startup')
            self.assertFalse(self.verdict(runs, image)[0])

    def test_s28_missing_reordered_extra_and_duplicate_markers_remain_red(self):
        source = Path(build.IMAGES) / 'signal_frame.c'
        names = run.contracts.check_names(str(source), source.read_text())
        self.assertEqual(len(names), 9)
        for public in ('', '_public'):
            image = 'signal_frame' + public
            runs = self.runs(image)
            self.assertTrue(self.verdict(runs, image)[0])
            r = runs[image, 'block']
            lines = r.stdout.splitlines(keepends=True)
            self.assertEqual({line.decode().strip()[5:] for line in lines}, names)
            for wrong in (lines[:3], lines[1:], lines + [lines[-1]],
                          lines + [b'ok   341 sigsuspend returns EINTR after a handled signal and restores the mask\n'],
                          lines[:3] + [b'FAIL authored check\n'] + lines[3:],
                          [lines[1], lines[0], *lines[2:]]):
                r.stdout = b''.join(wrong)
                ok, detail = self.verdict(runs, image)
                self.assertFalse(ok)
                self.assertIn('M3 S28 exact marker set', detail)

    def test_shuffled_complete_observer_ordinals_pass(self):
        for image in xl.M3_IMAGES:
            with self.subTest(image=image):
                runs = self.runs(image)
                for r in runs.values():
                    # Model temporal=yes merging skewed per-CPU buffers: m3
                    # timestamps ascend while this thread's ordinals descend.
                    rows = iter((t, i + 1, e, f) for i, (t, _, e, f) in enumerate(
                        reversed([row for row in r.events if row[2] == 'm3'])))
                    r.events = [next(rows) if row[2] == 'm3' else row for row in r.events]
                before = deepcopy(runs)
                ok, detail = self.verdict(runs, image)
                self.assertTrue(ok, detail)
                self.assertEqual(runs, before)

    def test_observer_ordinal_gap_fails(self):
        for offset in (0, 1, -2):
            with self.subTest(offset=offset):
                runs = self.runs()
                r = runs['xlate_exact_fault', 'block']
                indices = [i for i, row in enumerate(r.events) if row[2] == 'm3']
                r.events.pop(indices[offset])
                ok, detail = self.verdict(runs)
                self.assertFalse(ok)
                self.assertIn('lost/duplicate observer ordinal', detail)

    def test_duplicate_observer_ordinal_fails(self):
        for replace in (False, True):
            with self.subTest(replace=replace):
                runs = self.runs()
                r = runs['xlate_exact_fault', 'block']
                indices = [i for i, row in enumerate(r.events) if row[2] == 'm3']
                if replace:
                    r.events[indices[1]] = r.events[indices[0]]
                else:
                    r.events.append(r.events[indices[0]])
                ok, detail = self.verdict(runs)
                self.assertFalse(ok)
                self.assertIn('lost/duplicate observer ordinal', detail)

    def test_observer_order_is_per_thread_and_tokens_remain_unique(self):
        for reused_token in (False, True):
            with self.subTest(reused_token=reused_token):
                r = xl.Run('xlate_exact_fault', 'block', 7000)
                for tid in (10, 20):
                    token = 100 if reused_token else tid
                    for ordinal, payload in enumerate((
                            'observe', f'host {token} 1', f'host-return {token} 0',
                            'admit 1 11', 'admit 2 11'), 1):
                        xl._parse_trace_line(r, f'7000 {tid} 0 m3 1 {ordinal} exact load {payload}')
                r.events.reverse()
                if reused_token:
                    with self.assertRaisesRegex(ValueError, 'replayed/cross-thread host token'):
                        xl._m3_records(r)
                else:
                    streams = xl._m3_records(r)
                    self.assertEqual(set(streams), {10, 20})
                    for rows in streams.values():
                        self.assertEqual([row[0] for row in rows], [1, 2, 3, 4, 5])

    def test_every_image_cell_tier_and_s28_contract_has_positive_synthetic_evidence(self):
        outputs = {}
        for image in xl.M3_IMAGES:
            with self.subTest(image=image):
                outputs[image] = evidence(self.runs(image))
                ok, detail = xl.m3_verdict(outputs[image], image)
                self.assertTrue(ok, detail)
                self.assertTrue(self.verdict(self.runs(image), image)[0], detail)
        self.assertTrue(xl.m3_matrix_verdict(outputs, staged=True)[0])
        del outputs['signal_frame_public']
        self.assertFalse(xl.m3_matrix_verdict(outputs, staged=True)[0])

    def test_recovered_host_faults_are_accounted_for_before_guest_delivery(self):
        baseline = self.runs()
        self.assertTrue(self.verdict(baseline)[0])
        for mutation in ('extra', 'missing', 'wrong-thread', 'wrong-code', 'wrong-trapno', 'wrong-order',
                         'failed-return', 'missing-recovery', 'duplicate-recovery'):
            with self.subTest(mutation=mutation):
                runs = deepcopy(baseline)
                r = runs['xlate_exact_fault', 'block']
                i = next(i for i, row in enumerate(r.events) if row[2] == 'signal')
                tid, stamp, kind, fields = r.events[i]
                if mutation == 'extra':
                    add(r, 'signal', fields)
                elif mutation == 'missing':
                    r.events.pop(i)
                elif mutation == 'wrong-thread':
                    r.events[i] = tid + 1, stamp, kind, fields
                elif mutation == 'wrong-code':
                    r.events[i] = tid, stamp, kind, (11, 0x10001, 12, fields[3])
                elif mutation == 'wrong-trapno':
                    r.events[i] = tid, stamp, kind, (11, 1, 0, fields[3])
                elif mutation == 'wrong-order':
                    j = next(j for j in range(i + 1, len(r.events)) if r.events[j][2] == 'signal')
                    r.events[i], r.events[j] = r.events[j], r.events[i]
                else:
                    kind = 'host-return' if mutation == 'failed-return' else 'recover'
                    j = next(j for j, row in enumerate(r.events)
                             if row[2] == 'm3' and row[3][4] == kind)
                    t, s, e, f = r.events[j]
                    if mutation == 'failed-return':
                        r.events[j] = t, s, e, (*f[:-1], 22)
                    elif mutation == 'missing-recovery':
                        r.events.pop(j)
                    else:
                        r.events.insert(j, r.events[j])
                    ordinal = 0
                    for j, (t, s, e, f) in enumerate(r.events):
                        if e == 'm3':
                            ordinal += 1
                            r.events[j] = t, s, e, (f[0], ordinal, *f[2:])
                self.assertFalse(self.verdict(runs)[0], mutation)

    def test_successful_host_recovery_can_complete_without_guest_admission(self):
        image = 'xlate_sig_shadow'
        runs = self.runs(image)
        r = runs[image, 'block']
        i = next(i for i, row in enumerate(r.events) if row[2] == 'm3') + 1
        tid = r.pid + 10000
        r.events[i:i] = [(tid, 999, 'signal', (11, 1, 12, 0x7e0000000123)), *[
            (tid, 1000 + j, 'm3', (1, 0, 'shadow', 'query', kind, *fields))
            for j, (kind, fields) in enumerate((('host', (900, 1)),
                ('host-return', (900, 0)), ('recover', (1, 'landing'))))]]
        ordinal = 0
        for i, (t, s, e, f) in enumerate(r.events):
            if e == 'm3':
                ordinal += 1
                r.events[i] = t, s, e, (f[0], ordinal, *f[2:])
        ok, detail = self.verdict(runs, image)
        self.assertTrue(ok, detail)

    def test_every_xi_trap_is_validated_including_no_trap_cells(self):
        for image in ('xlate_exact_fault', 'xlate_sig_edit', 'xlate_sig_async',
                      'xlate_sig_shadow_dfl', 'signal_frame'):
            baseline = self.runs(image)
            self.assertTrue(self.verdict(baseline, image)[0])
            r = baseline[image, 'block']
            traps = [i for i, row in enumerate(r.events) if row[2] == 'xi trap']
            for mutation in ('extra', 'missing', 'form', 'detail', 'rip', 'signo', 'thread'):
                if not traps and mutation != 'extra':
                    continue
                with self.subTest(image=image, mutation=mutation):
                    runs = deepcopy(baseline)
                    r = runs[image, 'block']
                    if mutation == 'extra':
                        add(r, 'xi trap', (5, 1, PC, 11))
                    elif mutation == 'missing':
                        r.events.pop(traps[0])
                    else:
                        i = traps[0]
                        t, s, e, f = r.events[i]
                        f = list(f)
                        if mutation == 'thread':
                            t += 1
                        else:
                            f[('form', 'detail', 'rip', 'signo').index(mutation)] += 1
                        r.events[i] = t, s, e, tuple(f)
                    ok, detail = self.verdict(runs, image)
                    self.assertFalse(ok)
                    self.assertIn('XI trap record', detail)

    @staticmethod
    def async_pcs(run, pcs):
        for i, (t, s, e, f) in enumerate(run.events):
            if e == 'm3' and f[4] == 'state':
                words = list(f)
                words[8 + xl.M3_STATE_FIELDS.index('rip')] = pcs[int(f[6]) - 1]
                run.events[i] = t, s, e, tuple(words)
            elif e == 'm3' and f[4] == 'interrupted-path':
                words=list(f); words[10]=pcs[int(f[5])-1]
                run.events[i]=t,s,e,tuple(words)

    def test_fatal_xi_trap_pc_uses_native_trap_boundary_not_profile_site(self):
        image = 'xlate_sig_shadow_dfl'
        baseline = self.runs(image)
        for mode in xl.m3_modes(image)[2:]:
            r = baseline[image, mode]
            i = next(i for i, row in enumerate(r.events)
                     if row[2] == 'm3' and row[3][4] == 'profile')
            t, s, e, f = r.events[i]
            r.events[i] = t, s, e, (*f[:-1], 0x400111)
        ok, detail = self.verdict(baseline, image)
        self.assertTrue(ok, detail)
        for mode in ('native1', 'native2', 'block'):
            runs = deepcopy(baseline)
            r = runs[image, mode]
            r.events = [row for row in r.events if row[2] != 'fatal-site']
            self.assertFalse(self.verdict(runs, image)[0])
        runs = deepcopy(baseline)
        r = runs[image, 'native2']
        r.events = [(t, s, e, (0x400301,) if e == 'fatal-site' else f)
                    for t, s, e, f in r.events]
        self.assertIn('different native fatal trap site', self.verdict(runs, image)[1])

    def test_async_calibrates_each_frame_at_its_authored_boundary(self):
        for image in ('xlate_sig_async', 'xlate_sig_async_public'):
            runs = self.runs(image)
            a, b, c, d, e, f = [0x400200 + i * 16 for i in range(6)]
            self.async_pcs(runs[image, 'native1'], (a, b, c))
            self.async_pcs(runs[image, 'native2'], (d, e, f))
            for mode in xl.m3_modes(image)[2:]:
                self.async_pcs(runs[image, mode], (d, b, f))
            self.assertTrue(self.verdict(runs, image)[0])
            uncovered = deepcopy(runs)
            self.async_pcs(uncovered[image, 'block'], (e, b, f))
            ok, detail = self.verdict(uncovered, image)
            self.assertFalse(ok)
            self.assertIn('lacks native calibration', detail)
            if image == 'xlate_sig_async':
                # An authored boundary without a native baseline is not compared:
                # NOT EXERCISED. A mismatch at a calibrated frame still fails.
                rows = []
                xl.m3_verdict(evidence(uncovered), image, cell_results=rows)
                block = next(row for row in rows if row['tier'] == 'block')
                self.assertEqual(block['status'], 'NOT EXERCISED', block)
                r = uncovered[image, 'block']
                i = next(i for i, row in enumerate(r.events)
                         if row[2] == 'm3' and row[3][4] == 'state' and int(row[3][6]) == 2)
                t, s, kind, words = r.events[i]
                words = list(words); words[8] += 1
                r.events[i] = t, s, kind, tuple(words)
                rows = []
                xl.m3_verdict(evidence(uncovered), image, cell_results=rows)
                block = next(row for row in rows if row['tier'] == 'block')
                self.assertEqual(block['status'], 'FAIL', block)
                self.assertIn('divergence at async boundary', '; '.join(block['reasons']))
            invalid = deepcopy(runs)
            for mode in xl.m3_modes(image):
                self.async_pcs(invalid[image, mode], (a + 1, b, c))
            self.assertIn('outside authored boundaries', self.verdict(invalid, image)[1])
            mismatch = deepcopy(runs)
            r = mismatch[image, 'block']
            i = next(i for i, row in enumerate(r.events) if row[2] == 'm3' and row[3][4] == 'state')
            t, s, kind, words = r.events[i]
            words = list(words); words[8] += 1
            r.events[i] = t, s, kind, tuple(words)
            self.assertIn('divergence at async boundary', self.verdict(mismatch, image)[1])
            out = evidence(runs)
            symbol = next(line for line in out.splitlines() if line.startswith('XL-M3-SYMBOL'))
            for wrong in (out.replace(symbol + '\n', ''), out + symbol + '\n'):
                self.assertIn('authored async boundaries', xl.m3_verdict(wrong, image)[1])

    def test_runtime_delivery_import_is_required_once_in_build_order(self):
        for mutation in ('missing', 'duplicate', 'wrong-sequence', 'late', 'native-report'):
            runs = self.runs()
            mode = 'native1' if mutation == 'native-report' else 'block'
            run = runs['xlate_exact_fault', mode]
            rows = list(run.events)
            target = next(i for i, row in enumerate(rows)
                          if row[2] == 'm3' and row[3][4] == ('build' if mutation == 'native-report' else 'deliver'))
            row = rows[target]
            if mutation == 'missing':
                del rows[target]
            elif mutation == 'duplicate':
                rows.insert(target, row)
            elif mutation == 'late':
                del rows[target]
                boundary = next(i for i, r in enumerate(rows) if r[2] == 'm3' and r[3][4] == 'return417')
                rows.insert(boundary + 1, row)
            elif mutation == 'wrong-sequence':
                rows[target] = (*row[:3], (*row[3][:-1], 999))
            else:
                rows.insert(target + 1, (*row[:3], (*row[3][:4], 'deliver', 1)))
            # Keep ordinals intact: the semantic check must fail.
            ordinal = 0
            for i, row in enumerate(rows):
                if row[2] == 'm3':
                    ordinal += 1
                    rows[i] = (*row[:3], (row[3][0], ordinal, *row[3][2:]))
            run.events = rows
            with self.subTest(mutation=mutation):
                self.assertFalse(xl.m3_verdict(evidence(runs), 'xlate_exact_fault')[0])

    def test_return417_requires_frozen_context_flag_four(self):
        baseline = self.runs('xlate_sig_edit')
        self.assertTrue(self.verdict(baseline, 'xlate_sig_edit')[0])
        for flag in (0, 1, 2, 12):
            runs = deepcopy(baseline)
            r = runs['xlate_sig_edit', 'block']
            i = next(i for i, row in enumerate(r.events)
                     if row[2] == 'm3' and row[3][4] == 'return417')
            t, s, e, f = r.events[i]
            r.events[i] = t, s, e, (*f[:-1], flag)
            self.assertIn('417/CONTEXT', self.verdict(runs, 'xlate_sig_edit')[1])

    def test_amd_x87_metadata_is_exact(self):
        image = 'xlate_sig_edit'
        baseline = self.runs(image)
        self.assertTrue(self.verdict(baseline, image)[0])
        for byte in range(6, 24):
            with self.subTest(byte=byte):
                runs = deepcopy(baseline)
                r = runs[image, 'block']
                i = next(i for i, row in enumerate(r.events)
                         if row[2] == 'm3' and row[3][4] == 'state')
                t, s, e, f = r.events[i]
                words = list(f)
                fp = bytearray.fromhex(words[-2])
                fp[byte] ^= 1
                words[-2] = fp.hex()
                r.events[i] = t, s, e, tuple(words)
                self.assertFalse(self.verdict(runs, image)[0])

    def test_section_6_4_negative_cases(self):
        baseline = self.runs()
        # Every mutation has an independently green starting point.
        self.assertTrue(self.verdict(baseline)[0])
        def record(r, kind):
            return next(i for i, row in enumerate(r.events) if row[2] == 'm3' and row[3][4] == kind)
        def payload(r, kind, index, value):
            i = record(r, kind)
            t, s, e, f = r.events[i]
            f = list(f); f[5 + index] = value
            r.events[i] = t, s, e, tuple(f)
        def drop(r, kind):
            r.events.pop(record(r, kind))
        def resequence(r):
            ordinal = 0
            for i, (t, s, e, f) in enumerate(r.events):
                if e == 'm3':
                    ordinal += 1
                    r.events[i] = t, s, e, (f[0], ordinal, *f[2:])
        mutations = {
            'missing-handler': lambda r: setattr(r, 'stdout', r.stdout.replace(b'handler\n', b'', 1)),
            'missing-417': lambda r: drop(r, 'return417'),
            'missing-continuation': lambda r: setattr(r, 'stdout', r.stdout.replace(b'continuation\n', b'', 1)),
            'wrong-RIP': lambda r: payload(r, 'state', 3 + xl.M3_STATE_FIELDS.index('rip'), 0x110009999),
            'wrong-GPR': lambda r: payload(r, 'state', 3, 999),
            'wrong-flags': lambda r: payload(r, 'state', 3 + xl.M3_STATE_FIELDS.index('rflags'), 0),
            'wrong-vector': lambda r: payload(r, 'state', 3 + len(xl.M3_STATE_FIELDS), 'ab'*512),
            'stale-FP': lambda r: payload(r, 'state', 2, 0),
            'lost-event': lambda r: drop(r, 'admit'),
            'wrong-queue-order': lambda r: payload(r, 'build', 0, 33),
            'ordinary-retval-overwrites-CONTEXT': lambda r: payload(r, 'return417', 2, 0),
            'replayed-host-token': lambda r: payload(r, 'host-return', 0, 0x999),
            'absent-tier': lambda r: drop(r, 'profile'),
            'false-region': lambda r: payload(r, 'profile', 2, 0),
            'unexpected-census': lambda r: r.native.update(open=1),
            'diagnostic-as-pass': lambda r: add(r, 'xi report', (8, 1, 1, 1)),
            'stale-containment': lambda r: add(r, 'xi contained', (11, 1, PC)),
            'missing-classifier': lambda r: drop(r, 'recover'),
            'unexpected-signal': lambda r: add(r, 'signal', (9, 0, 0, 0)),
            'missing-output-writes': lambda r: setattr(r, 'events', [row for row in r.events
                if not (row[2] in ('entry', 'return') and row[3][0] == 'write')]),
            'missing-terminal-exit': lambda r: setattr(r, 'events', [row for row in r.events
                if not (row[2] == 'entry' and row[3][0] == '_exit')]),
            'no-actual-417': lambda r: setattr(r, 'events', [row for row in r.events
                if not (row[2] in ('entry', 'return') and row[3][0] == 'orbis_sigreturn')]),
        }
        for name, mutation in mutations.items():
            with self.subTest(case=name):
                runs = deepcopy(baseline)
                mutation(runs['xlate_exact_fault', 'block'])
                resequence(runs['xlate_exact_fault', 'block'])
                self.assertFalse(self.verdict(runs)[0], name)
        for mode in ('native1', 'native2', 'region', 'compiled_helper', 'lifter_fetch'):
            runs = deepcopy(baseline); del runs['xlate_exact_fault', mode]
            self.assertFalse(self.verdict(runs)[0], mode)
        for ending in ('XL-TRACE-END', 'xl-cleanup-rc=0'):
            self.assertFalse(xl.m3_verdict(evidence(baseline).replace(ending, ''), 'xlate_exact_fault')[0])
        runs = deepcopy(baseline)
        r = runs['xlate_exact_fault', 'block']
        i = record(r, 'admit'); r.events.insert(i, r.events[i])
        self.assertFalse(self.verdict(runs)[0])
        self.assertFalse(xl.m3_matrix_verdict({}, staged=False)[0])
        self.assertFalse(xl.m3_matrix_verdict({'xlate_exact_fault': evidence(baseline)}, staged=True)[0])

    def test_unknown_versions_pin_profile_and_grammar_fail_closed(self):
        baseline = self.runs()
        out = evidence(baseline)
        for wrong in (out.replace(' m3 1 ', ' m3 2 ', 1),
                      out.replace(f'xi register-process {xl.XI_VERSION}', 'xi register-process 2', 1),
                      out.replace('XL-TRACE-END', '9 9 9 unknown 0\nXL-TRACE-END')):
            self.assertFalse(xl.m3_verdict(wrong, 'xlate_exact_fault')[0])
        for pin in (0, PIN ^ 1):
            rs = deepcopy(baseline); r = rs['xlate_exact_fault', 'block']
            r.events = [(t, s, e, (5, f[1], pin, f[3])
                         if e == 'xi report' and f[0] == 5 else f) for t, s, e, f in r.events]
            self.assertFalse(self.verdict(rs)[0])

    def test_public_errors_do_not_echo_raw_parse_or_lift_payload(self):
        image = 'xlate_exact_fault_public'
        baseline = self.runs(image)
        for raw in ('999 9 9 signal 0x76543210abcd',
                    f'{baseline[image,"block"].pid} 9 9 xi report 4 0x76543210abcd 0x9090 0xcc'):
            out = evidence(baseline).replace('XL-TRACE-END', raw + '\nXL-TRACE-END')
            private = []
            ok, detail = xl.m3_verdict(out, image, private_details=private)
            self.assertFalse(ok)
            self.assertNotIn('76543210abcd', detail)
            self.assertNotIn('9090', detail)

    def test_delivery_knob_restores_both_initial_states_after_failure_or_signal(self):
        cleanup = re.search(r'xl_cleanup\(\) \{.*?\n\}', xl.XLATE, re.S)[0]
        for saved in (0, 1):
            for interrupted in (False, True):
                script = f'''xl_v3=1; xl_dt=; xl_runner=; xl_sampler=
xl_manifest=saved; xl_match=old; xl_translator=/old; xl_flags=0; xl_core=1; xl_delivery={saved}
sysctl() {{ printf '%s\\n' "$1" >&2; [ "$1" != debug.sce_xlate.match=old ]; }}
{cleanup}
trap 'xl_cleanup' EXIT
trap 'exit 7' TERM
''' + ('kill -TERM $$\n' if interrupted else 'exit 9\n')
                result = subprocess.run(['sh'], input=script, text=True, capture_output=True, timeout=5)
                self.assertIn(result.returncode, (1, 7, 9))
                self.assertEqual(result.stderr.splitlines(), [
                    'debug.sce_xlate.exec_manifest=saved', 'debug.sce_xlate.match=old', 'debug.sce_xlate.translator=/old',
                    'debug.sce_xlate.start_flags=0', f'debug.sce_xlate.guest_signals={saved}',
                    'kern.coredump=1'])

    def test_shell_requires_observers_and_profiles_with_finite_budgets(self):
        for image in xl.M3_IMAGES:
            command = xl.m3_command(image)
            subprocess.run(['sh', '-n'], input=command, text=True, check=True)
            self.assertIn('test -s /root/orbis/m3t1-observer.d || exit 1', command)
            self.assertIn('timeout -k 2 20 /root/orbis/m3t1-profile', command)
            self.assertIn('xl_delivery=$(sysctl -n debug.sce_xlate.guest_signals)', command)
            self.assertIn('debug.sce_xlate.guest_signals=$xl_delivery', command)
            for mode in xl.m3_modes(image):
                if xl.m3_skip_reason(image, mode):
                    self.assertNotIn(f'xl_run {image} {mode}', command)
                    self.assertIn(f'XL-M3-NOT-EXERCISED {image} {mode}', command)
                else:
                    self.assertIn(f'xl_run {image} {mode}', command)
            active = [mode for mode in xl.m3_modes(image) if not xl.m3_skip_reason(image, mode)]
            self.assertGreater(xl.m3_budget(image), len(active)*60)


class M2t3Trace(unittest.TestCase):
    """Authored relations; no timestamps, firmware or VM execution."""
    def record(self, image, mode):
        if image == 'xlate_lk_time':
            return struct.pack('<42Q', 0x54494d453354, 1, 1000000, *([1]*21),
                               *([100 if mode == 'native1' else 200, 0]*9))
        if image == 'xlate_lk_mxcsr':
            sticky = 0 if mode == 'xlate' else 0x30
            words = [0x3152584d, 0x9fc0, 0x37f, 0x9fc0, 0x37f, 1, 1, 0x9fc0, 0x37f, 0,
                     0 if mode == 'xlate' else 7]
            for i, mx in enumerate((0x9fc0, 0x1f80, 0x9fc0, 0x1f80)):
                words += [mx, 0xfffffffffffff if i % 2 else 0, i % 2, mx, sticky, 0x37f, 1]
            return struct.pack('<39Q', *words)
        xcr0, table = xl._sony_cpu_reference()
        words = [0x33504358, 1, 4, 200]
        for i, (role, phase) in enumerate(((0, 0), (1, 0), (0, 1), (1, 1))):
            slot = role if mode == 'xlate' else (i + (2 if mode == 'native1' else 3)) % 8
            words += [role, phase, slot, slot, xcr0, 0]
            for (leaf, sub), row in zip(xl.CPU_QUERIES, table):
                row = list(row)
                if leaf == 1:
                    row[1] |= slot << 24
                elif leaf == 0xb:
                    row[3] = slot
                elif leaf == 0x8000001e and mode != 'xlate':
                    row[0] = row[1] = slot
                words += row
        return struct.pack('<204I', *words)

    def runs(self, image):
        runs = SonyTrace().runs('xlate_lk_thr')
        result = {}
        for r in runs.values():
            r.fixture = image
            # Reuse original per-thread/RDX evidence, with a complete authored
            # record write before exit. These fixtures have no invalid-fd marker,
            # except the CPU witness whose source explicitly emits it.
            tail = [row for row in r.events if row[2] == 'exit' or
                    row[2] == 'entry' and row[3][0] == '_exit']
            r.events = [row for row in r.events if row not in tail and
                        not (image != 'xlate_lk_cpuid' and row[2] in ('entry', 'return')
                             and row[3][0] == 'write')]
            r.stdout = self.record(image, r.mode)
            call(r, 'write', (1, PC+64, len(r.stdout), 0, 0, 0), len(r.stdout))
            for t, s, e, f in tail:
                add(r, e, f, t)
            result[image, r.mode] = r
        return result

    def out(self, runs):
        return SonyTrace().out(runs)

    def verdict(self, runs, image):
        return xl.sony_verdict(self.out(runs), image)

    def set_word(self, r, offset, value, fmt='<Q'):
        data = bytearray(r.stdout)
        struct.pack_into(fmt, data, offset, value)
        r.stdout = bytes(data)

    def image_runs(self, image):
        return (self.lazy_runs(image.removeprefix('xlate_lk_lazy_'))
                if image.startswith('xlate_lk_lazy_') else self.runs(image))

    def image_verdict(self, rs, image):
        out = self.lazy_out(rs) if image.startswith('xlate_lk_lazy_') else self.out(rs)
        return xl.sony_verdict(out, image)

    def test_every_sony_differential_requires_exactly_one_current_registration(self):
        version = xl.XI_VERSION
        for image in xl.SONY_IMAGES:
            baseline = (SonyTrace().runs(image) if image in xl.M2T1_IMAGES
                        else self.image_runs(image))
            self.assertTrue(self.image_verdict(baseline, image)[0], image)
            for versions in ((), (3,), (version + 1,), ((1 << 32) | version,),
                             (version, version), (version, 3), (3, version)):
                with self.subTest(image=image, versions=versions):
                    rs = deepcopy(baseline)
                    r = rs[image, 'xlate']
                    r.events = [(t, s, e, (v,)) if e == 'xi register-process' else (t, s, e, f)
                                for t, s, e, f in r.events
                                for v in (versions if e == 'xi register-process' else (None,))]
                    ok, detail = self.image_verdict(rs, image)
                    self.assertFalse(ok)
                    self.assertIn(f'expected exactly one register-process {version}', detail)

    @staticmethod
    def prefix_stdout(r, prefix=b'authored module diagnostic\xff\n'):
        pos = next(i for i, row in enumerate(r.events)
                   if row[2] == 'entry' and row[3][:2] == ('write', 1))
        end = len(r.events)
        call(r, 'write', (1, PC+96, len(prefix), 0, 0, 0), len(prefix))
        packet = r.events[end:]
        r.events = r.events[:pos] + packet + r.events[pos:end]
        r.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(r.events)]
        r.stdout = prefix + r.stdout

    def test_all_payloads_accept_equal_traced_prefix_without_mutating_evidence(self):
        for image in xl.SONY_VALIDATORS:
            with self.subTest(image=image):
                rs = self.image_runs(image)
                for r in rs.values():
                    # Multiple writes, arbitrary bytes and record-like text
                    # must not confuse boundary extraction or lazy ASCII parsing.
                    self.prefix_stdout(r, b'own log: TIME3T MXR1 XCP3 xlate-lazy: state\n')
                    self.prefix_stdout(r)
                before = deepcopy(rs)
                ok, detail = self.image_verdict(rs, image)
                self.assertTrue(ok, detail)
                self.assertEqual(rs, before)
                if image == 'xlate_lk_mxcsr':
                    self.assertIn('7/7/0', detail)

    def test_all_payloads_reject_differing_prefix_in_each_leg(self):
        for image in xl.SONY_VALIDATORS:
            for mode in ('native1', 'native2', 'xlate'):
                with self.subTest(image=image, mode=mode):
                    rs = self.image_runs(image)
                    for r in rs.values():
                        self.prefix_stdout(r)
                    r = rs[image, mode]
                    r.stdout = b'A' + r.stdout[1:]  # same write sizes
                    ok, detail = self.image_verdict(rs, image)
                    self.assertFalse(ok)
                    self.assertIn('stdout bytes differ', detail)
                    if mode != 'xlate':
                        self.assertIn('native1 vs native2 failed', detail)

    def test_all_payloads_reject_missing_record_despite_long_equal_prefix(self):
        for image in xl.SONY_VALIDATORS:
            for mode in ('native1', 'native2', 'xlate'):
                for remove_writes in (False, True):
                    with self.subTest(image=image, mode=mode, remove_writes=remove_writes):
                        rs = self.image_runs(image)
                        for r in rs.values():
                            self.prefix_stdout(r, b'authored module output\n' * 50)
                        r = rs[image, mode]
                        writes = [i for i, row in enumerate(r.events)
                                  if row[2] == 'entry' and row[3][:2] == ('write', 1)]
                        own = writes[-3:] if image.startswith('xlate_lk_lazy_') else writes[-1:]
                        size = sum(r.events[i][3][3] for i in own)
                        r.stdout = r.stdout[:-size]
                        if remove_writes:
                            removed = {j for i in own for j in (i, i+1)}
                            r.events = [row for i, row in enumerate(r.events) if i not in removed]
                        self.assertFalse(self.image_verdict(rs, image)[0])

    def test_all_payloads_require_record_last_and_account_for_prefix_writes(self):
        for image in xl.SONY_VALIDATORS:
            for change in ('suffix', 'untraced-prefix', 'short-prefix-return', 'prefix-error'):
                with self.subTest(image=image, change=change):
                    rs = self.image_runs(image)
                    for r in rs.values():
                        self.prefix_stdout(r)
                        if change == 'suffix':
                            r.stdout += b'extra\n'
                            call(r, 'write', (1, PC+96, 6, 0, 0, 0), 6)
                        elif change == 'untraced-prefix':
                            r.stdout = b'extra\n' + r.stdout
                        else:
                            pos = next(i for i, row in enumerate(r.events)
                                       if row[2] == 'entry' and row[3][:2] == ('write', 1)) + 1
                            t, s, e, f = r.events[pos]
                            r.events[pos] = (t, s, e, (f[0], f[1]-1, f[2],
                                                      5 if change == 'prefix-error' else 0))
                    self.assertFalse(self.image_verdict(rs, image)[0])

    def test_new_binary_witnesses_pass_with_only_declared_variation(self):
        for image in ('xlate_lk_time', 'xlate_lk_mxcsr', 'xlate_lk_cpuid'):
            with self.subTest(image=image):
                rs = self.runs(image)
                before = deepcopy(rs)
                ok, detail = self.verdict(rs, image)
                self.assertTrue(ok, detail)
                self.assertEqual(rs, before)
                if image == 'xlate_lk_mxcsr':
                    self.assertIn('N1', detail)
                    self.assertIn('7/7/0', detail)

    def join_runs(self, image, waits=1):
        result = {}
        for r in SonyTrace().join_runs(waits).values():
            r.fixture = image
            marker = next(i for i, row in enumerate(r.events)
                          if row[2] == 'entry' and row[3][0] == 'write')
            tail, r.events = r.events[marker:], r.events[:marker]
            if image == 'xlate_lk_time':
                call(r, 'orbis_sysctl', (PC, 2, PC+8, PC+16, 0, 0))
            elif image == 'xlate_lk_mxcsr':
                call(r, 'dynlib_get_proc_param', (PC, 0, 0, 0, 0, 0))
            r.stdout = self.record(image, r.mode)
            call(r, 'write', (1, PC+96, len(r.stdout), 0, 0, 0), len(r.stdout))
            r.events += tail if image == 'xlate_lk_cpuid' else tail[2:]
            r.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(r.events)]
            result[image, r.mode] = r
        return result

    def test_v6d_join_rule_covers_only_completed_child_waits_before_fixture_boundary(self):
        for image in ('xlate_lk_time', 'xlate_lk_mxcsr', 'xlate_lk_cpuid'):
            for waits in (1, 3):
                rs = self.join_runs(image, waits)
                before = deepcopy(rs)
                with patch.dict(xl.SONY_JOIN_NORMALIZATION, {}, clear=True):
                    self.assertFalse(self.verdict(rs, image)[0])
                ok, detail = self.verdict(rs, image)
                self.assertTrue(ok, detail)
                self.assertIn('join-exit-word-wait-v6d', detail)
                self.assertEqual(rs, before)
            for change in ('word', 'operation', 'child', 'timeout', 'extra-arg',
                           'result', 'errno', 'rdx', 'no-completion', 'no-origin',
                           'past-boundary', 'intervening-call', 'sleep'):
                with self.subTest(image=image, change=change):
                    rs = self.join_runs(image)
                    r = rs[image, 'xlate']
                    pos = next(i for i, row in enumerate(r.events)
                               if row[2] == 'entry' and row[3][0] == 'orbis_umtx_op')
                    args = {'word': (1, PC+72), 'operation': (2, 3),
                            'child': (3, 0), 'timeout': (4, PC), 'extra-arg': (6, 1)}
                    if change in args:
                        index, value = args[change]
                        fields = list(r.events[pos][3])
                        fields[index] = value
                        r.events[pos] = (*r.events[pos][:3], tuple(fields))
                    elif change in ('result', 'errno', 'rdx'):
                        fields = list(r.events[pos+1][3])
                        fields[{'result': 1, 'rdx': 2, 'errno': 3}[change]] = 1
                        r.events[pos+1] = (*r.events[pos+1][:3], tuple(fields))
                    elif change in ('no-completion', 'no-origin'):
                        r.events = [row for row in r.events if not (
                            row[2] == 'idwrite' if change == 'no-completion' else
                            row[2] == 'idout' and row[3][1] == 'created-tid')]
                    elif change == 'past-boundary':
                        pair = r.events[pos:pos+2]
                        del r.events[pos:pos+2]
                        boundary = next(i for i in range(pos, len(r.events))
                                        if r.events[i][0] == pair[0][0]
                                        and r.events[i][2] == 'entry')
                        r.events[boundary+2:boundary+2] = pair
                    else:
                        end = len(r.events)
                        call(r, 'nanosleep' if change == 'sleep' else 'getpid',
                             (PC, 0, 0, 0, 0, 0))
                        packet, r.events = r.events[end:], r.events[:end]
                        r.events[pos+2:pos+2] = packet
                    r.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(r.events)]
                    self.assertFalse(self.verdict(rs, image)[0])

    def test_cpu_join_boundary_uses_record_after_module_stdout(self):
        image = 'xlate_lk_cpuid'
        rs = self.join_runs(image)
        for r in rs.values():
            self.prefix_stdout(r)
            # Put the same module diagnostic before join's optional wait.
            # The first stdout write follows creation but is not the record.
            pos = next(i for i, row in enumerate(r.events)
                       if row[2] == 'entry' and row[3][:2] == ('write', 1))
            packet = r.events[pos:pos+2]
            del r.events[pos:pos+2]
            end = next(i for i, row in enumerate(r.events)
                       if row[2] == 'idout' and row[3][:2] == ('orbis_thr_new', 'end'))
            r.events[end+1:end+1] = packet
            r.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(r.events)]
        before = deepcopy(rs)
        ok, detail = self.verdict(rs, image)
        self.assertTrue(ok, detail)
        self.assertEqual(rs, before)

    def test_cpu_join_boundary_keeps_intervening_stdout_and_duplicate_records_exact(self):
        image = 'xlate_lk_cpuid'
        for prefix in (b'authored diagnostic\n', b'D' * 816):
            with self.subTest(size=len(prefix)):
                rs = self.join_runs(image)
                for r in rs.values():
                    # A diagnostic after the wait interrupts the contiguous
                    # pre-record suffix. A second record-sized write is ambiguous.
                    self.prefix_stdout(r, prefix)
                before = deepcopy(rs)
                ok, detail = self.verdict(rs, image)
                self.assertFalse(ok, detail)
                self.assertEqual(rs, before)

    def test_cpu_join_rule_keeps_child_mutex_wait_exact(self):
        image = 'xlate_lk_cpuid'
        for modes in (('native1',), ('native2',), ('xlate',), ('native1', 'native2'),
                      ('native1', 'native2', 'xlate')):
            with self.subTest(modes=modes):
                rs = self.join_runs(image)
                for mode in modes:
                    r = rs[image, mode]
                    pos = next(i for i, row in enumerate(r.events)
                               if row[2] == 'entry' and row[3][0] == 'thr_exit')
                    child, _, _, fields = r.events[pos]
                    word = fields[1]
                    end = len(r.events)
                    add(r, 'entry', ('orbis_umtx_op', word+8, 17, 0, 0, 0, 0), child)
                    add(r, 'return', ('orbis_umtx_op', 0, 0, 0), child)
                    packet = r.events[end:]
                    r.events = r.events[:pos] + packet + r.events[pos:end]
                    r.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(r.events)]
                before = deepcopy(rs)
                ok, detail = self.verdict(rs, image)
                # Equal mutex activity compares exactly; it is never optional.
                self.assertEqual(ok, len(modes) == 3, detail)
                if len(modes) != 3 and image == 'xlate_lk_mxcsr':
                    self.assertIn('M2T_JOIN_MUTEX_PATH_UNRESOLVED', detail)
                self.assertEqual(rs, before)

    def test_time_rejects_each_predicate_and_every_overwide_or_outside_bracket(self):
        image = 'xlate_lk_time'
        for word in range(42):
            rs = self.runs(image)
            for r in rs.values():
                self.set_word(r, word*8, 0 if word < 24 else 1000001)
            self.assertFalse(self.verdict(rs, image)[0], word)
        for cap in (0, 999999, 1000001, (1 << 64)-1):
            rs = self.runs(image)
            for r in rs.values():
                self.set_word(r, 16, cap)
            self.assertFalse(self.verdict(rs, image)[0])

    def test_mxcsr_rejects_binding_defaults_numeric_controls_parse_and_restoration(self):
        image = 'xlate_lk_mxcsr'
        # Only the independently bounded sticky observations and recomputed N1
        # bitmap can vary. Every other word must be checked, even if all three
        # legs contain the same bad result.
        for word in range(39):
            if word in (15, 22, 29, 36):
                continue
            rs = self.runs(image)
            for r in rs.values():
                old = struct.unpack('<39Q', r.stdout)[word]
                self.set_word(r, word*8, old ^ 1)
            self.assertFalse(self.verdict(rs, image)[0], word)
        for word in (15, 22, 29, 36):
            rs = self.runs(image)
            for r in rs.values():
                self.set_word(r, word*8, 64)
            self.assertFalse(self.verdict(rs, image)[0])

    def test_cpu_checks_every_bit_including_unmasked_ids_topology_tails_and_xcr0(self):
        image = 'xlate_lk_cpuid'
        # Structural fields, feature words, all IDs, XCR0 and AUX are covered.
        for word in range(204):
            rs = self.runs(image)
            r = rs[image, 'xlate']
            old = struct.unpack('<204I', r.stdout)[word]
            self.set_word(r, word*4, old ^ 1, '<I')
            self.assertFalse(self.verdict(rs, image)[0], word)
        # Internally consistent but wrong child slot must also fail.
        rs = self.runs(image)
        r = rs[image, 'xlate']
        r.stdout = self.record(image, 'native1')
        self.assertFalse(self.verdict(rs, image)[0])
        xcr0, table = xl._sony_cpu_reference()
        self.assertEqual(xcr0, 7)
        self.assertEqual(table[1][0], 0x710f31)
        self.assertEqual([table[i][2] for i in (4, 5, 6)], [2, 3, 255])
        self.assertEqual(table[7], (0, 0, 0, 0))  # absent 1F redirects to zero leaf E/0
        self.assertEqual(table[8], (0, 0, 0, 0))  # D/255 invalid

    def test_cpu_native_topology_is_relational_and_keeps_every_other_bit(self):
        image = 'xlate_lk_cpuid'
        rs = self.runs(image)
        ok, detail = self.verdict(rs, image)
        self.assertTrue(ok, detail)
        self.assertIn('CPU rule: reference-slot-topology-v1', detail)
        # Native may migrate between brackets and run on any of eight cores;
        # each bracket must have coherent AUX/leaf-1/B/AMD IDs. The guest keeps
        # slots 0/1 and its reference AMD reply when TopoExt is unadvertised.
        for mode in ('native1', 'native2'):
            for word in range(204):
                rs = self.runs(image)
                r = rs[image, mode]
                old = struct.unpack('<204I', r.stdout)[word]
                self.set_word(r, word*4, old ^ 1, '<I')
                self.assertFalse(self.verdict(rs, image)[0], (mode, word))
        # A native slot-zero AMD reply cannot stand in for a nonzero CPU ID.
        rs = self.runs(image)
        r = rs[image, 'native1']
        for offset in (4 + 6 + 10*4, 4 + 6 + 10*4 + 1):
            self.set_word(r, offset*4, 0, '<I')
        self.assertFalse(self.verdict(rs, image)[0])

    def test_cpu_native_all_eight_slots_are_checked_before_canonicalization(self):
        image = 'xlate_lk_cpuid'
        for slot in range(8):
            r = self.runs(image)[image, 'native1']
            expected = xl._sony_cpu_payload(r)
            words = list(struct.unpack('<204I', r.stdout))
            for i in range(4):
                start = 4 + 50*i
                words[start+2:start+4] = [slot, slot]
                for j, (leaf, _) in enumerate(xl.CPU_QUERIES):
                    pos = start + 6 + 4*j
                    if leaf == 1:
                        words[pos+1] = words[pos+1] & 0xffffff | slot << 24
                    elif leaf == 0xb:
                        words[pos+3] = slot
                    elif leaf == 0x8000001e:
                        words[pos:pos+2] = [slot, slot]
            r.stdout = struct.pack('<204I', *words)
            self.assertEqual(xl._sony_cpu_payload(r), expected, slot)

    def test_binary_records_reject_missing_evidence_exit70_and_unexpected_signal(self):
        for image in ('xlate_lk_time', 'xlate_lk_mxcsr', 'xlate_lk_cpuid'):
            for mode in ('native1', 'native2', 'xlate'):
                for change in ('empty', 'short', 'extra', 'write', 'return', 'child',
                               'exit', 'status70', 'signal', 'marker'):
                    if change == 'marker' and image != 'xlate_lk_cpuid':
                        continue
                    with self.subTest(image=image, mode=mode, change=change):
                        rs = self.runs(image)
                        r = rs[image, mode]
                        if change in ('empty', 'short', 'extra'):
                            r.stdout = b'' if change == 'empty' else r.stdout[:-1] if change == 'short' else r.stdout+b'\0'
                        elif change == 'status70':
                            r.status = 70
                        elif change == 'signal':
                            add(r, 'signal', (10, 3, 9, PC))
                        else:
                            r.events = [row for row in r.events if not (
                                change == 'write' and row[2] == 'entry' and row[3][0:2] == ('write', 1) or
                                change == 'return' and row[2] == 'return' and row[3][0:2] == ('write', len(r.stdout)) or
                                change == 'child' and row[2] == 'entry' and row[3][0] == 'thr_exit' or
                                change == 'exit' and row[2] == 'exit' or
                                change == 'marker' and row[2] in ('entry', 'return') and row[3][0] == 'write'
                                and row[3][1] == (1 << 64)-1)]
                        self.assertFalse(self.verdict(rs, image)[0])

    def test_new_fixtures_keep_exact_sysctl_numbers_returns_waits_and_first_divergence(self):
        for image in ('xlate_lk_time', 'xlate_lk_mxcsr', 'xlate_lk_cpuid'):
            for name, args in (('__sysctl', (PC, 2, PC+8, PC+16, 0, 0)),
                               ('orbis_umtx_op', (PC, 2, 0, 0, 0, 0)),
                               ('clock_gettime', (15, PC, 0, 0, 0, 0))):
                rs = self.runs(image)
                for r in rs.values():
                    call(r, name, args)
                self.assertTrue(self.verdict(rs, image)[0])
                r = rs[image, 'xlate']
                t, s, e, f = r.events[-2]
                r.events[-2] = (t, s, e, (f[0], f[1]^1, *f[2:]))
                ok, detail = self.verdict(rs, image)
                self.assertFalse(ok)
                self.assertIn('record', detail)
                self.assertIn('T0 common prefix', detail)

    def lazy_runs(self, mode):
        image = 'xlate_lk_lazy_' + mode
        rs = {}
        for r in SonyTrace().runs().values():
            r.fixture = image
            r.events = [row for row in r.events if row[2] not in ('exit',) and
                        not (row[2] in ('entry', 'return') and row[3][0] in ('write', '_exit'))]
            r.status = 138 if mode == 'real' else 0
            r.host_text = ((0x70001000, 0x70002000),)
            resolver, handle = 0x900000000, 5
            state = ('xlate-lazy: state slot=0x0000000800004000 pending=0x0000000800002016 '
                     'continuation=0x0000000800002016 plt0=0x0000000800002000 '
                     f'resolver=0x{resolver:016x} ordinal=0x0000000000000000 handle=0x{handle:016x}\n')
            ending = {'observe': 'observe done', 'forged': 'forged EINVAL unchanged', 'real': 'real calling'}[mode]
            r.stdout = (state + 'xlate-lazy: pending verified\nxlate-lazy: ' + ending + '\n').encode()
            call(r, 'dynlib_load_prx', (PC, 0, PC+8, 0, 0, 0))
            SonyTrace().output_packet(r, 'dynlib_load_prx', [('handle', 0, handle)])
            for symbol in (PC+32, PC+48):
                call(r, 'dynlib_dlsym', (handle, symbol, PC+16, 0, 0, 0))
            for part in r.stdout.splitlines(keepends=True):
                call(r, 'write', (1, PC+64, len(part), 0, 0, 0), len(part))
            if mode != 'observe':
                add(r, 'entry', ('orbis_mdbg_service', 0x4f504c54, handle, 0, 0, 0, 0))
                guest = resolver+21 if mode == 'real' else PC+2
                host = 0x70001020 if r.mode == 'xlate' else guest
                add(r, 'lazy-rip', (guest, host))
                if mode == 'real':
                    add(r, 'signal', (10, 3, 9, resolver+19))
                add(r, 'lazy-result', (handle, 0, 0 if mode == 'real' else 22))
                add(r, 'return', ('orbis_mdbg_service', 0, 0, 0 if mode == 'real' else 22))
            if mode != 'real':
                call(r, '_exit', returns=False)
            add(r, 'exit', (r.status,))
            if mode == 'real':
                from dynlib_oracle import nid
                r.lazy_diagnostics = (
                    f'dynlib lazy-miss m2t3absent m2t3absent {nid("xlate_lazy_missing")} pid {r.pid} comm xlate_lk_lazy',
                    f'dynlib lazy-context importer xlate_lazy handle {handle} ordinal 0 provider-state absent pid {r.pid}')
            rs[image, r.mode] = r
        return rs

    def lazy_out(self, rs):
        diagnostics = '\n'.join(line for r in rs.values() for line in r.lazy_diagnostics)
        return (self.out(rs) + 'xl-host-text 0x70001000 0x70002000\n'
                'xl-kernel-rc=0\nXL-KERNEL-BEGIN\n' + diagnostics + '\nXL-KERNEL-END\n')

    def test_lazy_three_independent_modes_pass(self):
        for mode in ('observe', 'forged', 'real'):
            rs = self.lazy_runs(mode)
            image = 'xlate_lk_lazy_' + mode
            ok, detail = xl.sony_verdict(self.lazy_out(rs), image)
            self.assertTrue(ok, detail)

    def test_lazy_scopes_load_and_601_evidence_to_own_handle_and_admission(self):
        for mode in ('observe', 'forged', 'real'):
            image = 'xlate_lk_lazy_' + mode
            for change in ('valid', 'missing-own-load', 'failed-own-load', 'duplicate-own-handle'):
                with self.subTest(mode=mode, change=change):
                    rs = self.lazy_runs(mode)
                    for r in rs.values():
                        pos = next(i for i, row in enumerate(r.events)
                                   if row[2] == 'entry' and row[3][0] == 'dynlib_load_prx')
                        if change == 'missing-own-load':
                            del r.events[pos]
                        elif change == 'failed-own-load':
                            t, s, e, f = r.events[pos+1]
                            r.events[pos+1] = (t, s, e, (*f[:3], 22))
                        elif change == 'duplicate-own-handle':
                            SonyTrace().output_packet(r, 'dynlib_load_prx', [('handle', 0, 5)])
                        end = len(r.events)
                        call(r, 'dynlib_load_prx', (PC+16, 0, PC+24, 0, 0, 0))
                        SonyTrace().output_packet(r, 'dynlib_load_prx', [('handle', 0, 6)])
                        call(r, 'orbis_mdbg_service', error=78)
                        packet = r.events[end:]
                        r.events = r.events[:pos] + packet + r.events[pos:end]
                        r.events = [(t, i+1, e, f) for i, (t, _, e, f) in enumerate(r.events)]
                    ok, detail = self.image_verdict(rs, image)
                    self.assertEqual(ok, change == 'valid', detail)

    def test_lazy_accepts_only_exact_syslog_mirrors_with_original_diagnostics(self):
        image = 'xlate_lk_lazy_real'
        for change in ('valid', 'mirror-only', 'duplicate-mirror', 'duplicate-original', 'conflict'):
            with self.subTest(change=change):
                rs = self.lazy_runs('real')
                for r in rs.values():
                    originals = r.lazy_diagnostics
                    mirrors = tuple('Nov  6 12:34:56 own-host kernel: ' + line for line in originals)
                    if change == 'conflict':
                        mirrors = tuple(line.replace('provider-state absent', 'provider-state active')
                                        for line in mirrors)
                    r.lazy_diagnostics = (() if change == 'mirror-only' else originals) + mirrors
                    if change == 'duplicate-mirror':
                        r.lazy_diagnostics += mirrors
                    elif change == 'duplicate-original':
                        r.lazy_diagnostics += originals
                ok, detail = self.image_verdict(rs, image)
                self.assertEqual(ok, change == 'valid', detail)

    def test_lazy_rejects_missing_wrong_or_forged_admission_evidence(self):
        for mode in ('observe', 'forged', 'real'):
            image = 'xlate_lk_lazy_' + mode
            changes = ['short', 'status70', 'nosys', 'missing-exit', 'write', 'load', 'diagnostic']
            if mode != 'observe':
                changes += ['rip', 'result', 'handle', 'ordinal', 'host-rip', 'guest-rip', 'admitted',
                            'wrong-thread', 'syscall-return', 'primary-result']
            if mode == 'real':
                changes += ['signal', 'wrong-signal', 'wrong-code', 'wrong-trap', 'wrong-address', 'resume',
                            'duplicate-diagnostic', 'wrong-provider', 'wrong-nid', 'after-signal']
            else:
                changes += ['unexpected-signal']
            for change in changes:
                with self.subTest(mode=mode, change=change):
                    rs = self.lazy_runs(mode)
                    r = rs[image, 'xlate']
                    if change == 'short':
                        r.stdout = r.stdout[:-1]
                    elif change == 'status70':
                        r.status = 70
                    elif change == 'diagnostic':
                        r.lazy_diagnostics = () if mode == 'real' else ('dynlib lazy-miss wrong pid 600',)
                    elif change == 'duplicate-diagnostic':
                        r.lazy_diagnostics *= 2
                    elif change == 'wrong-provider':
                        r.lazy_diagnostics = tuple(s.replace('absent pid', 'active pid') for s in r.lazy_diagnostics)
                    elif change == 'wrong-nid':
                        r.lazy_diagnostics = tuple(s.replace('m2t3absent m2t3absent', 'm2t3absent other') for s in r.lazy_diagnostics)
                    elif change in ('nosys', 'unexpected-signal', 'resume'):
                        add(r, 'nosys' if change == 'nosys' else 'signal' if change == 'unexpected-signal' else 'entry',
                            (601, PC) if change == 'nosys' else (10, 3, 9, PC) if change == 'unexpected-signal'
                            else ('getpid', 0, 0, 0, 0, 0, 0))
                    elif change == 'after-signal':
                        # Wrongly claiming the signal preceded RIP validation.
                        signal_row = next(row for row in r.events if row[2] == 'signal')
                        r.events.remove(signal_row)
                        r.events.insert(0, signal_row)
                    else:
                        mutated = []
                        for t, s, e, f in r.events:
                            if ((change == 'missing-exit' and e == 'exit') or
                                change == 'write' and e == 'entry' and f[0:2] == ('write', 1) or
                                change == 'load' and e == 'idout' and f[:2] == ('dynlib_load_prx', 'handle') or
                                change == 'syscall-return' and e == 'return' and f[0] == 'orbis_mdbg_service' or
                                change in ('rip', 'result', 'signal') and e == {'rip': 'lazy-rip', 'result': 'lazy-result', 'signal': 'signal'}[change]):
                                continue
                            if e == 'lazy-rip' and change in ('host-rip', 'guest-rip'):
                                f = (f[0]+2, f[1]) if change == 'guest-rip' else (f[0], PC)
                                if mode == 'forged' and change == 'guest-rip':
                                    f = (0x900000000+21, f[1])
                            if e in ('lazy-rip', 'lazy-result') and change == 'wrong-thread':
                                t += 1
                            if e == 'return' and f[0] == 'orbis_mdbg_service' and change == 'primary-result':
                                f = (f[0], 1, *f[2:])
                            if e == 'lazy-result' and change in ('handle', 'ordinal', 'admitted'):
                                f = (f[0]+1, *f[1:]) if change == 'handle' else (f[0], f[1]+1, f[2]) if change == 'ordinal' else (f[0], f[1], 22 if mode == 'real' else 0)
                            if e == 'signal' and change in ('wrong-signal', 'wrong-code', 'wrong-trap', 'wrong-address'):
                                field = {'wrong-signal': 0, 'wrong-code': 1, 'wrong-trap': 2, 'wrong-address': 3}[change]
                                f = tuple(v+1 if i == field else v for i, v in enumerate(f))
                            mutated.append((t, s, e, f))
                        r.events = mutated
                    ok, detail = xl.sony_verdict(self.lazy_out(rs), image)
                    self.assertFalse(ok, detail)

    def test_lazy_supplement_is_required_and_remains_private(self):
        image = 'xlate_lk_lazy_real'
        rs = self.lazy_runs('real')
        out = self.lazy_out(rs)
        for bad in (out.replace('xl-kernel-rc=0', 'xl-kernel-rc=1'),
                    out.replace('XL-KERNEL-END', ''),
                    out.replace('xl-host-text 0x70001000 0x70002000\n', ''),
                    out.replace('dynlib lazy-context', 'other context')):
            self.assertFalse(xl.sony_verdict(bad, image)[0])
        r = rs[image, 'xlate']
        r.stdout = r.stdout.replace(b'pending=0x0000000800002016', b'pending=0x0000000800002017')
        private = []
        ok, detail = xl.sony_verdict(self.lazy_out(rs), image, private_details=private)
        self.assertFalse(ok)
        self.assertNotIn('800002017', detail)
        self.assertTrue(private)

    def test_static_time_requires_the_four_new_progress_predicates(self):
        for offset in (32, 40, 48, 56):
            rs = authored()
            for mode in ('native1', 'native2', 'xlate'):
                self.set_word(rs['xlate_rdtsc', mode], offset, 0)
            self.assertFalse(xl.verdict(evidence(rs), check='xlate_rdtsc')[0])

    def test_lazy_recipe_stages_only_consumer_and_uses_an_isolated_database(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            calls = []
            with patch.object(build, 'run', side_effect=lambda args, **kwargs: calls.append(args)), \
                 patch.object(build, 'check_xlate_lazy') as check:
                target = build.build_xlate_lazy('/own/sdk', root, root/'extra/root/orbis', root/'obj')
            self.assertEqual(target, str(root/'extra/root/orbis/dynlib/xlate_lazy.prx'))
            check.assert_called_once_with(Path(target))
            conversions = [args for args in calls if '--oelf' in args]
            self.assertEqual(len(conversions), 2)
            self.assertNotIn('/extra/', conversions[0][conversions[0].index('--oelf')+1])
            self.assertIn('--emit-import-db', conversions[0])
            self.assertNotIn('--emit-import-db', conversions[1])
            self.assertNotIn('/own/sdk/nids', str(calls))
            self.assertIn('-fplt', calls[-2])
            (root/'extra/system/common/lib').mkdir(parents=True)
            (root/'extra/system/common/lib/m2t3absent.prx').touch()
            with patch.object(build, 'run'), patch.object(build, 'check_xlate_lazy'), self.assertRaises(SystemExit):
                build.build_xlate_lazy('/own/sdk', root, root/'extra/root/orbis', root/'obj')

    def test_lazy_script_passes_mode_matches_binary_and_collects_admission_probes(self):
        for mode in ('observe', 'forged', 'real'):
            script = xl.xlate_sony('xlate_lk_lazy_' + mode)
            self.assertIn('sony "./$3" ' + mode, script)
            self.assertIn('sh "$xl_fixture" "$xl_mode" xlate_lk_lazy', script)
            self.assertIn('debug.sce_xlate.match=xlate_lk_lazy >', script)
            self.assertNotIn('debug.sce_xlate.match=xlate_lk_lazy_' + mode, script)
            self.assertIn('cat /root/orbis/orbis-xlate.text || exit 1', script)
            self.assertIn('m2t3absent*', script)
            self.assertIn('xl_bounded_stop "$xl_dt"', script)
        self.assertIn('fbt::sce_xi_guest_rip:return', xl.DTRACE_SONY)
        self.assertIn('curthread->td_frame->tf_rip', xl.DTRACE_SONY)
        self.assertIn('fbt::sce_dynlib_lazy_miss:return', xl.DTRACE_SONY)


    def test_dynamic_build_stages_every_registered_source_once(self):
        with patch.object(build, 'stage_xlate_text') as text, \
             patch.object(build, 'build_xlate_lazy') as lazy, \
             patch.object(build, 'build_orbsdk_image', return_value='/own/executable') as image, \
             patch.object(build.os, 'replace') as stage:
            build.build_xlate_dynamic('cc', 'lld', '/sdk', '/out', '/dest', '/obj')
        text.assert_called_once_with('/dest/orbis-xlate')
        lazy.assert_called_once_with('/sdk', '/out', '/dest', '/obj')
        self.assertEqual([call.args[-2:] for call in image.call_args_list],
                         [(name+'.c', name) for name in xl.SONY_BINARIES])
        self.assertEqual([call.args[1] for call in stage.call_args_list],
                         ['/dest/'+name for name in xl.SONY_BINARIES])

    def test_translator_text_ranges_come_only_from_own_executable_segments(self):
        data = bytearray(64 + 3*56)
        struct.pack_into('<Q', data, 0x20, 64)
        struct.pack_into('<H', data, 0x38, 3)
        for i, (flags, lo, size) in enumerate(((5, 0x70001000, 0x1000),
                                              (4, 0x70002000, 0x1000),
                                              (6, 0x70003000, 0x1000))):
            struct.pack_into('<IIQQQQQQ', data, 64+i*56, 1, flags, 0, lo, lo, size, size, 4096)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory, 'orbis-xlate')
            path.write_bytes(data)
            build.stage_xlate_text(path)
            self.assertEqual(Path(str(path)+'.text').read_text(), 'xl-host-text 0x70001000 0x70002000\n')
            struct.pack_into('<Q', data, 64+16, 0x400000)
            path.write_bytes(data)
            with self.assertRaises(SystemExit):
                build.stage_xlate_text(path)

    def test_lazy_metadata_rejects_missing_wrong_or_extra_imports(self):
        from types import SimpleNamespace
        from dynlib_oracle import nid
        for change in ('valid', 'missing', 'wrong-nid', 'extra', 'weak', 'data', 'count',
                       'type', 'symbol', 'provider', 'module', 'library', 'non-plt'):
            with self.subTest(change=change):
                tags = {0x61000039: 0, 0x61000029: 48, 0x6100002d: 24,
                        0x61000031: 0, 1: 100, 0x6100000f: 200, 0x61000015: 300}
                strings = {100: 'm2t3absent.prx', 200: 'm2t3absent', 300: 'm2t3absent'}
                syms = [('', 0, 0), (nid('xlate_lazy_missing')+'#A#A', 0, 0)]
                data = bytearray(72)
                data[28] = 0x12
                struct.pack_into('<QQq', data, 48, 0x4000, 1 << 32 | 7, 0)
                if change == 'missing': syms.pop()
                if change == 'wrong-nid': syms[1] = ('wrong#A#A', 0, 0)
                if change == 'extra': syms.append(syms[1])
                if change == 'weak': data[28] = 0x22
                if change == 'data': data[28] = 0x11
                if change == 'count': tags[0x6100002d] = 48
                if change == 'type': struct.pack_into('<Q', data, 56, 1 << 32 | 6)
                if change == 'symbol': struct.pack_into('<Q', data, 56, 2 << 32 | 7)
                if change == 'provider': strings[100] = 'present.prx'
                if change == 'module': strings[200] = 'other'
                if change == 'library': strings[300] = 'other'
                if change == 'non-plt': tags[0x61000031] = 24
                image = SimpleNamespace(tags=list(tags.items()), syms=syms, dynlib=data,
                                        cstr=lambda offset: strings[offset])
                with patch('dynlib_oracle.Image', return_value=image):
                    if change == 'valid':
                        build.check_xlate_lazy('/own/consumer')
                    else:
                        with self.assertRaises(SystemExit):
                            build.check_xlate_lazy('/own/consumer')


if __name__ == '__main__':
    unittest.main()
