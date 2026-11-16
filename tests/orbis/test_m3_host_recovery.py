"""Host-only M3 recovery checks. All state here is from authored fixtures."""
from copy import deepcopy
import unittest

import test_xlate_trace as authored
import xlate_trace as xl


IMAGE = 'xlate_exact_fault'
ADDRESS = 0x120004000


def recovery_runs(arch):
    """Model a2-xlate-03's PROT_NONE cells, including both x87 recoveries.

    Synthetic ESRs are explicit inputs, never additions to a saved capture.
    Guest signal/state is identical on both host architectures.
    """
    runs = authored.M3Integrity().runs()
    for (_, mode), run in runs.items():
        native = mode.startswith('native')
        active, ordinal, rewritten = None, 0, []
        for tid, stamp, kind, fields in run.events:
            if arch == 'arm64' and kind == 'mmap' and fields[1] == 0:
                fields = (0x810000000000 + fields[0] - xl.XI_AMD64_BAND_LO, fields[1])
            if kind == 'm3':
                active = fields[2:4]
            fetch = active == ('exact', 'fetch-straddle')
            if not fetch:
                if kind == 'signal':
                    host = fields == (11, 1, 12, 0x7e0000000123)
                    fields = (10, 12, 0x24 if host and arch == 'arm64' else 12, ADDRESS)
                elif kind == 'xi trap':
                    fields = (*fields[:3], 10)
                elif kind == 'm3':
                    f = list(fields)
                    if f[4] == 'admit':
                        f[6] = 10
                    elif f[4] == 'state':
                        write = active[1] in ('store', 'split-store')
                        for field, value in (('signo', 10), ('si-code', 12),
                                ('trapno', 12), ('si-trapno', 12),
                                ('addr', ADDRESS), ('si-addr', ADDRESS), ('err', 6 if write else 4)):
                            f[8 + xl.M3_STATE_FIELDS.index(field)] = value
                    fields = tuple(f)
            if kind == 'm3':
                ordinal += 1
                fields = (fields[0], ordinal, *fields[2:])
            rewritten.append((tid, stamp, kind, fields))
            if not native and kind == 'm3' and fields[4] == 'host' and fields[6] == 1:
                if arch == 'arm64':
                    write = active[1] == 'store'  # crossing preflight aborts on LDAXRB
                    ordinal += 1
                    rewritten.append((tid, stamp, 'm3', (1, ordinal, *active, 'host-abort',
                        fields[5], 0x92000007 | (int(write) << 6), ADDRESS)))
                if active[1] == 'x87-helper':
                    # A speculative decoder read then the real helper read.
                    token = fields[5] + 1000
                    for extra_kind, payload in [('host-return', (fields[5], 0)),
                            ('recover', (5, 'fixup')), ('host', (token, 1))]:
                        ordinal += 1
                        rewritten.append((tid, stamp, 'm3', (1, ordinal, *active, extra_kind, *payload)))
                    if arch == 'arm64':
                        ordinal += 1
                        rewritten.append((tid, stamp, 'm3', (1, ordinal, *active, 'host-abort',
                            token, 0x92000007, ADDRESS)))
                    # The original return will now complete the second host.
            elif not native and kind == 'm3' and active[1] == 'x87-helper' and fields[4] == 'host-return':
                rewritten[-1] = tid, stamp, kind, (*fields[:5], fields[5] + 1000, fields[6])
        # Extra base signal slots are independent of the M3 ordinal stream.
        if not native:
            i = next(i for i, row in enumerate(rewritten)
                     if row[2] == 'm3' and row[3][2:5] == ('exact', 'x87-helper', 'host'))
            tid, stamp, _, _ = rewritten[i]
            rewritten.insert(i, (tid, stamp, 'signal', (10, 12, 0x24 if arch == 'arm64' else 12, ADDRESS)))
        run.events = rewritten
    return runs


def verdict(runs, arch):
    native = {key: run for key, run in runs.items() if key[1].startswith('native')}
    live = {key: run for key, run in runs.items() if key not in native}
    return xl.m3_verdict(authored.evidence(live), IMAGE, arch=arch, oracle=authored.evidence(native))


