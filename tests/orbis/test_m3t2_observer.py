"""Packet H host-only mutation, producer/static, build/selection checks."""
from copy import deepcopy
from dataclasses import replace
import importlib.util
import os
from pathlib import Path
import random
import re
import shlex
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import build
import m3t2_fixtures as f
import m3t2_observer as h
import run
from test_m3t1_witnesses import forbidden_d_providers, undeclared_d_state
import test_xi_decode as decode
from test_xi_decode import PREAMBLE, SCE, function, no_includes

HERE = Path(__file__).with_name('m3t2')
spec = importlib.util.spec_from_file_location('m2_generator', HERE / 'observer.py')
generator = importlib.util.module_from_spec(spec)
spec.loader.exec_module(generator)


def images():
    xi = bytearray(1024)
    struct.pack_into('<II', xi, 0, 1024, 1)
    struct.pack_into('<I', xi, 996, 3)
    uc = bytearray(1280)
    struct.pack_into('<QQQ', uc, 264, 0x480, 0x10002, 0x20002)
    return bytes(xi), bytes(uc)


class Stream:
    """Synthetic original-suite core stream; authored execution is added explicitly."""
    def __init__(self, entry=False):
        self.rows = []
        self.seq = {10: 0, 20: 0}
        self.image, self.tier, self.symbols = 'thread_suspend', 'interpreter', {}
        xi, uc = images()
        owner_uc = bytearray(uc)
        struct.pack_into('<Q', owner_uc, 120, 632)
        self.add(10, 'entry', epoch=11, held=0, release=0, blob=bytes(owner_uc))
        if entry:
            ent = self.add(20, 'entry', epoch=22, held=0, release=0, blob=uc)
        self.add(10, 'call', op=632, target=20, req=0)
        admit = self.add(10, 'admit', req=100, owner=10, target=20, oe=11, epoch=22, prior=0,
                         cell=f.ORIGINAL_CASE_IDS['spin-read-signal'])
        if not entry:
            host = self.add(20, 'host', token=7, reason=2, epoch=22)
            self.add(20, 'notify', req=100, epoch=22, token=7, cause=admit, host=host)
            ret = self.add(20, 'host-return', token=7, rc=0, host=host)
            engine = self.add(20, 'engine', flags=3072, fault=0, after=ret, held=0, release=0, blob=xi)
            boundary = self.add(20, 'boundary', after=engine, blob=xi)
            checkpoint = self.add(20, 'checkpoint', req=100, epoch=22, boundary=boundary, cause=admit)
        ready = self.add(10 if entry else 20, 'ready', req=100, target=20, epoch=22,
                         source=1 if entry else 2, cause=admit, boundary=ent if entry else checkpoint, blob=uc)
        self.add(10, 'result', op=632, target=20, rc=0, req=100, ready=ready)
        if entry:
            self.add(20, 'leave', epoch=22, entry=ent, ready=ready)
        for _ in range(2):
            self.add(10, 'call', op=634, target=20, req=100)
            self.add(10, 'copy', req=100, owner=10, target=20, rc=0, ready=ready, blob=uc)
            self.add(10, 'result', op=634, target=20, rc=0, req=100, ready=ready)
        self.add(10, 'call', op=633, target=20, req=100)
        cancel = self.add(10, 'cancel', req=100, target=20, rc=85, cause=admit, ready=ready,
                          checkpoint=0 if entry else checkpoint)
        self.add(10, 'result', op=633, target=20, rc=0, req=100, ready=ready)
        if entry:
            self.add(20, 'entry', epoch=22, held=0, release=cancel, blob=uc)
        else:
            self.add(20, 'checkpoint-return', req=100, epoch=22, rc=0, checkpoint=checkpoint, release=cancel)
            self.add(20, 'engine', flags=3072, fault=0, after=ret, held=0, release=cancel, blob=xi)

    def add(self, tid, kind, **data):
        if kind == 'engine':
            self.add(tid, 'policy', precise=1)
        self.seq[tid] = self.seq.get(tid, 0) + 1
        self.rows.append(dict(tid=tid, seq=self.seq[tid], time=100+len(self.rows), kind=kind, data=data))
        return tid * 2**32 + self.seq[tid]

    def find(self, kind, n=0):
        return [r for r in self.rows if r['kind'] == kind][n]

    def insert(self, index, tid, kind, **data):
        row = dict(tid=tid, seq=2**32-1, time=0, kind=kind, data=data)
        self.rows.insert(index, row)
        self.resequence()
        return row['tid']*2**32+row['seq']

    def resequence(self):
        counts, ids = dict.fromkeys({r['tid'] for r in self.rows}, 0), {}
        for r in self.rows:
            counts[r['tid']] += 1
            ids[r['tid']*2**32+r['seq']] = r['tid']*2**32+counts[r['tid']]
        for i, r in enumerate(self.rows):
            r['seq'] = ids[r['tid']*2**32+r['seq']] % 2**32
            r['time'] = 100+i
            for k, v in r['data'].items():
                if k in h.REFS and v:
                    r['data'][k] = ids[v]
        self.seq = counts

    def remove(self, kind, n=0):
        row = self.find(kind, n)
        if kind == 'engine':
            i = self.rows.index(row)
            if i and self.rows[i-1]['kind'] == 'policy':
                self.rows.pop(i-1)
        self.rows.remove(row)
        self.resequence()

    def text(self, rows=None, stdout='M3T2 1 suspend rep-progress begin\nM3T2 1 suspend rep-progress pass\n'):
        lines = [f'M3T2-CAPTURE 2 run-1 1 {self.image} {self.tier} 9 ' +
                 ' '.join(['a'*64]*4) + ' dtrace-monotonic-ns m3t2-v2']
        lines += [f'M3T2-SYMBOL {self.image} {name} {hex(pc)}' for name, pc in self.symbols.items()]
        for r in self.rows if rows is None else rows:
            fields = ' '.join(k + '=' + (v.hex() if isinstance(v, bytes) else str(v)) for k, v in r['data'].items())
            lines.append(f"m3t2 2 run-1 1 9 {r['tid']} {r['seq']} {r['time']} {r['kind']} {fields}".rstrip())
        lines += [f'M3T2-COUNT {len(self.rows)}', 'M3T2-STDOUT '+stdout.encode().hex(), 'M3T2-END 0 0 0']
        return '\n'.join(lines)+'\n'


class Observer(unittest.TestCase):
    def compile_stream(self):
        s = Stream()
        s.image, s.tier = 'xlate_suspend_compile', 'compile-deferral'
        s.symbols = dict(sf_compile_enter=0x140000000, sf_compile_cold=0x140000010,
                         sf_compile_branch=0x140000020)
        s.find('admit')['data']['cell'] = f.CELL_IDS['actual-compile-guard']
        for e in s.rows:
            if e['kind'] == 'engine':
                e['data']['flags'] = 9216
        host, ret = s.find('host'), s.find('host-return')
        s.insert(s.rows.index(s.find('policy')), 20, 'interruption', req=100, epoch=22,
                 token=7, host=20*2**32+host['seq'], after=20*2**32+ret['seq'],
                 deferred=1, kinds=6, count=2)
        return s

    def test_compile_deferral_requires_owned_sections_for_this_request_and_cell(self):
        s = self.compile_stream()
        def capture(stream):
            return h.Capture(stream.text())
        c = capture(s)
        self.assertEqual(len(h.validate(c)), 1)
        self.assertEqual(c.compile_cells, {f.CELL_IDS['actual-compile-guard']})
        shuffled = deepcopy(s.rows)
        random.Random(6).shuffle(shuffled)
        self.assertEqual(len(h.validate(h.Capture(s.text(shuffled)))), 1)
        for key, value in [('deferred', 0), ('kinds', 1), ('kinds', 4), ('kinds', 8),
                           ('kinds', 16), ('kinds', 32), ('count', 0), ('count', 1), ('count', 2**48),
                           ('req', 101), ('epoch', 23), ('token', 8), ('host', 0), ('after', 0)]:
            with self.subTest(key=key, value=value):
                bad = deepcopy(s)
                bad.find('interruption')['data'][key] = value
                with self.assertRaises(h.EvidenceError):
                    h.validate(capture(bad))
        for mutation in ('missing', 'immediate', 'late', 'replay', 'fault', 'cell', 'notification'):
            with self.subTest(mutation=mutation):
                bad = deepcopy(s)
                w = bad.find('interruption')
                if mutation == 'missing':
                    bad.remove('interruption')
                elif mutation == 'immediate':
                    w['data'].update(deferred=0, kinds=0, count=0)
                elif mutation == 'late':
                    bad.rows.remove(w)
                    bad.rows.insert(bad.rows.index(bad.find('ready'))+1, w)
                    bad.resequence()
                elif mutation == 'replay':
                    bad.insert(bad.rows.index(w)+1, 20, 'interruption', **w['data'])
                elif mutation == 'fault':
                    bad.find('engine')['data']['fault'] = 1
                elif mutation == 'cell':
                    bad.find('admit')['data']['cell'] = 0
                else:
                    bad.remove('notify')
                with self.assertRaises(h.EvidenceError):
                    h.validate(capture(bad))

    def test_notification_between_publication_and_kernel_checkpoint_returns_normally(self):
        s = Stream()
        engine = s.find('engine')
        policy = s.find('policy')
        s.rows.remove(engine)
        s.rows.remove(policy)
        i = s.rows.index(s.find('host'))
        s.rows[i:i] = [policy, engine]
        engine['data']['after'] = 0
        s.resequence()
        _, uc = images()
        ent = s.insert(s.rows.index(s.find('host')), 20, 'entry',
                       epoch=22, held=0, release=0, blob=uc)
        s.insert(s.rows.index(s.find('host')), 20, 'leave', epoch=22, entry=ent, ready=0)
        boundary = s.find('boundary')
        s.rows.remove(boundary)
        s.rows.insert(s.rows.index(s.find('host')), boundary)
        s.resequence()
        c = h.Capture(s.text())
        self.assertEqual(len(h.validate(c)), 1)
        self.assertEqual(h.latency(c)['hostreturn-checkpoint']['count'], 1)
        shuffled = deepcopy(s.rows)
        random.Random(5).shuffle(shuffled)
        self.assertEqual(len(h.validate(h.Capture(s.text(shuffled)))), 1)
        # Publication is not the acceptance boundary, but an active token
        # or a wrong/missing/late CTL5 return still cannot pass K acceptance.
        for mutation, why in (('late', 'checkpoint with active host token'),
                              ('publication', 'publication with active host token'),
                              ('wrong', 'owned host return'),
                              ('failed', 'owned host return'),
                              ('notify', 'unbound notification/return')):
            bad = deepcopy(s)
            if mutation == 'late':
                ret = bad.find('host-return')
                bad.rows.remove(ret)
                bad.rows.insert(bad.rows.index(bad.find('ready')) + 1, ret)
                bad.resequence()
            elif mutation == 'publication':
                host = bad.find('host')
                bad.rows.remove(host)
                bad.rows.insert(bad.rows.index(bad.find('boundary')), host)
                bad.resequence()
            elif mutation == 'notify':
                bad.remove('notify')
            else:
                bad.find('host-return')['data']['token' if mutation == 'wrong' else 'rc'] = 99
            self.rejects(bad, why)

    def test_entry_readiness_survives_resume_until_actual_leave(self):
        s = Stream(entry=True)
        leave = s.find('leave')
        s.rows.remove(leave)
        s.rows.insert(s.rows.index(s.find('entry', 2)), leave)
        s.resequence()
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
        shuffled = deepcopy(s.rows)
        random.Random(52).shuffle(shuffled)
        self.assertEqual(len(h.validate(h.Capture(s.text(shuffled)))), 1)
        # The old producer clears m2_active at633, then emits ready=0 at
        # leave. Without that edge the DAG can visit leave and a successor
        # entry before the suspender's ready, falsely making it inactive.
        bad = deepcopy(s)
        bad.find('leave')['data']['ready'] = 0
        self.rejects(bad, 'inactive/stale entry snapshot')
        for mutation in ('epoch', 'blob', 'target'):
            bad = deepcopy(s)
            if mutation == 'blob':
                blob = bytearray(bad.find('ready')['data']['blob'])
                blob[120] ^= 1
                bad.find('ready')['data']['blob'] = bytes(blob)
            else:
                bad.find('ready')['data'][mutation] += 1
            self.rejects(bad)
        source = (HERE / 'observer.py').read_text()
        self.assertIn("('ready', 'm2_entry_ready[pid, tid]')", source)
        cancel = source[source.index("emit('sce:suspend::cancel'"):source.index("emit('sce:xi::m3-host'")]
        self.assertNotIn('m2_entry_ready', cancel)

    def test_runtime_drain_notification_reaches_checkpoint_without_new_engine_exit(self):
        s = Stream()
        engine = s.find('engine')
        policy = s.find('policy')
        s.rows.remove(engine)
        s.rows.remove(policy)
        i = s.rows.index(s.find('host'))
        s.rows[i:i] = [policy, engine]
        engine['data']['after'] = 0
        s.resequence()
        _, uc = images()
        ent = s.insert(s.rows.index(s.find('host')), 20, 'entry',
                       epoch=22, held=0, release=0, blob=uc)
        s.insert(s.rows.index(s.find('host')), 20, 'leave', epoch=22, entry=ent, ready=0)
        c = h.Capture(s.text())
        self.assertEqual(len(h.validate(c)), 1)
        timings = h.latency(c)
        self.assertEqual(timings['notify-engine']['status'], 'NOT EXERCISED')
        self.assertEqual(timings['notify-checkpoint']['count'], 1)
        self.assertEqual(timings['hostreturn-checkpoint']['count'], 1)
        shuffled = deepcopy(s.rows)
        random.Random(7).shuffle(shuffled)
        self.assertEqual(len(h.validate(h.Capture(s.text(shuffled)))), 1)
        for mutation, why in (('notify', 'unbound notification/return'),
                              ('reason', 'without ASYNC host entry'),
                              ('token', 'owner/token/causality')):
            bad = deepcopy(s)
            if mutation == 'notify':
                bad.remove(mutation)
            elif mutation == 'reason':
                bad.find('host')['data']['reason'] = 1
            else:
                bad.find('notify')['data']['token'] = 99
            self.rejects(bad, why)
        # R can also take the ASYNC notification at its boundary loop outside the
        # engine, without a GUEST call in between (op-xe1.26.7.19, MEASURED
        # 20261109-105830 thread_suspend block req 0x3494 and 20261116-182737
        # xlate_suspend_wait block req 0x100f). The frozen bytes stay bound to
        # the engine's boundary export.
        outside = deepcopy(s)
        outside.remove('leave')
        self.assertEqual(len(h.validate(h.Capture(outside.text()))), 1)
        bad = deepcopy(s)
        xi, _ = images()
        bad.insert(bad.rows.index(bad.find('host')), 20, 'policy', precise=1)
        newer = bad.insert(bad.rows.index(bad.find('host')), 20, 'engine',
                           flags=3072, fault=0, after=0, held=0, release=0, blob=xi)
        self.rejects(bad, 'missing normal engine/checkpoint chain')
        bad.find('boundary')['data']['after'] = newer
        self.assertEqual(len(h.validate(h.Capture(bad.text()))), 1)
        # The engine whose export is frozen must have returned before the
        # notification reached R; an engine return inside the host call is not.
        late = deepcopy(s)
        late.insert(late.rows.index(late.find('host-return')), 20, 'policy', precise=1)
        inside = late.insert(late.rows.index(late.find('host-return')), 20, 'engine',
                             flags=3072, fault=0, after=0, held=0, release=0, blob=xi)
        late.find('boundary')['data']['after'] = inside
        self.rejects(late, 'before the engine return it follows')

    def test_admission_binds_an_old_unrelated_return_without_timestamp_order(self):
        s = Stream()
        s.remove('notify')
        # Model the fourth public-wait run: unrelated ASYNC return, then a
        # later request meets an ordinary guard-free checkpoint.
        admit = s.find('admit')
        for kind in ('host', 'host-return'):
            r = s.find(kind)
            s.rows.remove(r)
            s.rows.insert(s.rows.index(admit), r)
        s.resequence()
        ret = s.find('host-return')
        admit['data']['prior'] = ret['tid']*2**32+ret['seq']
        c = h.Capture(s.text())
        self.assertEqual(len(h.validate(c)), 1)
        self.assertTrue(c.before(c.ref(next(e for e in c.order if e.kind == 'admit'),
                                       'prior', 'host-return'), next(e for e in c.order if e.kind == 'admit')))
        self.assertEqual(h.latency(c)['request-hostreturn']['status'], 'NOT EXERCISED')
        shuffled = deepcopy(s.rows)
        random.Random(18).shuffle(shuffled)
        self.assertEqual(len(h.validate(h.Capture(s.text(shuffled)))), 1)
        for field, value, why in (('prior', 0, 'unbound notification/return'),
                                  ('epoch', 23, 'prior return target/registration epoch'),
                                  ('target', 30, 'prior return target/registration epoch')):
            bad = deepcopy(s)
            bad.find('admit')['data'][field] = value
            self.rejects(bad, why)
        bad = deepcopy(s)
        bad.find('host-return')['data']['token'] = 99
        self.rejects(bad, 'owned host return')
        # A new unrelated return after admission still needs notification.
        bad = deepcopy(s)
        host = bad.insert(bad.rows.index(bad.find('boundary')), 20, 'host', token=8, reason=2, epoch=22)
        bad.insert(bad.rows.index(bad.find('boundary')), 20, 'host-return', token=8, rc=0, host=host)
        self.rejects(bad, 'unbound notification/return')
        self.assertIn("('prior', 'm2_returned[pid, (id_t)arg2]')", (HERE/'observer.py').read_text())

    def test_original_aggregations_require_all_cases_counts_and_causal_samples(self):
        def artifact(native=False):
            s = Stream()
            s.rows, s.seq = [], {}
            # All samples below are synthetic; each gets independent owned
            # threads so the adapter can exercise the actual causal validator.
            cases = {**dict.fromkeys(f.ORIGINAL_COUNTS, f.ORIGINAL_SAMPLE_N),
                     'spin-read-signal': 1, 'read': 1, 'signal': 1, 'owner': 2, 'sleeping-owner': 8}
            for name, n in cases.items():
                for _ in range(n):
                    part = Stream(entry=True) if native else Stream()
                    if name == 'signal':
                        # Match the authored case: no634 in either tier.
                        part.rows = [row for row in part.rows if not
                                     (row['kind'] == 'copy' or row['kind'] in ('call', 'result') and
                                      row['data']['op'] == 634)]
                        part.resequence()
                    delta = len(s.rows) + 100
                    for row in part.rows:
                        row['tid'] += delta
                        row['time'] += len(s.rows) * 100
                        for key, value in row['data'].items():
                            if key in h.REFS and value:
                                row['data'][key] += delta * 2**32
                            elif key in ('owner', 'target'):
                                row['data'][key] += delta
                            elif key == 'req' and value:
                                row['data'][key] += delta
                            elif key == 'token':
                                row['data'][key] += delta
                        if row['kind'] == 'admit':
                            row['data']['cell'] = f.ORIGINAL_CASE_IDS[name]
                        if native and row['kind'] == 'ready':
                            row['data']['source'] = 3
                    s.rows.extend(part.rows)
            if native:
                s.add(99999, 'exec')
            groups = ('spin-read-signal','waits','gc','owner','sleeping-owner','evf-races')
            stdout = ''.join(f'M3T2 1 original {g} {p}\nM3T2-SAMPLE 1 original {g} {p}\n'
                             for g in groups for p in ('begin', 'pass'))
            stdout += 'M3T2-OBS 1 sample\nM3T2-OBS 1 stress\n'+h.FULL_SUITE_ANNOUNCEMENT+'\n'
            for name, n in f.ORIGINAL_COUNTS.items():
                stdout += f'M3T2-STRESS 1 {name} {n}\nM3T2-SAMPLE-COUNT 1 {name} {f.ORIGINAL_SAMPLE_N}\n'
            agg = {}
            def put(name, metric, outcome, n):
                if n:
                    agg[(f.ORIGINAL_CASE_IDS[name], metric, outcome)] = n
            for name, n in {**f.ORIGINAL_COUNTS, **{k:v for k,v in cases.items() if k not in f.ORIGINAL_COUNTS}}.items():
                copies = n * (0 if name == 'signal' else 3 if name.startswith('wait') or name == 'evf-races' else 1 if name == 'nanosleep' else 2)
                for metric, outcome, value in (('request',0,n),('ready',3 if native else 2,n),
                      ('cancel',85,n),('copy',0,copies),('return632',0,n),('return633',0,n),
                      ('return634',0,copies),('call634',0,copies),('checkpoint',0,0 if native else n),
                      ('checkpoint-call',0,0 if native else n),('checkpoint-return',0,0 if native else n)):
                    put(name,metric,outcome,value)
                errors = n if name in ('spin','evf-races') or name.startswith('wait') else 0
                for op in (632,633):
                    put(name,f'call{op}',0,n+errors)
                    put(name,f'return{op}',22,errors)
                    put(name,f'error{op}',22,errors)
            put('nanosleep','nanosleep',0,50)
            text = s.text(stdout=stdout)
            if native:
                text = text.replace(' interpreter ', ' native ')
            else:
                text = text.replace('M3T2-STDOUT', 'M3T2-RESOURCES 1 2 1024 2048 512 4096 0\nM3T2-STDOUT')
            def transport(agg):
                rows = ''.join(f'M3T2-AGG 1 {case} {metric} {outcome} {n}\n'
                               for (case,metric,outcome),n in agg.items())
                return text.replace('M3T2-COUNT', rows+f'M3T2-TOTAL 1 {sum(agg.values())}\nM3T2-MODE 1 0 1\nM3T2-MODE 1 1 1\nM3T2-COUNT')
            return transport, agg
        for native in (False, True):
            transport, agg = artifact(native)
            text = transport(agg)
            self.assertIn('core evidence valid', h.verdict(text,'thread_suspend')[1])
            self.assertIn('aggregated stress requests', h.verdict(text,'thread_suspend')[1])
            if not native:
                # One accepted CHECKPOINT invocation can park successive
                # racing-GC requests without a target timeslice between them.
                shared = dict(agg)
                case = f.ORIGINAL_CASE_IDS['racing-gc']
                shared[(case,'checkpoint-call',0)] = 1
                shared[(case,'checkpoint-return',0)] = 1
                self.assertIn('core evidence valid', h.verdict(transport(shared),'thread_suspend')[1])
                # An invocation begun under the earlier outer GC label
                # may accept racing-GC generations after the label changes.
                earlier = dict(shared)
                for metric in ('checkpoint-call','checkpoint-return'):
                    del earlier[(case,metric,0)]
                    earlier[(f.ORIGINAL_CASE_IDS['gc'],metric,0)] = 1
                self.assertIn('core evidence valid',h.verdict(transport(earlier),'thread_suspend')[1])
                shared[(case,'checkpoint-call',0)] = 2
                self.assertIn('missing accepted checkpoints',h.verdict(transport(shared),'thread_suspend')[1])
            spin = f.ORIGINAL_CASE_IDS['spin']
            signal = f.ORIGINAL_CASE_IDS['signal']
            bad = dict(agg)
            for metric in ('call634', 'copy', 'return634'):
                bad[(signal, metric, 0)] = 1
            self.assertIn('unexpected signal634', h.verdict(transport(bad), 'thread_suspend')[1])
            # Removing a real required copy from another case remains red,
            # even when all operation totals and the seal agree.
            bad = dict(agg)
            for metric in ('call634', 'copy', 'return634'):
                del bad[(f.ORIGINAL_CASE_IDS['read'], metric, 0)]
            self.assertIn('missing successful634 read', h.verdict(transport(bad), 'thread_suspend')[1])
            for key, value in (((spin,'request',0),299), ((spin,'return634',0),599),
                               ((spin,'call632',0),599), ((spin,'error632',22),299),
                               ((spin,'return633',22),299), ((spin,'ready',9),1),
                               ((spin,'host-return',22),1), ((999,'request',0),1),
                               ((spin,'mystery',0),1), ((spin,'stop',4),1)):
                bad = dict(agg); bad[key] = value
                with self.subTest(native=native,key=key):
                    self.assertIn('FAIL',h.verdict(transport(bad),'thread_suspend')[1])
            for old,new in (('M3T2-STRESS 1 evf-races 1000','M3T2-STRESS 1 evf-races 999'),
                            ('M3T2-SAMPLE-COUNT 1 spin 4','M3T2-SAMPLE-COUNT 1 spin 5'),
                            ('M3T2-SAMPLE 1 original owner pass','missing'),
                            ('M3T2 1 original waits pass','missing')):
                bad = text.replace(old.encode().hex(),new.encode().hex())
                self.assertIn('FAIL', h.verdict(bad,'thread_suspend')[1])
            for diagnostic in ('dtrace: 1 drops on CPU 0', 'dtrace: 1 aggregation drops',
                               'dtrace: 1 dynamic variable drops', 'dtrace: error on enabled probe'):
                bad = text.replace('M3T2-COUNT',diagnostic+'\nM3T2-COUNT')
                self.assertIn('DTrace drops/errors', h.verdict(bad,'thread_suspend')[1])
            if not native:
                self.assertIn('missing original resource measurements', h.verdict(text.replace('M3T2-RESOURCES 1 2 1024 2048 512 4096 0\n',''),'thread_suspend')[1])
            for bad in (text.replace('M3T2-MODE 1 0 1\n',''),
                        text.replace('M3T2-MODE 1 0 1','M3T2-MODE 1 0 2'),
                        text.replace('M3T2-MODE 1 0 1','M3T2-MODE 1 0 1\nM3T2-MODE 1 0 1'),
                        text.replace('M3T2-AGG 1','M3T2-AGG 2',1)):
                self.assertIn('FAIL',h.verdict(bad,'thread_suspend')[1])
            missing_case = re.sub(rf'cell={spin}\b', f"cell={f.ORIGINAL_CASE_IDS['gc']}", text, count=1)
            self.assertIn('missing/unbounded causal companion case spin', h.verdict(missing_case,'thread_suspend')[1])
            first = next(line for line in text.splitlines() if line.startswith('M3T2-AGG '))
            duplicate = text.replace(first,first+'\n'+first)
            self.assertIn('duplicate/empty aggregation', h.verdict(duplicate,'thread_suspend')[1])
            self.assertIn('header/version', h.verdict(text.replace('M3T2-CAPTURE 2', 'M3T2-CAPTURE 1'),'thread_suspend')[1])
            self.assertIn('aggregation seal/count loss',h.verdict(text.replace(first+'\n',''),'thread_suspend')[1])
            # Principal sample rows are still sealed independently of totals.
            self.assertIn('trace seal/count loss',h.verdict(text.replace('M3T2-COUNT ', 'M3T2-COUNT 1'), 'thread_suspend')[1])

    def test_private_resource_measurements_and_watchdog_remain_fail_closed(self):
        s = Stream()
        resource = 'M3T2-RESOURCES 1 12 1024 2048 512 4096 0\n'
        text = s.text().replace('M3T2-STDOUT', resource+'M3T2-STDOUT')
        c = h.Capture(text)
        self.assertEqual(c.resources['guest_rss_kib'], 1024)
        self.assertEqual(len(h.validate(c)), 1)
        for bad in (resource+resource, resource.replace('4096', '-1'),
                    resource.replace(' 12 ', ' 0 '), resource.replace(' 0\n', ' 2\n')):
            with self.assertRaises(h.EvidenceError):
                h.Capture(s.text().replace('M3T2-STDOUT', bad+'M3T2-STDOUT'))
        with self.assertRaisesRegex(h.EvidenceError, 'tracer flush watchdog fired'):
            h.Capture(text.replace('4096 0', '4096 1'))
        with self.assertRaisesRegex(h.EvidenceError, 'tracer status 137'):
            h.Capture(text.replace('M3T2-END 0 0 0', 'M3T2-END 0 0 137'))

    def test_runtime_stop_reason_is_preserved_without_addresses(self):
        for detail, why in ((16, 'runtime exception vector 16'),
                            (0x52300005, 'runtime protocol stop: checkpoint failed'),
                            (0x123456789, 'runtime stop (private detail)')):
            s = Stream()
            s.add(10, 'stop', code=4, detail=detail)
            text = s.text().replace('M3T2-END 0 0 0', 'M3T2-END 70 0 0')
            _, message = h.verdict(text, 'xlate_suspend_rep')
            self.assertIn('guest status 70', message)
            self.assertIn(why, message)
            self.assertNotIn(str(0x123456789), message)
        s = self.rep_stream('interpreter')
        _, why = h.verdict(s.text(stdout='M3T2 1 suspend features native-calibration\n'),
                           'xlate_suspend_rep')
        self.assertIn('native calibration in translated leg', why)

    def test_direct_checkpoint_without_notification_and_unsigned_epochs(self):
        missing = Stream()
        missing.remove('notify')
        self.rejects(missing, 'unbound notification/return')
        s = Stream()
        # An actual engine exit precedes admission's rendezvous with the next
        # guard-free checkpoint. No callback is necessary on this path.
        s.rows = [r for r in s.rows if r['kind'] not in {'host', 'notify', 'host-return'}]
        for r in s.rows:
            if r['kind'] == 'engine':
                r['data']['after'] = 0
            for field in ('oe', 'epoch'):
                if field in r['data']:
                    r['data'][field] |= 1 << 63
        s.resequence()
        c = h.Capture(s.text())
        self.assertEqual(len(h.validate(c)), 1)
        self.assertEqual(h.latency(c)['request-hostreturn']['status'], 'NOT EXERCISED')
        self.assertEqual(h.latency(c)['engine-checkpoint']['count'], 1)
        self.assertIn('epoch=%u', generator.row('admit', [('epoch', 'arg4')]))
        self.assertIn('(uint64_t)(arg4)', generator.row('admit', [('epoch', 'arg4')]))
        self.assertIn('rc=%d', generator.row('sigreturn', [('rc', 'errno')]))
        for field, value in (('epoch', -1), ('epoch', 1 << 64), ('oe', -2)):
            bad = deepcopy(s)
            bad.find('admit')['data'][field] = value
            self.rejects(bad, 'negative/overflow')

    def test_public_conversion_rejects_bss_alignment_hole(self):
        def elf(segments):
            data = bytearray(64+56*len(segments))
            struct.pack_into('<Q', data, 32, 64)
            struct.pack_into('<H', data, 56, len(segments))
            for i, (kind, start, size) in enumerate(segments):
                struct.pack_into('<IIQQQQQQ', data, 64+56*i,
                                 kind, 6, 0, start, 0, 16, size, 0x4000)
            return data
        linked = elf([(1, 0x8000, 0x24008)])
        converted = elf([(build.PT_SCE_RELRO, 0x8000, 0x8000),
                         (1, 0x10000, 0x1c008)])
        build.check_public_load_coverage(linked, converted)
        broken = elf([(build.PT_SCE_RELRO, 0x8000, 0x8000), (1, 0x10000, 0x18008)])
        with self.assertRaisesRegex(ValueError, 'LOAD/BSS coverage'):
            build.check_public_load_coverage(linked, broken)

    def rejects(self, stream, reason=None):
        with self.assertRaises(h.EvidenceError) as failure:
            h.validate(h.Capture(stream.text()))
        if reason:
            self.assertIn(reason, str(failure.exception))

    def test_running_and_confirmed_active_entry_three_objects(self):
        for entry in (False, True):
            s = Stream(entry)
            self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
            # DTrace may merge CPU buffers in any order. Ordinals/explicit
            # references, not line order or global timestamp sort, are causal.
            shuffled = deepcopy(s.rows)
            random.Random(5).shuffle(shuffled)
            self.assertEqual(h.validate(h.Capture(s.text(shuffled))), h.validate(h.Capture(s.text())))

    def test_request_identity_snapshot_and_causality_mutations(self):
        mutations = [
            ('admit', 'owner', 99), ('admit', 'oe', 0), ('admit', 'oe', 99), ('ready', 'epoch', 23),
            ('ready', 'req', 101), ('notify', 'epoch', 23), ('notify', 'token', 8),
            ('host-return', 'token', 8), ('host-return', 'rc', 22),
            ('checkpoint', 'epoch', 23), ('ready', 'source', 3),
            ('copy', 'owner', 20), ('copy', 'target', 10), ('copy', 'req', 101),
            ('result', 'target', 99), ('engine', 'flags', 1024),
            ('ready', 'boundary', 0), ('copy', 'ready', 0), ('engine', 'after', 0),
        ]
        for kind, key, value in mutations:
            with self.subTest(kind=kind, key=key):
                s = Stream()
                s.find(kind)['data'][key] = value
                self.rejects(s)
        for kind in ('copy', 'ready', 'boundary'):
            s = Stream()
            blob = bytearray(s.find(kind)['data']['blob'])
            blob[72] ^= 1
            s.find(kind)['data']['blob'] = bytes(blob)
            self.rejects(s)
        s = Stream()
        blob = bytearray(s.find('boundary')['data']['blob'])
        struct.pack_into('<I', blob, 996, 1)
        s.find('boundary')['data']['blob'] = bytes(blob)
        self.rejects(s, 'host snapshot')

    def test_partial_replay_drop_trace_and_event_order_rejection(self):
        s = Stream()
        for bad in (s.text().replace('M3T2-END 0 0 0', 'M3T2-END 124 0 0'),
                    s.text().replace('M3T2-END 0 0 0', 'M3T2-END 0 1 0'),
                    s.text().replace('M3T2-COUNT', 'dtrace: drops\nM3T2-COUNT'),
                    s.text().replace('m3t2 2 run-1', 'm3t2 3 run-1', 1),
                    s.text().replace('m3t2 2 run-1 1 9', 'm3t2 2 stale 1 9', 1),
                    s.text().replace(' blob=', ' extra=1 blob=', 1),
                    s.text()[:-30], s.text(s.rows[:-1]),
                    s.text([*s.rows, s.rows[0]])):
            with self.subTest(bad=bad[:70]):
                with self.assertRaises(h.EvidenceError):
                    h.Capture(bad)
        s = Stream()
        s.find('ready')['data']['boundary'] = s.find('result')['tid']*2**32+s.find('result')['seq']
        self.rejects(s, 'cycle')
        s = Stream()
        s.find('copy')['data']['blob'] = bytes(1279)
        self.rejects(s, 'partial state')

    def test_freebsd_aggregation_framing_notices_and_fatal_diagnostics(self):
        s = Stream()
        text = s.text().replace('M3T2-COUNT', '\nM3T2-COUNT').replace(
            'M3T2-STDOUT', '\n' + '\n'.join(sorted(h.DTRACE_NOTICES)) + '\nM3T2-STDOUT')
        text = text.replace('m3t2 2 run-1', '\nm3t2 2 run-1')
        self.assertEqual(h.validate(h.Capture(text)), h.validate(h.Capture(s.text())))
        for diagnostic in ('dtrace: 2 drops on CPU 0', 'dtrace: error on enabled probe',
                           'dtrace: 1 dynamic variable drops', 'dtrace: buffer size lowered to 1m',
                           'unexpected tracer diagnostic'):
            with self.subTest(diagnostic=diagnostic):
                bad = text.replace('M3T2-STDOUT', diagnostic+'\nM3T2-STDOUT')
                with self.assertRaises(h.EvidenceError):
                    h.Capture(bad)
        for statuses, reason in (('1 0 0', 'guest status 1'), ('0 1 0', 'cleanup status 1'),
                                 ('0 0 137', 'tracer status 137')):
            with self.subTest(statuses=statuses):
                with self.assertRaisesRegex(h.EvidenceError, reason):
                    h.Capture(text.replace('M3T2-END 0 0 0', 'M3T2-END '+statuses))
        # Notices/whitespace cannot hide a dropped record or an absent seal.
        for bad in (text.replace('M3T2-COUNT', 'M3T2-NO-SEAL'),
                    text.replace(f'M3T2-COUNT {len(s.rows)}', f'M3T2-COUNT {len(s.rows)+1}'),
                    text.replace('M3T2-END 0 0 0', 'M3T2-END 1 0 0').replace(
                        'M3T2-STDOUT', 'dtrace: 2 drops on CPU 0\nM3T2-STDOUT')):
            with self.assertRaises(h.EvidenceError):
                h.Capture(bad)

    def test_normal633_ecanceled_requires_continuation_and_owned_result(self):
        for entry in (False, True):
            s = Stream(True) if entry else self.rep_stream('interpreter')
            s.image = 'xlate_suspend_rep'
            s.symbols = dict(sf_copy=0x140000000, sf_rep_copy=0x140000003, sf_rep_done=0x140000005)
            s.find('admit')['data']['cell'] = f.CELL_IDS['rep-progress']
            self.assertEqual(s.find('cancel')['data']['rc'], 85)  # FreeBSD ECANCELED
            self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
            s.remove('entry' if entry else 'engine', 2 if entry else 1)
            self.rejects(s, 'missing post633 continuation')
        for kind, field, value in (('cancel', 'rc', 0), ('result', 'req', 101),
                                    ('call', 'req', 101), ('result', 'target', 99)):
            s = Stream()
            row = s.find(kind) if kind == 'cancel' else next(
                r for r in s.rows if r['kind'] == kind and r['data']['op'] == 633)
            row['data'][field] = value
            self.rejects(s)

    def test_checkpoint_transactions_idle_accepted_retry_and_execution_mutations(self):
        for accepted in (False, True):
            s = Stream()
            xi, _ = images()
            engine = s.find('engine', 1)
            boundary = s.add(20, 'boundary', after=20*2**32+engine['seq'], blob=xi)
            checkpoint = s.add(20, 'checkpoint', req=0, epoch=22, boundary=boundary, cause=0) if accepted else boundary
            s.add(20, 'checkpoint-return', req=0, epoch=22, rc=0, checkpoint=checkpoint, release=0)
            self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
            for field, value in (('rc', 22), ('rc', 4), ('epoch', 0), ('req', 100),
                                 ('checkpoint', 0), ('checkpoint', s.find('checkpoint')['tid']*2**32+s.find('checkpoint')['seq'])):
                with self.subTest(accepted=accepted, field=field, value=value):
                    bad = deepcopy(s)
                    bad.find('checkpoint-return', 1)['data'][field] = value
                    self.rejects(bad)
            if accepted:
                bad = deepcopy(s)
                bad.find('checkpoint-return', 1)['data']['epoch'] = 23
                self.rejects(bad, 'owner/generation/epoch')
            bad = deepcopy(s)
            bad.remove('checkpoint-return', 1)
            self.rejects(bad, 'missing successful checkpoint return')
            bad = deepcopy(s)
            data = dict(bad.find('checkpoint-return', 1)['data'])
            bad.add(20, 'checkpoint-return', **data)
            self.rejects(bad, 'replayed return')
            for kind in ('engine', 'entry', 'handler'):
                bad = deepcopy(s)
                template = dict(bad.find('engine' if kind == 'engine' else 'entry')['data'])
                if kind == 'handler':
                    template = dict(sequence=1, held=0)
                bad.insert(bad.rows.index(bad.find('checkpoint-return', 1)), 20, kind, **template)
                self.rejects(bad, 'execution before successful checkpoint return')
        # An admitted nonzero checkpoint must also return; EINTR permits only
        # a new attempt, never engine/handler/syscall execution in the gap.
        s = Stream()
        s.remove('checkpoint-return')
        self.rejects(s, 'execution before successful checkpoint return')
        s = Stream()
        s.find('checkpoint-return')['data']['rc'] = 4
        self.rejects(s, 'execution before successful checkpoint return')
        s.remove('engine', 1)
        xi, _ = images()
        boundary = s.add(20, 'boundary', after=20*2**32+s.find('engine')['seq'], blob=xi)
        s.add(20, 'checkpoint-return', req=0, epoch=22, rc=0, checkpoint=boundary, release=0)
        s.add(20, 'engine', **Stream().find('engine', 1)['data'])
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
        # K can emit several accepted wait-loop observations for one call.
        # They must all share the active boundary/epoch and finish at return.
        s = Stream()
        entered = s.find('checkpoint')
        s.insert(s.rows.index(entered)+1, 20, 'checkpoint', **dict(entered['data']))
        latest = s.find('checkpoint', 1)
        s.find('checkpoint-return')['data']['checkpoint'] = latest['tid']*2**32+latest['seq']
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)

    def test_returning_call_completion_checkpoint_has_its_own_transaction(self):
        # The Cycle 8 regression: an ordinary returned call adds an idle CTL8
        # return to an otherwise valid capture. It must not reuse REPORT17's
        # previous execution boundary or require another engine publication.
        for state, ret in ((1, 4), (3, 4), (1, 12)):
            s = Stream()
            xi, uc = images()
            mailbox = bytearray(xi)
            struct.pack_into('<I', mailbox, 996, state)
            struct.pack_into('<IIQQ', mailbox, 168, ret, 0, 0, 1)  # ret/pad/aux, including417
            entry = s.add(20, 'entry', epoch=22, held=0, release=0, blob=uc)
            s.add(20, 'leave', epoch=22, entry=entry, ready=0)
            for rc in (4, 0):
                boundary = s.add(20, 'completion-boundary', entry=entry, blob=bytes(mailbox))
                s.add(20, 'checkpoint-return', req=0, epoch=22, rc=rc, checkpoint=boundary, release=0)
            self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
            bad = deepcopy(s)
            bad.find('checkpoint-return', 2)['data']['checkpoint'] = boundary - 2
            bad.remove('completion-boundary', 1)
            self.rejects(bad, 'without transaction/replayed return')
            bad = deepcopy(s)
            bad.find('checkpoint-return', 2)['data']['checkpoint'] = boundary - 2
            self.rejects(bad, 'owner/generation/epoch')
            bad = deepcopy(s)
            bad.find('checkpoint-return', 2)['data']['epoch'] = 23
            self.rejects(bad, 'completion checkpoint return epoch')
            bad = deepcopy(s)
            bad.add(20, 'checkpoint-return', **dict(bad.find('checkpoint-return', 2)['data']))
            self.rejects(bad, 'without transaction/replayed return')
            bad = deepcopy(s)
            changed = bytearray(mailbox); changed[184] ^= 1
            bad.find('completion-boundary', 1)['data']['blob'] = bytes(changed)
            self.rejects(bad, 'retry mailbox changed')
            bad = deepcopy(s)
            retry = bad.find('completion-boundary', 1)
            retry['kind'] = 'boundary'
            retry['data'] = dict(after=20*2**32+bad.find('engine', 1)['seq'], blob=xi)
            self.rejects(bad, 'retry kind changed')

    def test_idle_return_without_completion_boundary_does_not_invent_a_transaction(self):
        s = Stream()
        _, uc = images()
        for _ in range(3):
            entry = s.add(20, 'entry', epoch=22, held=0, release=0, blob=uc)
            s.add(20, 'leave', epoch=22, entry=entry, ready=0)
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
        # An omitted idle gate is not permission to attach a return to the
        # previous execution transaction, nor to import a committed417.
        s.add(20, 'checkpoint-return', req=0, epoch=22, rc=0,
              checkpoint=20*2**32+s.find('checkpoint')['seq'], release=0)
        self.rejects(s, 'without transaction/replayed return')

    def test_unmatched_execution_checkpoint_return_still_fails(self):
        s = Stream()
        # Reproduce the reviewer's extra return with no typed boundary at all.
        s.add(20, 'checkpoint-return', req=0, epoch=22, rc=0,
              checkpoint=20*2**32+s.find('checkpoint')['seq'], release=0)
        self.rejects(s, 'checkpoint return without transaction/replayed return')

    def test_held_returning_call_completion_checkpoint_preserves_entry_readiness(self):
        s = Stream(entry=True)
        xi, _ = images()
        mailbox = bytearray(xi)
        struct.pack_into('<II', mailbox, 168, 4, 0)
        struct.pack_into('<I', mailbox, 996, 1)
        entry = s.find('entry', 1)
        boundary = s.insert(s.rows.index(s.find('leave'))+1, 20, 'completion-boundary',
                            entry=20*2**32+entry['seq'], blob=bytes(mailbox))
        s.insert(s.rows.index(s.find('completion-boundary'))+1, 20, 'checkpoint',
                 req=100, epoch=22, boundary=boundary,
                 cause=10*2**32+s.find('admit')['seq'])
        checkpoint = 20*2**32+s.find('checkpoint')['seq']
        s.find('cancel')['data']['checkpoint'] = checkpoint
        s.insert(s.rows.index(s.find('entry', 2)), 20, 'checkpoint-return', req=100,
                 epoch=22, rc=0, checkpoint=checkpoint,
                 release=10*2**32+s.find('cancel')['seq'])
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
        bad = deepcopy(s)
        bad.find('checkpoint-return')['data']['release'] = 0
        self.rejects(bad)

    def test_completion_readiness_never_supplies_execution_coverage(self):
        s = Stream()
        _, uc = images()
        # Admission can arrive after GUEST leave, before the completion gate.
        entry = s.insert(s.rows.index(s.find('admit')), 20, 'entry',
                         epoch=22, held=0, release=0, blob=uc)
        s.insert(s.rows.index(s.find('admit')), 20, 'leave', epoch=22, entry=entry, ready=0)
        boundary = s.find('boundary')
        mailbox = bytearray(boundary['data']['blob'])
        struct.pack_into('<I', mailbox, 168, 4)
        struct.pack_into('<I', mailbox, 996, 1)
        boundary['kind'] = 'completion-boundary'
        boundary['data'] = dict(entry=entry, blob=bytes(mailbox))
        engine = s.find('engine', 1)
        policy = s.rows[s.rows.index(engine)-1]
        engine['data']['after'] = 0
        s.rows = [r for r in s.rows if r['kind'] not in ('host', 'notify', 'host-return') and
                  (r['kind'] not in ('engine', 'policy') or r is engine or r is policy)]
        s.resequence()
        c = h.Capture(s.text())
        self.assertEqual(len(h.validate(c)), 1)
        self.assertEqual(h.latency(c)['engine-checkpoint']['count'], 0)
        s.tier = 'block'
        self.rejects(s, 'NOT EXERCISED: no owned interruption execution witness')

    def test_634_second_caller_copyout_and_result_remain_bound(self):
        # Native get_ucontext is scoped to the process, not the original
        # suspender. Model owner_exit_tests' rejected second suspend first.
        s = Stream()
        s.add(30, 'call', op=632, target=20, req=100)
        s.add(30, 'result', op=632, target=20, req=100, rc=22, ready=0)
        # Move one complete get operation to the second caller. Explicit
        # admission/ready refs still order the snapshot and return correctly.
        for kind in ('call', 'copy', 'result'):
            row = next(r for r in s.rows if r['kind'] == kind and
                       (kind == 'copy' or r['data']['op'] == 634))
            row['tid'] = 30
            row['seq'] += 100  # avoid synthetic pre-renumber ID collisions
            if kind == 'copy':
                row['data']['owner'] = 30
        # Place the duplicate rejection before its get in caller program order.
        duplicate = s.rows[-2:]
        del s.rows[-2:]
        index = next(i for i, r in enumerate(s.rows) if r['tid'] == 30)
        s.rows[index:index] = duplicate
        s.resequence()
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
        for kind, field, value in (('copy', 'owner', 10), ('copy', 'rc', 14),
                                   ('copy', 'req', 101), ('copy', 'target', 10),
                                   ('result', 'rc', 14), ('result', 'req', 101)):
            with self.subTest(kind=kind, field=field):
                bad = deepcopy(s)
                row = next(r for r in bad.rows if r['tid'] == 30 and r['kind'] == kind and
                           (kind == 'copy' or r['data']['op'] == 634))
                row['data'][field] = value
                self.rejects(bad)
        bad = deepcopy(s)
        bad.remove('copy')
        self.rejects(bad, '634 result caller/request/copyout')
        # Matching EFAULT must have an actual failed copy, and does not count
        # as a successful frozen image. Original owner paths need no repeats.
        for row in s.rows:
            if row['tid'] == 30 and (row['kind'] == 'copy' or
                                    row['kind'] == 'result' and row['data']['op'] == 634):
                row['data']['rc'] = 14
        s.find('admit')['data']['cell'] = f.ORIGINAL_CASE_IDS['owner']
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)

    def test_original_full_suite_announcement_exact_match_only(self):
        s = Stream()
        stdout = ''.join(f'M3T2 1 original {cell} {phase}\n' for cell in
                         ('spin-read-signal', 'waits', 'gc', 'owner', 'sleeping-owner', 'evf-races')
                         for phase in ('begin', 'pass'))
        def verdict(announcement, image='thread_suspend'):
            stream = s if image == 'thread_suspend' else self.rep_stream('interpreter')
            return h.verdict(stream.text(stdout=stdout+announcement+'\n'), image)[1]
        # Test-only floors let this small synthetic capture reach the verdict;
        # production counts and the lifecycle dependency stay unchanged.
        s.find('admit')['data']['cell'] = f.ORIGINAL_CASE_IDS['owner']
        with patch.object(h, 'validate_original', return_value=1):
            why = verdict(h.FULL_SUITE_ANNOUNCEMENT)
            self.assertIn('core evidence valid', why)
            self.assertIn('PASS', why)
            self.assertNotIn('original-suite', why)
            self.assertIn('NOT EXERCISED', h.DEPENDENCY)
            for announcement in (h.FULL_SUITE_ANNOUNCEMENT+' extra',
                                 h.FULL_SUITE_ANNOUNCEMENT.replace('M3t-3', 'M3t-2'),
                                 h.FULL_SUITE_ANNOUNCEMENT+'\n'+h.FULL_SUITE_ANNOUNCEMENT,
                                 'M3T2 full-suite PASS'):
                with self.subTest(announcement=announcement):
                    self.assertIn('FAIL', verdict(announcement))
            self.assertIn('unexpected/duplicate full-suite announcement',
                          verdict(h.FULL_SUITE_ANNOUNCEMENT, 'xlate_suspend_rep'))

    def test_wait_replay_and_handler_while_held(self):
        for kind in ('engine', 'entry', 'handler'):
            s = Stream()
            xi, uc = images()
            data = dict(held=100)
            if kind == 'handler':
                data['sequence'] = 1
            else:
                data.update(release=0, blob=xi if kind == 'engine' else uc)
                data.update(dict(flags=3072, fault=0, after=0) if kind == 'engine' else dict(epoch=22))
            s.add(20, kind, **data)
            self.rejects(s, 'while held')
        s = Stream(True)
        s.find('leave')['data']['epoch'] = 23
        self.rejects(s, 'epoch')

    def test_actual_guard_release_and_checkpoint_return_mutations(self):
        for premature in (False, True):
            s = Stream()
            admit = s.find('admit')
            enter = s.insert(s.rows.index(s.find('host')), 20, 'guard-enter', req=100,
                             epoch=22, section='compile', generation=44,
                             cause=admit['tid']*2**32+admit['seq'])
            stop = s.find('ready') if premature else s.find('boundary')
            index = s.rows.index(stop)+(1 if premature else 0)
            s.insert(index, 20, 'guard-release', req=100, epoch=22,
                     section='compile', generation=44, enter=enter)
            if premature:
                self.rejects(s, 'ready before guard release')
            else:
                self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
                s.find('guard-release')['data']['generation'] = 45
                self.rejects(s, 'guard owner/section/generation')
        for field, value in (('req', 101), ('epoch', 23), ('rc', 22), ('release', 0)):
            s = Stream()
            s.find('checkpoint-return')['data'][field] = value
            self.rejects(s)

    def test_distribution_keeps_outliers_and_clock_errors(self):
        self.assertEqual(h.distribution([1]*99+[10000]),
                         dict(count=100, p50=1, p95=1, p99=1, max=10000))
        with self.assertRaises(h.EvidenceError):
            h.distribution([-1, 5])
        for entry in (False, True):
            c = h.Capture(Stream(entry).text())
            h.validate(c)
            timings = h.latency(c)
            self.assertEqual(timings['caller632']['count'], 1)
            self.assertEqual(timings['release-progress']['count'], 1)
            self.assertEqual(timings['notify-engine']['status'], 'NOT EXERCISED' if entry else 'MEASURED')

    def committed417_stream(self, returns=(0,)):
        s = Stream()
        xi, uc = images()
        entry_blob = bytearray(uc)
        struct.pack_into('<Q', entry_blob, 120, 417)
        entry = s.add(20, 'entry', epoch=22, held=0, release=0, blob=bytes(entry_blob))
        commit = s.add(20, 'sigcommit', mode=1, held=0, blob=bytes(1280))
        s.add(20, 'sigreturn', rc=0)
        s.add(20, 'leave', epoch=22, entry=entry, ready=0)
        mailbox = bytearray(xi)
        struct.pack_into('<I', mailbox, 168, 12)
        struct.pack_into('<Q', mailbox, 184, 1)
        struct.pack_into('<I', mailbox, 996, 1)
        for rc in returns:
            boundary = s.add(20, 'completion-boundary', entry=entry, blob=bytes(mailbox))
            s.add(20, 'checkpoint-return', req=0, epoch=22, rc=rc, checkpoint=boundary, release=0)
        s.add(20, 'import', commit=commit, blob=bytes(mailbox))
        return s

    def test_committed417_import_inside_open_completion_transaction_fails(self):
        s = self.committed417_stream()
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
        imported = s.find('import')
        s.rows.remove(imported)
        s.rows.insert(s.rows.index(s.find('checkpoint-return', 1)), imported)
        s.resequence()
        self.rejects(s, 'import before successful checkpoint return')

    def test_committed417_import_between_eintr_and_successful_retry_fails(self):
        s = self.committed417_stream((4, 0))
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
        imported = s.find('import')
        s.rows.remove(imported)
        s.rows.insert(s.rows.index(s.find('completion-boundary', 1)), imported)
        s.resequence()
        self.rejects(s, 'import before successful checkpoint return')

    def test_committed417_import_requires_its_own_successful_completion(self):
        for unrelated_completion in (False, True):
            with self.subTest(unrelated_completion=unrelated_completion):
                s = self.committed417_stream(())
                if unrelated_completion:
                    # An earlier ordinary call completed its CTL8 successfully;
                    # the committed417 entry itself still has no completion gate.
                    returning_entry = s.find('entry', 1)
                    xi, uc = images()
                    mailbox = bytearray(xi)
                    struct.pack_into('<I', mailbox, 168, 4)
                    entry = s.insert(s.rows.index(returning_entry), 20, 'entry',
                                     epoch=22, held=0, release=0, blob=uc)
                    s.insert(s.rows.index(returning_entry), 20, 'leave',
                             epoch=22, entry=entry, ready=0)
                    boundary = s.insert(s.rows.index(returning_entry), 20, 'completion-boundary',
                                        entry=entry, blob=bytes(mailbox))
                    s.insert(s.rows.index(returning_entry), 20, 'checkpoint-return',
                             req=0, epoch=22, rc=0, checkpoint=boundary, release=0)
                self.rejects(s, 'import without corresponding successful completion')

    def test_committed_and_rejected417_actual_import_discrimination(self):
        s = self.committed417_stream()
        s.add(20, 'sigreturn', rc=14)
        s.add(20, 'sigreturn', rc=22)
        self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
        for kind, key, value in [('sigreturn', 'rc', 14), ('sigcommit', 'mode', 0),
                                 ('import', 'commit', 0)]:
            bad = deepcopy(s)
            bad.find(kind)['data'][key] = value
            self.rejects(bad)
        bad = deepcopy(s)
        raw = bytearray(bad.find('import')['data']['blob']); raw[8] = 1
        bad.find('import')['data']['blob'] = bytes(raw)
        self.rejects(bad, 'actual import rax')
        bad = deepcopy(s)
        bad.add(20, 'import', **bad.find('import')['data'])
        self.rejects(bad, 'import owner/replay')

    def test_production_report17_gate_owner_copy_and_async_validation(self):
        kernel = (SCE/'sce_xi.c').read_text()
        fetch = kernel[kernel.index('int\nsce_xi_fetch_syscall_args('):]
        phase = fetch[fetch.index('witness_report ='):fetch.index('\n\tsa->code =')]
        text = PREAMBLE + no_includes((SCE/'sce_xi.h').read_text()) + r'''
#define EFAULT 14
typedef uint64_t syscallarg_t;
struct sce_proc { struct sce_xi_proc xi; };
struct proc { struct sce_proc *p_emuldata; };
struct thread { struct proc *td_proc; };
struct sce_xi_sigstate { bool ready; struct thread *owner; uint64_t token; int host_reason; };
static struct xi_ctx ctx;
static unsigned copied, probes;
static bool copy_fault, registered = true;
static uint64_t sce_thread_xi_ctx(struct thread *td) { (void)td; return registered ? (uint64_t)&ctx : 0; }
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) { (void)td; return NULL; }
#define PROC_LOCK(p) ((void)(p))
#define PROC_UNLOCK(p) ((void)(p))
static int copyin(const void *from, void *to, size_t n) {
    copied++; if(copy_fault)return EFAULT; memcpy(to,from,n); return 0;
}
static void witness(uint32_t kind, uint64_t x, uint64_t y, uint64_t z) {
    assert(kind==XI_REPORT_M3T2_BOUNDARY && x!=(uint64_t)&ctx && y==sizeof(ctx) && z<=1);
    assert(!memcmp((void *)x,&ctx,sizeof(ctx))); probes++;
}
#define SDT_PROBE4(p,m,f,n,k,x,y,z) witness(k,x,y,z)
'''
        text += function(kernel, 'xi_m3_report')
        text += r'''
static bool dispatched;
static void sce_xi_signal_enter(struct thread *td, bool dispatcher) { (void)td; dispatched=dispatcher; }
static bool phase(struct thread *td, uint64_t tag, uint64_t op, uint64_t report) {
    struct { uint64_t tf_rax, tf_rdi; } frame={op,report}, *tf=&frame;
    bool witness_report;
''' + phase + r'''
    return dispatched;
}
'''
        text += r'''
int main(void) {
    struct sce_proc sp={0}; struct proc p={&sp}; struct thread td={&p};
    syscallarg_t a[]={XI_REPORT_M3T2_BOUNDARY,(uint64_t)&ctx,sizeof(ctx),0};
    assert(XI_REPORT_M3T2_BOUNDARY==17);
    assert(!phase(&td,XI_TAG_CTL,XI_CTL_REPORT,XI_REPORT_M3T2_BOUNDARY));
    assert(phase(&td,XI_TAG_CTL,XI_CTL_CHECKPOINT,0));
    assert(!phase(&td,XI_TAG_CTL,XI_CTL_HOST_SIGRETURN,0));
    assert(!phase(&td,XI_TAG_CTL,XI_CTL_QUERY_FETCH,0));
    assert(phase(&td,XI_TAG_GUEST,417,0));
    ctx.xc_size=sizeof(ctx);ctx.xc_flags=XI_CTX_FP;ctx.xc_state_kind=XI_STATE_ASYNC;
    assert(xi_m3_report(&td,a)==EINVAL && copied==0);
    sp.xi.registered=1;assert(xi_m3_report(&td,a)==EINVAL && copied==0);
    sp.xi.start.xs_flags=XI_START_M3_WITNESS;
    registered=false;assert(xi_m3_report(&td,a)==EINVAL && copied==0);registered=true;
    a[1]++;assert(xi_m3_report(&td,a)==EINVAL && copied==0);a[1]--;
    a[2]--;assert(xi_m3_report(&td,a)==EINVAL && copied==0);a[2]++;
    a[3]=2;assert(xi_m3_report(&td,a)==EINVAL && copied==0);a[3]=0;
    copy_fault=true;assert(xi_m3_report(&td,a)==EFAULT && probes==0);copy_fault=false;
    ctx.xc_state_kind=XI_STATE_SYSCALL;assert(xi_m3_report(&td,a)==EINVAL && probes==0);
    ctx.xc_state_kind=XI_STATE_ASYNC;ctx.xc_flags=0;assert(xi_m3_report(&td,a)==EINVAL && probes==0);
    ctx.xc_flags=XI_CTX_FP;ctx.xc_size--;assert(xi_m3_report(&td,a)==EINVAL && probes==0);ctx.xc_size++;
    assert(xi_m3_report(&td,a)==0 && probes==1);
    a[3]=1;assert(xi_m3_report(&td,a)==EINVAL && probes==1); // cannot relabel execution
    ctx.xc_ret=XI_RET_CONTEXT;ctx.xc_state_kind=XI_STATE_SYSCALL;ctx.xc_aux[1]=1;
    struct xi_ctx saved=ctx;
    assert(xi_m3_report(&td,a)==0 && probes==2 && !memcmp(&saved,&ctx,sizeof(ctx)));
    ctx.xc_ret|=XI_RET_RESTART;ctx.xc_state_kind=XI_STATE_ASYNC;
    saved=ctx;assert(xi_m3_report(&td,a)==0 && probes==3 && !memcmp(&saved,&ctx,sizeof(ctx)));
    a[3]=0;assert(xi_m3_report(&td,a)==EINVAL && probes==3); // completion is not execution
    a[3]=1;ctx.xc_state_kind=XI_STATE_TRAP;assert(xi_m3_report(&td,a)==EINVAL && probes==3);
    ctx.xc_state_kind=XI_STATE_SYSCALL;ctx.xc_pad0=1;assert(xi_m3_report(&td,a)==EINVAL && probes==3);
    ctx.xc_pad0=0;ctx.xc_ret=XI_RET_RESTART;assert(xi_m3_report(&td,a)==EINVAL && probes==3);
    puts("m3t2 boundary: gated owned ASYNC copy PASS");return 0;
}
'''
        decode.XiDecode().compile_run(text, 'm3t2 boundary: gated owned ASYNC copy PASS', native_xi=True)
        source = (SCE.parents[3]/'runtime/orbis-xlate/xlate/src/run.rs').read_text()
        body = source[source.index('unsafe fn checkpoint('):source.index('unsafe fn drain(')]
        self.assertLess(body.index('publish('), body.index('suspend_boundary(ctx)'))
        self.assertLess(body.index('suspend_boundary(ctx)'), body.index('forwarder.checkpoint(ctx)'))
        self.assertNotIn('import(', body)
        completion = body[body.index('unsafe fn completion_checkpoint('):]
        self.assertLess(completion.index('lifecycle_service(ctx)'), completion.index('completion_boundary(ctx)'))
        self.assertLess(completion.index('completion_boundary(ctx)'), completion.index('forwarder.checkpoint(ctx)'))
        self.assertNotIn('publish(', completion)
        abi = (SCE.parents[3]/'runtime/orbis-xlate/xi-abi/src/lib.rs').read_text()
        self.assertIn('XI_REPORT_M3T2_BOUNDARY: u32 = 17;', abi)

    def test_verdict_never_accepts_markers_or_missing_tiers(self):
        ok, why = h.verdict('M3T2 1 suspend rep-progress pass', 'xlate_suspend_rep')
        self.assertFalse(ok)
        self.assertIn('partial capture', why)
        s = self.rep_stream('interpreter')
        ok, why = h.verdict(s.text(), 'xlate_suspend_rep')
        self.assertFalse(ok)
        self.assertIn('insufficient accepted samples', why)
        # Lower the test-only metadata threshold to reach the valid-core
        # verdict. This does not alter production stress/sample requirements.
        with patch.object(h.fixtures, 'CELLS', tuple(replace(c, iterations=0) for c in f.CELLS)):
            result = h.verdict(s.text(), 'xlate_suspend_rep')
            ok, why = result
        self.assertTrue(ok)
        self.assertTrue(result.core_success)
        self.assertEqual(result.status, 'PASS')
        self.assertIn('core evidence valid', why)
        self.assertNotIn('nonfaulting suspend return', why)
        self.assertNotIn('xj-ir6.19', why)
        self.assertNotIn('original-suite', why)
        self.assertNotIn('a'*64, why)
        s.remove('interrupted-path')
        s.tier = 'block'
        with self.assertRaisesRegex(h.EvidenceError, 'no owned interruption execution witness'):
            h.validate(h.Capture(s.text()))

    def rep_stream(self, tier='block'):
        s = Stream()
        s.image, s.tier = 'xlate_suspend_rep', tier
        s.symbols = dict(sf_copy=0x140000000, sf_rep_copy=0x140000003, sf_rep_done=0x140000005)
        s.find('admit')['data']['cell'] = f.CELL_IDS['rep-progress']
        for row in s.rows:
            d = row['data']
            if row['kind'] == 'engine':
                d['flags'] = 3072 if tier == 'interpreter' else 5120 if tier == 'region' else 1024
            if 'blob' in d:
                blob = bytearray(d['blob'])
                if len(blob) == 1024:
                    for off, value in [(136,0x140000003), (16,512), (24,1024),
                                       (56,0x150000200), (64,0x160000200)]:
                        struct.pack_into('<Q', blob, off, value)
                elif row['kind'] != 'entry':
                    for name, value in [('rip',0x140000003),('rcx',512),('rdx',1024),
                                        ('rsi',0x150000200),('rdi',0x160000200)]:
                        struct.pack_into('<Q', blob, h.UC[name], value)
                d['blob'] = bytes(blob)
        host, ret = s.find('host'), s.find('host-return')
        common = dict(req=100, epoch=22, token=7, host=20*2**32+host['seq'], after=20*2**32+ret['seq'])
        if tier != 'interpreter':
            s.insert(s.rows.index(s.find('policy')),20,'compiled-unit',entrypc=0x140000000,hostpc=0x70010000,size=4096)
        s.insert(s.rows.index(s.find('policy')),20,'interrupted-path', **common,
                 descriptor=4 | 3 << 8 | (1 if tier == 'interpreter' else 3 if tier == 'region' else 2) << 16,
                 hostpc=0 if tier == 'interpreter' else 0x70010000,
                 entrypc=0x140000000 if tier == 'region' else 0,
                 rip=0x140000003, site=0, width=0, chain=0, unit=0 if tier == 'interpreter' else 0x140000000)
        s.insert(s.rows.index(s.find('policy')),20,'interruption', **common, deferred=0,kinds=0,count=0)
        return s

    def test_block_execution_requires_owned_async_return_and_policy_getter(self):
        for tier in ('block','region','helper'):
            raw=self.rep_stream(tier).text()
            self.assertEqual(len(h.validate(h.Capture(raw))),1)
            for before, after in [('token=7 host=', 'token=8 host='), ('precise=1','precise=0'),
                                  ('reason=2','reason=1'), ('unit=5368709120','unit=5368709136'),
                                  ('rip=5368709123','rip=5368709125'), ('chain=0','chain=1')]:
                with self.subTest(tier=tier, after=after), self.assertRaises(h.EvidenceError):
                    h.validate(h.Capture(raw.replace(before,after)))
            if tier == 'region':
                with self.assertRaises(h.EvidenceError):
                    h.validate(h.Capture(raw.replace('entrypc=5368709120 rip=', 'entrypc=3735928559 rip=')))
        # An old interrupted host PC has no unit/caller/REP-boundary evidence.
        s=Stream()
        s.tier = 'block'
        host, ret=s.find('host'),s.find('host-return')
        s.insert(s.rows.index(ret)+1,20,'executed',req=100,epoch=22,tier='block',
                 site=0x140000003,token=7,host=20*2**32+host['seq'])
        with self.assertRaisesRegex(h.EvidenceError,'no owned interruption'):
            h.validate(h.Capture(s.text()))

    def test_partial_rep_witness_binds_engine_to_frozen_progress_and_both_634_copies(self):
        offsets = dict(rcx=16, rdx=24, rsi=56, rdi=64, rip=136)

        def change(stream, fields, kinds):
            for row in stream.rows:
                if row['kind'] not in kinds:
                    continue
                blob = bytearray(row['data']['blob'])
                for name, value in fields.items():
                    struct.pack_into('<Q', blob, offsets[name] if len(blob) == 1024 else h.UC[name], value)
                row['data']['blob'] = bytes(blob)

        for tier in ('interpreter', 'block', 'region', 'helper'):
            s = self.rep_stream(tier)
            self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
            # Keep checkpoint, freeze and both successful634 copies mutually
            # identical while disagreeing with the interrupted engine state.
            frozen = {'boundary', 'ready', 'copy'}
            for name, value in [('rcx', 0), ('rcx', 1024), ('rcx', 1025), ('rcx', 256),
                                ('rsi', 0x150000201), ('rdi', 0x160000201),
                                ('rdx', 2048), ('rip', 0x140000005)]:
                with self.subTest(tier=tier, name=name, value=value):
                    bad = deepcopy(s)
                    change(bad, {name: value}, frozen)
                    self.rejects(bad, 'partial REP engine/frozen progress mismatch')
            # Agreement alone cannot turn an unstarted/completed REP into a
            # partial witness. A different, consistent partial state is valid.
            for rcx in (0, 1024, 1025, 256):
                with self.subTest(tier=tier, agreed_rcx=rcx):
                    changed = deepcopy(s)
                    change(changed, dict(rcx=rcx, rsi=0x150000000+1024-rcx,
                                         rdi=0x160000000+1024-rcx), frozen | {'engine'})
                    if rcx == 256:
                        self.assertEqual(len(h.validate(h.Capture(changed.text()))), 1)
                    else:
                        self.rejects(changed, 'interruption differs from authored execution')
            for n in (0, 1):
                with self.subTest(tier=tier, copy=n):
                    bad = deepcopy(s)
                    row = bad.find('copy', n)
                    blob = bytearray(row['data']['blob'])
                    struct.pack_into('<Q', blob, h.UC['rcx'], 0)
                    row['data']['blob'] = bytes(blob)
                    self.rejects(bad, 'changed frozen634 bytes')

    def wait_stream(self, pcs, image='xlate_suspend_wait', cells=None):
        """Interpreter wait-fixture requests in order; the fixture keeps the last of a cell."""
        s = Stream()
        s.rows, s.seq = [], {10: 0, 20: 0}
        s.image, s.tier = image, 'interpreter'
        bias = 0x400000 if image.endswith('_public') else 0
        s.symbols = dict(sf_handler_loop=0x40012d - bias, sf_handler_cmp=0x400134 - bias,
                         sf_handler_branch=0x40013c - bias)
        cells = cells or ['active-handler'] * len(pcs)
        xi, uc = images()
        owner_uc = bytearray(uc)
        struct.pack_into('<Q', owner_uc, 120, 632)
        s.add(10, 'entry', epoch=11, held=0, release=0, blob=bytes(owner_uc))
        cancel = 0
        for i, (pc, cell) in enumerate(zip(pcs, cells)):
            x, u = bytearray(xi), bytearray(uc)
            struct.pack_into('<Q', x, 136, pc)
            struct.pack_into('<Q', u, h.UC['rip'], pc)
            x, u = bytes(x), bytes(u)
            req, token = 100 + i, 7 + i
            s.add(10, 'call', op=632, target=20, req=0)
            admit = s.add(10, 'admit', req=req, owner=10, target=20, oe=11, epoch=22, prior=0,
                          cell=f.CELL_IDS[cell])
            host = s.add(20, 'host', token=token, reason=2, epoch=22)
            s.add(20, 'notify', req=req, epoch=22, token=token, cause=admit, host=host)
            ret = s.add(20, 'host-return', token=token, rc=0, host=host)
            common = dict(req=req, epoch=22, token=token, host=host, after=ret)
            s.add(20, 'interrupted-path', **common, descriptor=1, hostpc=0, entrypc=0, rip=pc,
                  site=0, width=0, chain=0, unit=0)
            s.add(20, 'interruption', **common, deferred=0, kinds=0, count=0)
            engine = s.add(20, 'engine', flags=3072, fault=0, after=ret, held=0, release=cancel, blob=x)
            boundary = s.add(20, 'boundary', after=engine, blob=x)
            checkpoint = s.add(20, 'checkpoint', req=req, epoch=22, boundary=boundary, cause=admit)
            ready = s.add(20, 'ready', req=req, target=20, epoch=22, source=2, cause=admit,
                          boundary=checkpoint, blob=u)
            s.add(10, 'result', op=632, target=20, rc=0, req=req, ready=ready)
            for _ in range(2):
                s.add(10, 'call', op=634, target=20, req=req)
                s.add(10, 'copy', req=req, owner=10, target=20, rc=0, ready=ready, blob=u)
                s.add(10, 'result', op=634, target=20, rc=0, req=req, ready=ready)
            s.add(10, 'call', op=633, target=20, req=req)
            cancel = s.add(10, 'cancel', req=req, target=20, rc=85, cause=admit, ready=ready,
                           checkpoint=checkpoint)
            s.add(10, 'result', op=633, target=20, rc=0, req=req, ready=ready)
            s.add(20, 'checkpoint-return', req=req, epoch=22, rc=0, checkpoint=checkpoint, release=cancel)
            s.add(20, 'engine', flags=3072, fault=0, after=ret, held=0, release=cancel, blob=x)
        return s

    def test_wait_retries_are_released_stops_and_only_the_selected_stop_is_authored(self):
        # op-xe1.26.7.19: capture() in images/xlate_suspend_wait.c releases each
        # stop outside sf_handler_* and suspends again; it keeps the last one.
        # MEASURED 20261116-191659 interpreter: req 0x1001 froze at 0x400a90 in
        # target(), req 0x1002 at sf_handler_loop.
        loop, outside = 0x40012d, 0x400a90
        self.assertEqual(len(h.validate(h.Capture(self.wait_stream([loop]).text()))), 1)
        self.assertEqual(len(h.validate(h.Capture(self.wait_stream([outside, loop]).text()))), 2)
        self.assertEqual(len(h.validate(h.Capture(
            self.wait_stream([outside, outside, loop], 'xlate_suspend_wait_public').text()))), 3)
        # The selected stop keeps the binding.
        self.rejects(self.wait_stream([loop, outside]), 'interruption differs from authored execution')
        self.rejects(self.wait_stream([outside]), 'interruption differs from authored execution')
        # A later stop of another cell does not make an earlier stop a retry.
        self.rejects(self.wait_stream([outside, loop], cells=['masked-read', 'active-handler']),
                     'missing authored loop symbols')

    def test_authored_interpreter_cannot_skip_execution_by_dropping_symbols(self):
        for public in (False, True):
            s = self.rep_stream('interpreter')
            if public:
                s.image += '_public'
                s.symbols = {name: pc-0x400000 for name, pc in s.symbols.items()}
            self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
            for unknown in (False, True):
                bad = deepcopy(s)
                if unknown:
                    bad.find('interrupted-path')['data'].update(descriptor=0, hostpc=0, entrypc=0, unit=0)
                    self.rejects(bad, 'interruption differs from authored execution')
                # Removing every symbol row used to skip the authored check,
                # accepting even this Unknown interruption path.
                bad.symbols = {}
                with self.subTest(public=public, unknown=unknown):
                    self.rejects(bad, 'missing authored symbols')
            for name in s.symbols:
                bad = deepcopy(s)
                del bad.symbols[name]
                with self.subTest(public=public, missing=name):
                    self.rejects(bad, 'missing authored REP symbols')
        # Missing symbol tables also fail entry snapshots and native authored
        # calibration captures, where no interruption path is expected.
        for tier in ('interpreter', 'native'):
            s = Stream(True)
            s.image, s.tier = 'xlate_suspend_rep', tier
            s.symbols = dict(sf_copy=0x140000000, sf_rep_copy=0x140000003, sf_rep_done=0x140000005)
            s.find('admit')['data']['cell'] = f.CELL_IDS['rep-progress']
            if tier == 'native':
                s.find('ready')['data']['source'] = 3
                s.add(10, 'exec')
            self.assertEqual(len(h.validate(h.Capture(s.text()))), 1)
            s.symbols = {}
            with self.subTest(entry_tier=tier):
                self.rejects(s, 'missing authored symbols')

    def test_generated_typed_kernel_observer_and_little_endian_blobs(self):
        text = generator.generate()
        self.assertEqual((HERE/'observer.d').read_text(), text)
        self.assertEqual(forbidden_d_providers(text), [])
        # Reuse the M3t-1 static lint with this generator's explicit macros.
        lint = text.replace('M2_TARGET', 'M3_TARGET').replace('M2_RUN', 'target').replace('M2_EXEC', 'target')
        # Aggregations have D-inferred types; do not treat their labels as
        # scalar/associative variables. All ordinary state stays explicit.
        lint = re.sub(r'@m2_\w+(?:\[[^;]*?\])?\s*=\s*count\(\);|@m2_\w+', '', lint).replace('printa', 'printf').replace('id_t)', 'uint64_t)').replace('(int)', '(uint32_t)')
        lint = re.sub(r'\berrno\b', 'arg0', lint)
        lint = re.sub(r'\b(?:M2_NATIVE|M2_BLOCK|M2_ORIGINAL|execname)\b', 'arg0', lint)
        self.assertEqual(undeclared_d_state(lint), [])
        self.assertIn('m2_admit[pid_t, uint64_t]', text)
        self.assertIn('m2_active[pid_t, id_t]', text)
        self.assertIn('sce:suspend::copyout', text)
        self.assertIn('sce:xi::m3t2-notify', text)
        self.assertIn('arg0 == 17', text)
        completion = next(part for part in text.split('\n\n') if 'completion-boundary entry=' in part)
        self.assertIn('arg0 == 17 && arg3 == 1', completion)
        self.assertIn('self->entry', completion)
        self.assertIn('m2_checkpoint[pid, tid]=0', completion)
        execution = next(part for part in text.split('\n\n') if ' boundary after=' in part)
        self.assertIn('arg0 == 17 && arg3 == 0', execution)
        # Begin writes associate cells only; no witness/assertion is printed.
        for part in text.split('\n\n'):
            if 'M3T2 1 suspend' in part:
                self.assertIn('m2_cell=', part)
                self.assertNotIn('printf', part)
                self.assertNotIn(' pass', part)
        for n in (1024, 1280):
            row = generator.row('import' if n == 1024 else 'entry', [], n)
            fmt = re.search(r'printf\("(.*?)", M2_RUN', row)[1]
            raw = bytes(range(256))*(n//256)
            values = [int.from_bytes(raw[i:i+8], 'big') for i in range(0,n,8)]
            encoded = fmt % ('run', '1', 9, 10, 1, 100, *values)
            self.assertEqual(encoded.split('blob=')[1].removesuffix('\\n'), raw.hex())

    def test_unterminated_active_handler_marker_owns_its_request_cell(self):
        from test_m3t2_fixtures import host_program, IMAGES
        text = generator.generate()
        admission = next(part for part in text.split('\n\n') if 'admit req=' in part)
        self.assertIn('(M2_ORIGINAL ? m2_case : m2_cell)', admission)
        predicates = []
        for part in text.split('\n\n'):
            if 'm2_cell=' not in part or 'syscall:orbis:write:entry' not in part:
                continue
            # Evaluate the generated bounded predicates over the bytes actually
            # written by sf_event, with poisoned bytes after the write extent.
            match = re.search(r'arg2 == (\d+) && substr\(copyinstr\(arg1, arg2\), 0, arg2-1\) == "([^"]+)"', part)
            self.assertIsNotNone(match)
            size, literal = match.groups()
            cell = re.search(r'm2_cell=(\d+);', part)[1]
            predicates.append(f'if(n=={size} && !memcmp(bytes,"{literal}",n-1))cell={cell};')
        source = (IMAGES/'xlate_suspend_support.c').read_text()
        event = source[source.index('void sf_event('):source.index('void sf_require(')]
        host_program(r'''
#include <assert.h>
#include <stdlib.h>
#include <string.h>
typedef unsigned long u64; typedef long i64;
static int cell,request_cell;
static void sys_exit(int rc) { (void)rc; abort(); }
static i64 sf_call(i64 nr,i64 fd,i64 buf,i64 count) {
    assert(nr==4 && fd==1 && count>0 && count<160);
    u64 n=(u64)count; char bytes[256]; memset(bytes,'?',sizeof bytes);
    memcpy(bytes,(void *)buf,n); assert(!memchr(bytes,0,sizeof bytes));
''' + '\n'.join(predicates) + r'''
    return count;
}
''' + event + f'''
int main(void) {{
    sf_event("sigsuspend-mask","begin");
    assert(cell=={f.CELL_IDS['sigsuspend-mask']});
    sf_event("active-handler","begin"); request_cell=cell;
    assert(request_cell=={f.CELL_IDS['active-handler']});
    sf_event("active-handler","pass");
    assert(request_cell==cell);
    sf_event("active-handler-extra","begin");
    assert(request_cell==cell);
    return 0;
}}
''')

    def test_native_core_success_and_noncore_gap_are_structured(self):
        import oracle_trace
        self.assertEqual(f.REQUIRED_TIERS, ('native', 'interpreter', 'block'))
        s = Stream(True)
        s.image, s.tier = 'xlate_suspend_rep', 'native'
        s.symbols = dict(sf_copy=0x140000000, sf_rep_copy=0x140000003, sf_rep_done=0x140000005)
        s.find('admit')['data']['cell'] = f.CELL_IDS['rep-progress']
        s.find('ready')['data']['source'] = 3
        s.add(10, 'exec')
        with patch.object(h.fixtures, 'CELLS', tuple(replace(c, iterations=0) for c in f.CELLS)):
            result = h.verdict(s.text(), s.image)
            self.assertEqual(oracle_trace.native_leg(s.text())[:2],
                             ('m3t2:xlate_suspend_rep:native', s.image))
        self.assertIs(result.core_success, True)
        self.assertEqual(result.status, 'PASS')
        self.assertNotIn('original-suite', result.detail)
        for success in (False, None):
            with patch.object(h, 'verdict', return_value=h.CoreResult(success, 'named failure/gap')):
                with self.assertRaisesRegex(ValueError, 'invalid M3t-2 native capture'):
                    oracle_trace.native_leg(s.text())
        s.tier = 'region'
        result = h.verdict(s.text(), s.image)
        self.assertIsNone(result.core_success)
        self.assertEqual(result.status, 'NOT EXERCISED')
        self.assertIn('Simplify', result.detail)

    def test_stress_has_no_principal_rows_or_request_keyed_dynamic_state(self):
        text = generator.generate()
        for part in text.split('\n\n'):
            if 'printf("m3t2 ' in part:
                self.assertIn('(!M2_ORIGINAL || m2_sample)', part)
            if '@m2_totals[' in part and 'count()' in part:
                self.assertIn('M2_ORIGINAL && !m2_sample', part)
                body = part[part.index('{'):]
                self.assertNotIn('printf', body)
                self.assertNotIn('m2_active[', body)
                self.assertNotIn('m2_admit[', body)
                self.assertNotIn('m2_ready[', body)
        for name, case in f.ORIGINAL_CASE_IDS.items():
            self.assertIn(f'm2_case={case};', text)
            self.assertIn(f'"M3T2-CASE 1 {name}"', text)
        self.assertIn('M2_ORIGINAL=$m2_original', (HERE/'run.sh').read_text())
        self.assertIn('@m2_totals[self->stress_checkpoint_case, "checkpoint-return"', text)
        source = (SCE/'sce_xi_host_signal.c').read_text()
        self.assertIn('m3__host, event.xh_token, reason, ss->generation', source)

    def test_shell_profiles_selection_and_private_output(self):
        for name in ('run.sh', 'profile'):
            subprocess.run(['sh', '-n', str(HERE/name)], check=True)
        with tempfile.TemporaryDirectory() as tmp:
            stub = Path(tmp, 'sysctl')
            stub.write_text('#!/bin/sh\nif [ "$1" = -n ]; then echo 9216; else '
                            '[ "$1" = debug.sce_xlate.start_flags=9216 ]; fi\n')
            stub.chmod(0o755)
            result = subprocess.run(['sh', str(HERE/'profile'), 'compile-deferral'],
                                    env={**os.environ, 'PATH': tmp+':'+os.environ['PATH']},
                                    text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
        with patch.dict('os.environ', {'OP_PS4_FW': ''}):
            plan = run.make_plan({'self': {'refused': {}}}, {'m3t2'})
        commands = [r[0] for r in plan.commands if r[3] == 'm3t2']
        self.assertEqual(len(commands), 14)  # native/interpreter/block; exact block remains a gap
        self.assertFalse(any(tier in cmd for cmd in commands for tier in ('compile-deferral', ' region', ' chain', ' helper')))
        self.assertIn('compile-deferral', h.TIERS)
        self.assertNotIn('actual-compile-guard', f.DRIVER_SCENARIOS)
        for cmd in commands:
            subprocess.run(['sh', '-n'], input=cmd, text=True, check=True)
        self.assertEqual(run.select_groups(['xlate_suspend_exact'], plan, []), {'setup', 'm3t2'})
        for name in f.BUILD_NAMES:
            self.assertEqual(run.select_groups([name], plan, []), {'setup', 'm3t2'})
        self.assertFalse(run.xlate_private_output(run.REPO, {'m3t2'}))
        self.assertTrue(run.xlate_private_output('/private/tmp/m3t2-evidence', {'m3t2'}))
        script = (HERE/'run.sh').read_text()
        self.assertIn('m2_cleanup', script)
        self.assertIn('kill -KILL "$m2_pid"', script)
        self.assertIn('trap', script)
        self.assertIn('timeout -k 2 300', script)

    def test_cleanup_kills_reaps_owned_target_and_restores_knobs(self):
        functions = (HERE/'run.sh').read_text().split('m2_main() (', 1)[0]
        script = functions + r'''
sysctl() { printf 'RESTORE %s\n' "$*" >&2; }
m2_manifest=old-manifest; m2_match=old-match; m2_flags=17; m2_signals=0; m2_translator=old-translator; m2_core=1
m2_dtrace_fraction=128
sleep 30 & m2_pid=$!; m2_runner=$m2_pid; saved=$m2_pid; m2_observer=
m2_cleanup || exit 1
if kill -0 "$saved" 2>/dev/null; then exit 2; fi
echo REAPED
'''
        result = subprocess.run(['sh'], input=script, text=True, capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('REAPED', result.stdout)
        for knob in ('exec_manifest=old-manifest', 'match=old-match', 'start_flags=17', 'guest_signals=0',
                     'translator=old-translator', 'kern.coredump=1', 'kern.dtrace.bufsize_max=128'):
            self.assertIn(knob, result.stderr)

    def test_tracer_flush_grace_and_forced_kill_are_distinguishable(self):
        functions = (HERE/'run.sh').read_text().split('m2_main() (', 1)[0]
        with tempfile.TemporaryDirectory() as tmp:
            script = functions + r'''
cd "$1" || exit 1
sh -c 'trap "sleep 0.1; exit 0" TERM; echo ready > ready; while :; do sleep 0.02; done' & child=$!
while [ ! -f ready ]; do sleep 0.01; done
m2_stop "$child" 1 graceful-forced || exit 2
[ ! -f graceful-forced ] || exit 3
rm -f ready
sh -c 'trap "" TERM; echo ready > ready; exec sleep 30' & child=$!
while [ ! -f ready ]; do sleep 0.01; done
m2_stop "$child" 0.05 forced; rc=$?
[ "$rc" -eq 137 ] && [ -f forced ] || exit 4
echo FLUSH-AND-WATCHDOG-PASS
'''
            result = subprocess.run(['sh', '-s', '--', tmp], input=script, text=True,
                                    capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('FLUSH-AND-WATCHDOG-PASS', result.stdout)

    def test_resource_sampler_records_numeric_sampled_peaks_and_minimum_free(self):
        functions = (HERE/'run.sh').read_text().split('m2_main() (', 1)[0]
        with tempfile.TemporaryDirectory() as tmp:
            script = functions + r'''
m2_dir=$1; m2_runner=103; m2_pid=101; m2_observer=102; n=0
kill() { n=$((n+1)); [ "$n" -le 3 ]; }
sleep() { :; }
ps() { if [ "$4" -eq 101 ]; then echo $((n*100)); else echo $((400-n*10)); fi; }
sysctl() { case "$2" in hw.pagesize) echo 4096 ;; *) echo $((1000-n*50));; esac; }
m2_sample || exit 1
cat "$m2_dir/resources"
echo 0
'''
            result = subprocess.run(['sh', '-s', '--', tmp], input=script, text=True,
                                    capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.split(),
                         'M3T2-RESOURCES 1 3 300 390 850 4096 0'.split())
        runner = (HERE/'run.sh').read_text()
        self.assertIn('m2_buffer=4m; m2_switchrate=1000hz', runner)
        self.assertIn('bufresize=manual', runner)
        self.assertIn('m2_stop "$m2_observer" 30', runner)
        self.assertNotIn('#pragma D option switchrate', generator.generate())

    def test_fixture_build_metadata_support_and_lint(self):
        self.assertFalse({p.name for p in build.xlate_static_sources()} & f.ASSEMBLY_UNITS)
        for name in f.BUILD_NAMES:
            build.lint_xlate(name, '1000: pushq %rbp\n1001: fxsave64 (%rsp)\n1002: vmovdqu %ymm0, (%rax)')
            with self.assertRaises(ValueError):
                build.lint_xlate(name, '1000: mfence')
        with tempfile.TemporaryDirectory() as tmp:
            calls = []
            def raw(cc, lld, name, sources, out, defines=()):
                calls.append(('raw', name, sources, defines))
                p = Path(tmp, name+'.obj'); p.touch(); return p
            def public(cc, lld, sdk, out, source, output, defines=(), extra_sources=()):
                calls.append(('public', output, extra_sources, defines))
                p = Path(tmp, output+'.obj'); p.touch(); return p
            dest = Path(tmp, 'stage'); dest.mkdir()
            with patch.object(build, 'build_image', side_effect=raw), \
                 patch.object(build, 'build_orbsdk_image', side_effect=public), \
                 patch.object(build, 'run', return_value='1000: retq'):
                build.build_m3t2_suspend_fixtures('clang', 'lld', 'sdk', tmp, dest)
            self.assertEqual({p.name for p in dest.iterdir()}, f.BUILD_NAMES |
                             {'m3t2-observer.d', 'm3t2-profile', 'm3t2-run.sh'})
            self.assertEqual([x[0] for x in calls], ['raw','public']*len(f.IMAGES))
            for leg, name, sources, defines in calls:
                self.assertTrue(any(Path(p).name == f.SUPPORT[0] for p in sources))
                if leg == 'public':
                    self.assertIn(f.PUBLIC_DEFINE, defines)


if __name__ == '__main__':
    unittest.main()