class HostRecovery(unittest.TestCase):
    def test_each_class_and_tier_preserves_identical_guest_state_on_both_hosts(self):
        for arch in ('amd64', 'arm64'):
            with self.subTest(arch=arch):
                ok, detail = verdict(recovery_runs(arch), arch)
                self.assertTrue(ok, detail)

    def test_arm64_esr_far_and_signal_mutations_are_rejected(self):
        original = recovery_runs('arm64')
        run = original[IMAGE, 'block']
        raw_index = next(i for i, r in enumerate(run.events)
                         if r[2] == 'm3' and r[3][4] == 'host-abort')
        signal_index = next(i for i, r in enumerate(run.events) if r[2] == 'signal')
        esr = run.events[raw_index][3][6]
        for field, value in [(5, 99999), (6, esr ^ (1 << 6)), (6, esr | (1 << 10)),
                (6, esr | (1 << 8)), (6, esr | (1 << 7)), (6, esr | (1 << 9)),
                (6, esr | (1 << 11)), (6, esr | (1 << 12)), (6, esr | (1 << 13)),
                (6, esr ^ (1 << 25)), (6, esr | (1 << 32)),
                (6, 0x96000007), (6, 0x82000007), (6, 0x92000021),
                (6, 0x92000010), (6, 0x9200000f), (7, ADDRESS + 1)]:
            with self.subTest(raw_field=field, value=value):
                bad = deepcopy(original)
                t, s, k, f = bad[IMAGE, 'block'].events[raw_index]
                bad[IMAGE, 'block'].events[raw_index] = t, s, k, (*f[:field], value, *f[field+1:])
                self.assertFalse(verdict(bad, 'arm64')[0])
        for field, value in [(0, 11), (1, 1), (2, 12), (2, 0x25), (3, ADDRESS + 1)]:
            with self.subTest(signal_field=field, value=value):
                bad = deepcopy(original)
                t, s, k, f = bad[IMAGE, 'block'].events[signal_index]
                bad[IMAGE, 'block'].events[signal_index] = t, s, k, (*f[:field], value, *f[field+1:])
                self.assertFalse(verdict(bad, 'arm64')[0])

    def test_vm_fault_policy_and_abort_status_forms(self):
        # trap.c uses EC as si_trapno, FAR as si_addr, and WnR for VM access.
        # vm_fault_trap: missing VMA -> MAPERR; protection -> legacy BUS/PAGEFLT
        # or modern SEGV/ACCERR. PTE absence alone does not choose si_code.
        for cell, error, ec, write in [('load', 4, 0x24, False), ('rmw', 4, 0x24, False),
                ('store', 6, 0x24, True), ('split-store', 6, 0x24, True),
                ('fetch-straddle', 20, 0x24, False), ('fetch-straddle', 20, 0x20, False)]:
            for present, statuses in [(0, range(4, 8)), (1, (13, 14, 15))]:
                signals = [(10, 12), (11, 2)] + ([(11, 1)] if not present else [])
                for signal in signals:
                    state = dict(signo=signal[0], **{'si-code': signal[1],
                        'addr': ADDRESS, 'si-addr': ADDRESS, 'err': error | present,
                        'trapno': 12, 'si-trapno': 12})
                    fields = (*signal, ec, ADDRESS)
                    for dfsc in range(64):
                        esr = (ec << 26) | (1 << 25) | (int(write) << 6) | dfsc
                        with self.subTest(cell=cell, signal=signal, present=present, dfsc=dfsc):
                            if dfsc in statuses:
                                xl._m3_arm64_recovery(fields, ('exact', cell), state, (esr, ADDRESS))
                            else:
                                with self.assertRaises(ValueError):
                                    xl._m3_arm64_recovery(fields, ('exact', cell), state, (esr, ADDRESS))

    def test_host_architectures_cannot_substitute_for_each_other(self):
        self.assertFalse(verdict(recovery_runs('arm64'), 'amd64')[0])
        self.assertFalse(verdict(recovery_runs('amd64'), 'arm64')[0])

    def test_crossing_store_read_probe_keeps_guest_write_and_exact_far(self):
        state = dict(signo=10, **{'si-code': 12, 'addr': ADDRESS,
            'si-addr': ADDRESS, 'err': 6, 'trapno': 12, 'si-trapno': 12})
        fields = (10, 12, 0x24, ADDRESS)
        xl._m3_arm64_recovery(fields, ('exact', 'split-store'), state,
                             (0x92000007, ADDRESS))
        for cell, error, esr, far in [('store', 6, 0x92000007, ADDRESS),
                ('split-store', 7, 0x9200000f, ADDRESS),
                ('split-store', 4, 0x92000007, ADDRESS),
                ('split-store', 6, 0x92000007, ADDRESS + 1),
                ('split-store', 6, 0x92000007, ADDRESS | (0xab << 56)),
                ('rmw', 4, 0x92000047, ADDRESS)]:
            with self.subTest(cell=cell, error=error, esr=esr, far=far), self.assertRaises(ValueError):
                xl._m3_arm64_recovery(fields, ('exact', cell),
                                     dict(state, err=error), (esr, far))

    def test_arm64_guest_register_state_still_compares_to_amd64_archive(self):
        runs = recovery_runs('arm64')
        run = runs[IMAGE, 'block']
        for i, (t, s, k, f) in enumerate(run.events):
            if k == 'm3' and f[2:5] == ('exact', 'load', 'state'):
                f = list(f)
                f[8 + xl.M3_STATE_FIELDS.index('rax')] += 1
                run.events[i] = t, s, k, tuple(f)
        ok, detail = verdict(runs, 'arm64')
        self.assertFalse(ok)
        self.assertIn('M3 exact-state divergence: rax', detail)

    def test_s28_requires_a_checked_null_path_on_both_hosts(self):
        for arch in ('amd64', 'arm64'):
            runs = authored.M3Integrity().runs('signal_frame')
            run = runs['signal_frame', 'block']
            def parsed():
                return xl._parse(authored.evidence({('signal_frame', 'block'): run}),
                                 arch=arch)[1]['signal_frame', 'block']
            # The exact checked-null form has no host transfer site.
            xl._m3_cell(parsed(), xl.M3_S28, 'block')
            for i, (t, s, k, f) in enumerate(run.events):
                if k == 'm3' and f[4:6] == ('state', 'handler') and f[6] == 1:
                    f = list(f)
                    f[8 + xl.M3_STATE_FIELDS.index('addr')] = 1
                    run.events[i] = t, s, k, tuple(f)
            with self.assertRaisesRegex(ValueError, 's28 checked-null fault differs'):
                xl._m3_cell(parsed(), xl.M3_S28, 'block')

    def test_missing_duplicate_and_unowned_abort_records_never_pass(self):
        for mutation in ('missing', 'duplicate', 'unowned', 'late'):
            runs = recovery_runs('arm64')
            run = runs[IMAGE, 'block']
            i = next(i for i, row in enumerate(run.events)
                     if row[2] == 'm3' and row[3][4] == 'host-abort')
            if mutation == 'missing':
                run.events.pop(i)
            elif mutation == 'duplicate':
                run.events.insert(i, run.events[i])
            elif mutation == 'unowned':
                t, s, k, f = run.events[i]
                run.events[i] = t, s, k, (*f[:5], 999999, *f[6:])
            else:
                run.events[i], run.events[i+1] = run.events[i+1], run.events[i]
            ordinal = 0
            for j, (t, s, k, f) in enumerate(run.events):
                if k == 'm3':
                    ordinal += 1
                    run.events[j] = t, s, k, (f[0], ordinal, *f[2:])
            ok, detail = verdict(runs, 'arm64')
            self.assertFalse(ok, mutation)
            self.assertIn('missing raw host ESR/FAR' if mutation == 'missing' else
                          'invalid/replayed host abort', detail)


if __name__ == '__main__':
    unittest.main()
