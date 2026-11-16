# SPDX-License-Identifier: BSD-2-Clause
"""Invented records only; no kernel, JIT build, VM or measurement data."""
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import signal
import struct
import subprocess
import sys
import tempfile
import unittest

import c1
import c1_fixtures as f


def plan():
    manifest = f.source_contract()
    manifest.update(artifact_state='BUILT_NOT_RUN', fixtures=[], init_images={})
    for work in ('integer', 'empty'):
        spec = f.fixture_spec(work, 11, 1)
        spec['images'] = {'static': {'path': 'extra/root/orbis/xlate_c1_static_' + work + '_warm',
                                     'sha256': '1' * 64}}
        manifest['fixtures'].append(spec)
    manifest['init_images']['xlate_lk_empty_timing'] = dict(
        workload_id=7, iterations=0, warmup=0, success_exit_status=7,
        checksum_record=False, sha256='2'*64)
    return dict(schema=c1.SCHEMA, oracle_profile='EPYC-Rome-v1', environment='mac-tcg-amd64',
                calibration='invented current-pin full gate artifact', x86jit_pin='a'*40,
                ordering='full-tso', invocation_manifest_sha256='3'*64, fixture_manifest_sha256='4'*64,
                translator_sha256='5'*64, kernel_sha256='6'*64,
                owner_limits={'memory': dict(value=None, unit='bytes', source='invented missing input')},
                fixtures=manifest, attempts=[dict(id='test1', session='tcg1', repetition=1, pair='pair1',
                order='AB', image='xlate_c1_static_integer_warm', leg='translated', timeout_s=60,
                config=dict(mode='E0', count=False, observer=False, timing='primary', fp=True))])


def capture(p, a):
    spec = c1.image_spec(p, a)
    pid, tid = 70, 80
    lines = ['C1-RUN-RC ' + str(spec['exit_status']), 'C1-TRACE-RC 0', 'C1-CLEANUP 0',
             'C1-IMAGE-SHA256 ' + spec['image_sha256'],
             'C1-FIXTURES-SHA256 ' + p['fixture_manifest_sha256'], 'C1|1|BEGIN|10']
    def event(kind, ns, *values, thread=tid):
        lines.append('|'.join(map(str, ['C1', 1, kind, pid, thread, ns, *values])))
    event('EXEC', 20)
    if a['leg'] == 'translated':
        event('REGISTER', 30, 2)
        bits = c1.flags(a['config'])
        event('REPORT', 40, 5, 1 << 47, int(p['x86jit_pin'][:16], 16),
              (bits & ~c1.FP) | (1 if bits & c1.FP else 0) | 2)
    for seq in (1, 2, 3):
        if a['leg'] == 'translated' and a['config']['timing'] == 'diagnostic':
            snap = lambda n: n if a['config']['observer'] else c1.SENTINEL
            event('REPORT', 42+10*seq, 9, 1, seq, seq)
            event('REPORT', 43+10*seq, 10, seq*7, snap(seq), snap(0))
            event('REPORT', 44+10*seq, 8, snap(seq), snap(10*seq),
                  seq*100 if a['config']['count'] else c1.SENTINEL)
        event('MARK', 50+seq*10, f.MAGIC, seq, spec['workload_id'], spec['iterations'], spec['warmup'], 1)
    if a['leg'] == 'translated':
        if a['config']['timing'] == 'diagnostic':
            snap = lambda n: n if a['config']['observer'] else c1.SENTINEL
            event('REPORT', 85, 9, 1, 4, 5)
            event('REPORT', 86, 10, 28, snap(4), snap(0))
            event('REPORT', 87, 8, snap(4), snap(40), 400 if a['config']['count'] else c1.SENTINEL)
        event('REPORT', 90, 7, 30, 5, 0)
    event('EXIT', 100)
    lines += ['C1|1|END|110', 'C1-STDERR-BEGIN', 'C1-STDERR-END']
    if spec['variant'] != 'init':
        record = (f.MAGIC, 1, spec['workload_id'], spec['iterations'], spec['warmup'],
                  spec['expected_checksum'], spec['expected_checksum'], 0, spec['work_items'], 0)
        lines.append('C1-RESULT ' + struct.pack('<10Q', *record).hex())
    else:
        lines.append('C1-RESULT ')
    return '\n'.join(lines) + '\n'


class SparseTests(unittest.TestCase):
    def setUp(self):
        self.p = plan()
        self.a = self.p['attempts'][0]

    def parse(self, raw=None):
        return c1.parse_sparse(capture(self.p, self.a) if raw is None else raw, self.p, self.a)

    def test_valid_native_translated_and_init(self):
        self.assertEqual(self.parse()['raw_ns'], 10)
        self.assertEqual(self.parse()['locks']['hold'], 'UNMEASURED')
        self.assertEqual(self.parse()['exec_to_registration_ns'], 10)
        self.a['leg'] = 'native'
        self.assertEqual(self.parse()['exec_to_registration_ns'], 'UNMEASURED')
        self.a['image'] = 'xlate_lk_empty_timing'
        self.assertEqual(self.parse()['checksum'], None)
        self.a['leg'] = 'translated'
        self.assertEqual(self.parse()['exec_to_main_ns'], 40)

    def test_reject_missing_duplicate_reordered_and_wrong_raw_marker_fields(self):
        raw = capture(self.p, self.a)
        marker = next(line for line in raw.splitlines() if '|MARK|' in line)
        for changed in (raw.replace(marker+'\n', ''), raw+marker+'\n',
                        raw.replace(f'|{f.MAGIC}|1|', f'|{f.MAGIC}|2|'),
                        raw.replace(f'|{f.MAGIC}|2|1|11|1|1', f'|{f.MAGIC}|2|2|11|1|1'),
                        raw.replace('|70|80|80|', '|70|81|80|'),
                        raw.replace('|70|80|80|', '|70|80|65|')):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                self.parse(changed)

    def test_cross_cpu_buffer_order_is_not_marker_order(self):
        lines = capture(self.p, self.a).splitlines()
        events = [x for x in lines if x.startswith('C1|')]
        others = [x for x in lines if not x.startswith('C1|')]
        self.assertEqual(self.parse('\n'.join(others+events[::-1]))['raw_ns'], 10)

    def test_reject_drops_errors_truncation_hash_config_and_status(self):
        raw = capture(self.p, self.a)
        for changed in (raw.replace('C1-STDERR-END', 'dtrace: 1 drop on CPU 0\nC1-STDERR-END'),
                        raw+'dtrace: 1 drop\n', raw.replace('C1|1|END|110', ''),
                        raw.replace('C1-RUN-RC 0', 'C1-RUN-RC 124'),
                        raw.replace('C1-CLEANUP 0', 'C1-CLEANUP 1'),
                        raw.replace('C1-TRACE-RC 0', 'C1-TRACE-RC 1'),
                        raw.replace('C1-IMAGE-SHA256 '+'1'*64, 'C1-IMAGE-SHA256 '+'9'*64),
                        raw.replace('|40|5|', '|40|6|'), raw.replace('|11\n', '|9\n'),
                        raw.replace('C1|1|BEGIN|10', 'C1|1|BEGIN|10\nC1|1|BEGIN|10'),
                        raw.replace('|70|80|80|', '|70|80|180|')):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                self.parse(changed)

    def test_checksum_size_work_and_status(self):
        raw = capture(self.p, self.a)
        result = next(l for l in raw.splitlines() if l.startswith('C1-RESULT '))
        data = bytearray.fromhex(result.split()[1])
        for i in range(10):
            mutated = bytearray(data)
            mutated[i*8] ^= 1
            with self.subTest(field=i), self.assertRaises(ValueError):
                self.parse(raw.replace(result, 'C1-RESULT '+mutated.hex()))
        for altered in (data[:-1], data+b'\0'):
            with self.assertRaises(ValueError):
                self.parse(raw.replace(result, 'C1-RESULT '+altered.hex()))

    def test_shared_compile_samples_are_not_summed(self):
        raw = capture(self.p, self.a).replace('C1|1|EXIT', 'C1|1|REPORT|70|81|89|7|25|100|0\nC1|1|EXIT')
        self.assertEqual(self.parse(raw)['compile_ns'], 30)
        duplicate = raw + 'C1|1|REPORT|70|81|89|7|25|100|0\n'
        with self.assertRaises(ValueError):
            self.parse(duplicate)

    def test_main_exit_stats_required_even_with_worker_stats(self):
        raw = capture(self.p, self.a)
        for changed in (raw.replace('|80|90|7|', '|81|90|7|'),
                        raw.replace('|80|90|7|', '|80|79|7|')):
            with self.assertRaises(ValueError):
                self.parse(changed)

    def test_compile_unmeasured_propagates_through_stats_and_subtraction(self):
        raw = capture(self.p, self.a)
        for changed in (raw.replace('|7|30|', f'|7|{c1.SENTINEL}|'),
                        raw.replace('C1|1|EXIT', f'C1|1|REPORT|70|81|89|7|{c1.SENTINEL}|1|0\nC1|1|EXIT')):
            self.assertEqual(self.parse(changed)['compile_ns'], c1.UNMEASURED)
        self.a['config']['timing'] = 'diagnostic'
        raw = capture(self.p, self.a)
        for value in (14, 21):
            result = self.parse(raw.replace(f'|10|{value}|', f'|10|{c1.SENTINEL}|'))
            self.assertEqual(result['timed_compile_ns'], c1.UNMEASURED)
            self.assertIn(c1.UNMEASURED, [s['compile_ns'] for s in result['phases']])

    def test_main_exit_phase_header_must_follow_end(self):
        self.a['config']['timing'] = 'diagnostic'
        raw = capture(self.p, self.a)
        # The tuple stays ordered, but its header precedes END at 80.
        with self.assertRaisesRegex(ValueError, 'exit phase precedes END'):
            self.parse(raw.replace('|80|85|9|', '|80|79|9|'))

    def test_diagnostic_phases_counts_and_disabled_values(self):
        self.a['config'].update(timing='diagnostic', count=True, observer=True)
        result = self.parse()
        self.assertEqual([s['phase'] for s in result['phases']], [1, 2, 3, 4])
        self.assertEqual(result['phases'][1]['instructions'], 200)
        self.assertEqual(result['timed_compile_ns'], 7)
        self.assertEqual(result['timed_instructions'], 100)
        self.assertEqual(result['timed_blocks'], 1)
        raw = capture(self.p, self.a)
        for changed in (raw.replace('|9|1|2|2', '|9|2|2|2'),
                        raw.replace('|10|14|2|0', '|10|6|2|0'),
                        raw.replace('|8|2|20|200', '|8|3|20|200'),
                        raw.replace('C1|1|REPORT|70|80|64|8|2|20|200\n', ''),
                        raw.replace('|9|1|4|5', '|9|1|3|5')):
            with self.assertRaises(ValueError):
                self.parse(changed)
        self.a['config'].update(count=False, observer=False)
        self.assertEqual(self.parse()['phases'][0]['instructions'], 'UNMEASURED')

    def test_prelaunch_allow_list_and_fixture_validation(self):
        c1.validate_plan(self.p)
        for update in ({'count': True}, {'observer': True}, {'fp': False}, {'mode': 'E2'}, {'extra': True}):
            changed = deepcopy(self.p)
            changed['attempts'][0]['config'].update(update)
            with self.assertRaises(ValueError):
                c1.validate_plan(changed)
        self.a['config'].update(timing='diagnostic', count=True, observer=True, fp=False, mode='R')
        self.assertEqual(c1.flags(self.a['config']), 1016)
        self.p['fixtures']['fixtures'][0]['work_items'] += 1
        with self.assertRaises(ValueError):
            c1.validate_plan(self.p)

    def test_plan_input_hash_and_duplicate_json(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            raw = json.dumps(self.p.pop('fixtures'))
            (directory/'fixtures.json').write_text(raw)
            self.p['fixture_manifest_path'] = 'fixtures.json'
            self.p['fixture_manifest_sha256'] = hashlib.sha256(raw.encode()).hexdigest()
            (directory/'plan.json').write_text(json.dumps(self.p))
            c1.load_plan(directory/'plan.json')
            (directory/'fixtures.json').write_text(raw+' ')
            with self.assertRaises(ValueError):
                c1.load_plan(directory/'plan.json')
        with self.assertRaises(ValueError):
            json.loads('{"a":1,"a":2}', object_pairs_hook=c1.json_object)

    def test_pair_signed_correction_and_mismatched_scope(self):
        work = self.parse()
        self.a['image'] = 'xlate_c1_static_empty_warm'
        empty = self.parse()
        empty['id'] = 'control'
        empty['raw_ns'] = 15
        self.assertEqual(c1.corrected_pair(work, empty)['corrected_ns'], -5)
        for key, value in (('session', 'tcg2'), ('warmup', 0), ('iterations', 12),
                           ('x86jit_pin', 'f'*40), ('marker_boundary', 'runner'), ('config', {})):
            bad = dict(empty, **{key: value})
            with self.subTest(key=key), self.assertRaises(ValueError):
                c1.corrected_pair(work, bad)

    def test_cluster_summary_protocol_and_drift_keeps_slow_runs(self):
        base = dict(self.parse(), corrected_ns=10)
        rows = [dict(base, id=f'{s}_{r}', session=f's{s}', repetition=r,
                     order='AB' if r%2 else 'BA', corrected_ns=10 if s < 2 else 100)
                for s in range(3) for r in range(1, 11)]
        result = c1.summarize(rows)
        self.assertEqual(result['n'], 30)
        self.assertTrue(result['drift_alarm'])
        self.assertTrue(result['repetition_protocol_met'])
        self.assertEqual(result['p95'], 100)
        self.assertEqual(result, c1.summarize(rows))
        with self.assertRaises(ValueError):
            c1.summarize(rows+[rows[0]])
        with self.assertRaises(ValueError):
            c1.summarize(rows+[dict(base, id='other', image_sha256='9'*64)])


class LockTests(unittest.TestCase):
    def sparse(self, entries=None, *, thread=80):
        p = plan()
        a = p['attempts'][0]
        a['config']['timing'] = 'diagnostic'
        if entries is None:
            entries = [(4, 7, 4, 0, 0, [0, 3, 0, 1]+[0]*28, [4]+[0]*31),
                       (1, 2, 2, 1, 1, [0, 0, 1]+[0]*29, [0, 1]+[0]*30),
                       (0, 0, 0, 0, 0, [0]*32, [0]*32)]
        payloads = [(0, 1, int(not any(e[0] for e in entries)))]
        for index, (n, total_h, max_h, total_w, max_w, holds, waits) in enumerate(entries):
            base = 1 + index*35
            payloads += [(base, n, 0), (base+1, total_h, total_w), (base+2, max_h, max_w)]
            payloads += [(base+3+i, h, w) for i, (h, w) in enumerate(zip(holds, waits))]
        rows = '\n'.join(f'C1|1|REPORT|70|{thread}|88|11|{tag}|{b}|{c}'
                         for tag, b, c in payloads) + '\n'
        raw = capture(p, a).replace('C1|1|REPORT|70|80|90|7|', rows+'C1|1|REPORT|70|80|90|7|')
        return p, a, raw

    def test_upstream_snapshot_at_main_exit_has_separate_nested_groups(self):
        p, a, raw = self.sparse()
        locks = c1.parse_sparse(raw, p, a)['locks']
        self.assertEqual(locks['hold'], dict(compile_serial=7, default_module=2, nondefault_module=0))
        self.assertEqual(locks['wait'], dict(compile_serial=0, default_module=1, nondefault_module=0))
        self.assertFalse(locks['empty'])
        self.assertIn('not-drained', locks['scope'])
        self.assertEqual(locks['groups'][0]['hold']['quantile_upper_ns'], {'50':1, '95':7, '99':7})
        # Worker snapshots are alternatives; their serial total must never be added.
        worker = '\n'.join(line.replace('|80|88|', '|81|88|') for line in raw.splitlines() if '|88|11|' in line)
        worker_phase = '\n'.join(line.replace('|80|8', '|81|8') for line in raw.splitlines()
                                 if any(line.startswith(f'C1|1|REPORT|70|80|{t}|') for t in (85, 86, 87)))
        self.assertEqual(c1.parse_sparse(raw+'\n'+worker_phase+'\n'+worker, p, a)['locks']['hold'], locks['hold'])

    def test_upstream_empty_and_saturation_are_explicit(self):
        zero = (0, 0, 0, 0, 0, [0]*32, [0]*32)
        p, a, raw = self.sparse([zero]*3)
        locks = c1.parse_sparse(raw, p, a)['locks']
        self.assertTrue(locks['empty'])
        self.assertEqual(locks['hold']['compile_serial'], 0)
        self.assertEqual(locks['groups'][0]['hold']['quantile_upper_ns']['50'], c1.UNMEASURED)
        maximum = c1.SENTINEL
        saturated = (maximum, maximum, maximum, 0, 0, [0]*31+[maximum], [maximum]+[0]*31)
        p, a, raw = self.sparse([saturated, zero, zero])
        locks = c1.parse_sparse(raw, p, a)['locks']
        self.assertEqual(locks['hold']['compile_serial'], maximum)
        self.assertTrue(locks['groups'][0]['hold']['saturated'])
        self.assertEqual(locks['groups'][0]['hold']['quantile_upper_ns']['99'], c1.UNMEASURED)

    def test_upstream_log2_histogram_boundaries(self):
        for ns in (0, 1, 2, 3, 4, (1 << 30)-1, 1 << 30, c1.SENTINEL):
            bucket = min(ns.bit_length(), 31)
            counts = [int(i == bucket) for i in range(32)]
            dist = c1.lock_distribution(1, ns, ns, counts)
            self.assertEqual(dist['quantile_upper_ns']['50'],
                             'UNBOUNDED' if bucket == 31 else 0 if bucket == 0 else (1 << bucket)-1)

    def test_upstream_snapshot_requires_complete_ordered_attributed_records(self):
        p, a, raw = self.sparse()
        row = next(line for line in raw.splitlines() if '|11|50|' in line)
        mutations = [raw.replace(row+'\n', ''), raw+row+'\n', raw.replace('|11|50|', '|11|51|'),
                     raw.replace('|11|0|1|0', '|11|0|2|0'), raw.replace('|11|0|1|0', '|11|0|1|1'),
                     raw.replace('|11|1|4|0', '|11|1|3|0'), raw.replace('|80|88|', '|80|86|'),
                     raw.replace('|80|88|', '|80|91|'), raw.replace('|80|88|', '|81|88|')]
        for changed in mutations:
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                c1.parse_sparse(changed, p, a)
        a['config']['timing'] = 'primary'
        primary = capture(p, a) + '\n'.join(line for line in raw.splitlines() if '|88|11|' in line)
        with self.assertRaisesRegex(ValueError, 'instrumented primary'):
            c1.parse_sparse(primary, p, a)

    def test_unmeasured_is_not_inferred_from_compile_or_observer(self):
        self.assertEqual(c1.lock_telemetry()['wait'], 'UNMEASURED')
        with self.assertRaises(ValueError):
            c1.lock_telemetry(dict(schema='openprospero.c1-lock.v1', status='UNMEASURED', hold=0, wait=0))

    def record(self):
        dist = dict(count=4, sum_ns=70, max_ns=30, upper_ns=[10, 20, 40, None], buckets=[1, 2, 1, 0])
        return dict(schema='openprospero.c1-lock.v1', status='MEASURED', scope='process-cumulative',
                    source='invented upstream adapter', pin='b'*40, drained=True,
                    groups=[dict(lock='module', worker='foreground', mxcsr='default', failures=0,
                                 hold=deepcopy(dist), wait=deepcopy(dist))])

    def test_versioned_hold_wait_histograms_and_explicit_empty_samples(self):
        result = c1.lock_telemetry(self.record())
        self.assertEqual(result['groups'][0]['hold']['quantile_upper_ns'], {'50':20, '95':40, '99':40})
        record = self.record()
        for kind in ('hold', 'wait'):
            record['groups'][0][kind].update(count=0, sum_ns=0, max_ns=0, buckets=[0, 0, 0, 0])
        self.assertEqual(c1.lock_telemetry(record)['groups'][0]['wait']['quantile_upper_ns']['50'], 'UNMEASURED')
        for mutation in ('schema', 'drained', 'count', 'hist', 'duplicate'):
            record = self.record()
            if mutation == 'schema': record['schema'] = 'v2'
            if mutation == 'drained': record['drained'] = False
            if mutation == 'count': record['groups'][0]['hold']['count'] = 3
            if mutation == 'hist': record['groups'][0]['hold']['upper_ns'] = [20, 10, 40, None]
            if mutation == 'duplicate': record['groups'] *= 2
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                c1.lock_telemetry(record)


class RunnerTests(unittest.TestCase):
    def gate(self):
        result = dict(schema='openprospero.c1gate.v1', valid='true', boundary='publication-native-proxy',
            native_call_tag='untagged', kernel_handler='included-in-native-roundtrip', real_xi_ns='UNKNOWN',
            additional_xi_cost_ns='UNKNOWN', hvf_exit_cost_ns='UNMEASURED', iterations='100',
            environment_asserted='hvf', target_os='freebsd', target_arch='aarch64', mode='E0',
            count='off', observer='off', timing='primary', ordering_requested='entso-verified',
            x86jit_commit='a'*40, fp_state_sha256='b'*64, pair_order='control-ops', fp_order='off-on',
            xi_version='2', ctx_bytes='960', fp_bytes_validated='768', mode_applies='false',
            ordering_action='none-no-guest-execution', pid='70', success_ret0='70', success_ret1_raw='0',
            success_carry='false', error_ret0='9', error_ret1_raw='0', error_carry='true')
        for cell in c1.CELLS:
            result.update({cell+'_raw_ns': '1000', cell+'_empty_ns': '1200', cell+'_corrected_ns': '-200', cell+'_per_operation_ns': '-2.000000'})
        result.update(publication_fp_delta_batch_ns='0', combined_fp_delta_batch_ns='0',
                      publication_fp_delta_per_operation_ns='0.000000', combined_fp_delta_per_operation_ns='0.000000')
        return result

    def parse_gate(self, data, expected=None):
        return c1.parse_key_values('\n'.join(f'{k}={v}' for k, v in data.items()),
                                   self.gate() if expected is None else expected, kind='c1gate')

    def runner(self):
        spec = f.fixture_spec('integer', 11)
        data = dict(c1run_schema='1', valid='true', boundary='compute-only-runner-dispatch',
                    marker_boundary='runner-syscall-exit-receive', publication='not-applicable',
                    address_mode='flat-offset-owned', elf_sha256='1'*64, runner_manifest_sha256='2'*64,
                    fixture_manifest_sha256='3'*64, cpuid_sha256='4'*64, x86jit_pin='a'*40,
                    mode='E0', ordering='full-tso', primary='true', count='false', observer='false',
                    checksum=str(spec['expected_checksum']), iterations='11', workload='1', work='11',
                    temperature='warm', phase_1_ns='100', phase_2_ns='200', phase_3_ns='400',
                    run_to_exit_ns='500', timed_raw_ns='200', lock_hold='UNMEASURED', lock_wait='UNMEASURED',
                    payload_source_instructions_per_invocation=str(spec['payload_guest_instructions']))
        for prefix, calls, compile_ns in [('phase_1_process',1,10), ('phase_2_process',2,20),
                ('phase_3_process',3,30), ('process_at_exit',5,40), ('process_after_drain',5,50), ('timed',1,10)]:
            data.update({prefix+'_calls': str(calls), prefix+'_compile_ns': str(compile_ns)})
            for key in ('blocks','regions','host_bytes','instructions'):
                data[prefix+'_'+key] = 'UNMEASURED'
        return data

    def test_c1run_phase_attribution_disabled_counters_and_boundary(self):
        data = self.runner()
        def parse(data, expected=None):
            return c1.parse_key_values('\n'.join(f'{k}={v}' for k,v in data.items()),
                                      self.runner() if expected is None else expected, kind='c1run')
        self.assertEqual(parse(data)['locks']['hold'], 'UNMEASURED')
        for key, value in (('phase_3_ns','190'), ('timed_compile_ns','50'), ('lock_hold','100'),
                           ('phase_1_process_instructions','0'), ('process_after_drain_compile_ns','0'),
                           ('work','12'), ('marker_boundary','kernel-entry-to-entry')):
            changed = dict(data, **{key:value})
            with self.subTest(key=key), self.assertRaises(ValueError):
                parse(changed, changed)  # even an incorrect manifest cannot bless these records
        for key in ('phase_2_ns', 'checksum', 'process_at_exit_compile_ns'):
            changed = dict(data)
            del changed[key]
            with self.assertRaises(ValueError):
                parse(changed)

    def diagnostic_runner(self, contention=False, empty=False, saturated=False):
        data = self.runner()
        data.update(primary='false', lock_hold='VERSIONED', lock_wait='VERSIONED')
        for prefix, drained in (("locks_at_exit", 'false'), ("locks_after_drain", 'true')):
            data.update({prefix+'_schema': 'openprospero.c1-lock.v2',
                         prefix+'_scope': 'process-cumulative-completed-acquisitions',
                         prefix+'_drained': drained, prefix+'_empty': str(empty).lower(),
                         prefix+'_saturated': str(saturated).lower(), prefix+'_row_0': f'1,{int(empty)}'})
            for i in range(3):
                base = 1 + i * 35
                n = 0 if empty else c1.SENTINEL if saturated else 2
                data[f'{prefix}_row_{base}'] = f'{n},0'
                data[f'{prefix}_row_{base+1}'] = data[f'{prefix}_row_{base+2}'] = '0,0'
                for bucket in range(32):
                    data[f'{prefix}_row_{base+3+bucket}'] = f'{n},{n}' if bucket == 0 else '0,0'
        if contention:
            spec = f.fixture_spec('contention', 11, 1)
            data.update(c1run_schema='2', threads='2', contention_raw_ns='200', snapshot_scope='process-cumulative-shared-vm',
                        workload='9', checksum=str(spec['expected_checksum']), work=str(spec['work_items']),
                        payload_source_instructions_per_invocation=str(spec['payload_guest_instructions']))
            for thread in range(2):
                prefix = f'thread_{thread}_'
                data.update({prefix+'id': str(thread), prefix+'barrier': 'released-before-start', prefix+'barrier_ns': '150',
                             prefix+'calls': '6', prefix+'checksum': data['checksum'], prefix+'work': data['work'],
                             prefix+'run_to_exit_ns': '500'})
                for key, value in list(data.items()):
                    if key.startswith(('phase_', 'timed_')):
                        data[prefix+key] = value
                data[prefix+'phase_2_process_calls'] = '3'
                data[prefix+'phase_3_process_calls'] = '4'
            for key in list(data):
                if key.startswith(('phase_', 'timed_')): del data[key]
            data['process_at_exit_calls'] = data['process_after_drain_calls'] = '12'
        return data

    def parse_runner(self, data):
        return c1.parse_key_values('\n'.join(f'{k}={v}' for k, v in data.items()), data, kind='c1run')

    def test_diagnostic_locks_empty_saturated_nested_and_alternate_snapshots(self):
        for empty, saturated in ((False, False), (True, False), (False, True)):
            result = self.parse_runner(self.diagnostic_runner(empty=empty, saturated=saturated))
            locks = result['locks']
            self.assertEqual(locks['status'], 'MEASURED')
            self.assertEqual(locks['empty'], empty)
            self.assertEqual(locks['saturated'], saturated)
            self.assertFalse(locks['drained'])
            self.assertTrue(locks['after_drain']['drained'])
            self.assertEqual(set(locks['hold']), {'compile_serial', 'default_module', 'nondefault_module'})
            self.assertIn('never-add', locks['aggregation'])
        data = self.diagnostic_runner()
        for key, value in (('primary', 'true'), ('lock_hold', '100'),
                ('locks_at_exit_schema', 'unversioned'), ('locks_at_exit_empty', 'true'),
                ('locks_at_exit_saturated', 'true'), ('locks_at_exit_row_106', '0,0'),
                ('locks_at_exit_row_1', '3,0'), ('locks_at_exit_row_2', '0,1'),
                ('locks_at_exit_row_0', '2,0'), ('locks_after_drain_drained', 'false'),
                ('locks_at_exit_row_1', str(2**64)+',0')):
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.parse_runner(dict(data, **{key: value}))
        for key in ('locks_at_exit_row_105', 'locks_after_drain_schema'):
            changed = dict(data); del changed[key]
            with self.assertRaises(ValueError): self.parse_runner(changed)
        changed = self.diagnostic_runner()
        changed['locks_after_drain_row_1'] = '1,0'
        changed['locks_after_drain_row_4'] = '1,1'
        with self.assertRaisesRegex(ValueError, 'reversal'): self.parse_runner(changed)

    def test_nonzero_nested_holds_are_retained_by_lock_without_a_total(self):
        data = self.diagnostic_runner()
        for prefix in ('locks_at_exit', 'locks_after_drain'):
            for index, hold in enumerate((10, 5, 0)):
                base = 1 + index * 35
                n = 2 if hold else 0
                data[f'{prefix}_row_{base}'] = f'{n},0'
                data[f'{prefix}_row_{base+1}'] = f'{n*hold},{n*2}'
                data[f'{prefix}_row_{base+2}'] = f'{hold},{2 if n else 0}'
                for bucket in range(32):
                    data[f'{prefix}_row_{base+3+bucket}'] = f'{n if bucket == hold.bit_length() else 0},{n if bucket == 2 else 0}'
        locks = self.parse_runner(data)['locks']
        self.assertEqual(locks['hold'], dict(compile_serial=20, default_module=10, nondefault_module=0))
        self.assertEqual(locks['wait']['compile_serial'], 4)
        self.assertEqual(locks['groups'][0]['hold']['quantile_upper_ns']['95'], 15)

    def test_count_and_observer_thread_deltas_do_not_sum_shared_process_counters(self):
        data = self.diagnostic_runner(contention=True)
        data.update(count='true', observer='true')
        for prefix, total in (('process_at_exit', 7), ('process_after_drain', 9)):
            for counter in ('blocks', 'regions', 'host_bytes'): data[prefix+'_'+counter] = str(total)
            data[prefix+'_instructions'] = '20'
        for thread in range(2):
            for phase, total in ((1, 1), (2, 3), (3, 5)):
                for counter in ('blocks', 'regions', 'host_bytes'):
                    data[f'thread_{thread}_phase_{phase}_process_{counter}'] = str(total)
                data[f'thread_{thread}_phase_{phase}_process_instructions'] = str(phase * 3)
            for counter in ('blocks', 'regions', 'host_bytes'):
                data[f'thread_{thread}_timed_{counter}'] = '2'
            data[f'thread_{thread}_timed_instructions'] = '3'
        # Both ENDs see five shared publications. The authoritative process sees
        # seven at exit, rather than a fabricated sum of ten thread samples.
        self.assertEqual(self.parse_runner(data)['process_at_exit_blocks'], '7')
        changed = dict(data, thread_1_timed_instructions='4')
        with self.assertRaises(ValueError): self.parse_runner(changed)

    def test_two_approved_threads_share_non_additive_snapshots(self):
        data = self.diagnostic_runner(contention=True)
        result = self.parse_runner(data)
        self.assertEqual(result['locks']['groups'][0]['hold']['count'], 2)
        self.assertNotIn('total_hold_ns', result['locks'])
        for key, value in (('primary', 'true'), ('threads', '3'), ('thread_1_id', '0'),
                ('thread_1_checksum', '0'), ('thread_1_barrier', 'missing'),
                ('thread_1_phase_2_process_calls', '2'), ('thread_1_phase_3_ns', '190'),
                ('thread_1_timed_compile_ns', '20'), ('contention_raw_ns', '400'),
                ('thread_1_barrier_ns', '201'), ('process_at_exit_calls', '24'),
                ('snapshot_scope', 'per-thread'), ('workload', '1'), ('thread_2_id', '2')):
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.parse_runner(dict(data, **{key: value}))
        for key in ('thread_1_phase_3_ns', 'thread_1_checksum'):
            changed = dict(data); del changed[key]
            with self.assertRaises(ValueError): self.parse_runner(changed)

    def test_proxy_requires_labels_and_uses_n_not_n_minus_one(self):
        result = self.parse_gate(self.gate())
        self.assertEqual(result['combined_on_corrected_ns'], '-200')
        for key, value in (('boundary','real-xi'), ('native_call_tag','guest'), ('real_xi_ns','0'),
                           ('target_arch','x86_64'), ('additional_xi_cost_ns','0'),
                           ('combined_on_corrected_ns','200')):
            data = self.gate()
            data[key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.parse_gate(data)
            expected = deepcopy(data)
            with self.subTest(untrusted_expectation=key), self.assertRaises(ValueError):
                self.parse_gate(data, expected)

    def test_duplicate_and_failed_records_rejected(self):
        raw = '\n'.join(f'{k}={v}' for k,v in self.gate().items())
        for output, args in ((raw+'\nvalid=true', {}), (raw, {'status':124}),
                             (raw, {'stderr':'dtrace: drop'}), (raw+'\nnot a record', {})):
            with self.assertRaises(ValueError):
                c1.parse_key_values(output, self.gate(), kind='c1gate', **args)


class SelectionTests(unittest.TestCase):
    def test_c1_is_opt_in_and_packed_with_only_sparse_probes(self):
        import run
        ordinary = run.make_plan({'title': {'staged': False}}, {'xlate'})
        self.assertNotIn('c1', ordinary.groups)
        p = plan()
        explicit = run.make_plan({'c1_plan': p}, {'setup', 'c1'})
        commands = [cmd for cmd, _, _, group in explicit.commands if group == 'c1']
        self.assertEqual(len(commands), 1)
        self.assertIn('syscall:orbis:getppid:entry', commands[0])
        self.assertNotIn('syscall:orbis::entry', commands[0])
        setup = [cmd for cmd, _, _, group in explicit.commands if group == 'setup']
        self.assertFalse(any('syscall:orbis::entry' in cmd for cmd in setup))
        chosen = run.select_groups(['c1'], explicit, [])
        self.assertEqual(chosen, {'setup', 'c1'})

    def test_bad_selection_and_knobs_fail_before_vm_or_build(self):
        import contextlib
        import io
        from unittest.mock import patch
        import run
        for args in (['--only', 'c1'], ['--c1-plan','missing.json'],
                     ['--only','c1','--c1-plan','missing.json','--no-build']):
            with patch.object(sys, 'argv', ['run.py', *args]), patch.object(run, 'Console') as vm, \
                    patch.object(run.subprocess, 'run') as build, contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    run.main()
                vm.assert_not_called()
                build.assert_not_called()

    def test_invalid_transport_attempt_is_retained_and_stops_session(self):
        class Runner:
            def __init__(self, out):
                self.out = out
                self.results = []
            def sh(self, script, timeout):
                raise TimeoutError('invented transport timeout')
            def check(self, *args):
                self.results.append(args)
        with tempfile.TemporaryDirectory() as directory:
            runner = Runner(directory)
            with self.assertRaises(RuntimeError):
                c1.execute(runner, plan())
            record = json.loads((Path(directory)/'c1-attempts.jsonl').read_text())
            self.assertIs(record['result']['valid'], False)
            self.assertIn('transport', record['result']['reason'])
            self.assertFalse(runner.results[0][1])
            self.assertEqual((Path(directory)/'c1-attempts.jsonl').stat().st_mode & 0o777, 0o600)


class ShellTests(unittest.TestCase):
    def test_restore_all_knobs_on_success_timeout_partial_setup_and_term(self):
        p = plan()
        a = p['attempts'][0]
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            stub = directory/'stub'
            stub.write_text('''#!''' + sys.executable + '''
import os, pathlib, signal, sys, time
name=pathlib.Path(sys.argv[0]).name
mode=os.environ['C1_TEST_MODE']
if name == 'sha256': print('1'*64); sys.exit(0)
if name == 'kldload': sys.exit(0)
if name == 'sysctl':
    if '-n' in sys.argv: print('saved-'+sys.argv[-1]); sys.exit(0)
    with open(os.environ['C1_TEST_LOG'], 'a') as f: f.write(' '.join(sys.argv[1:])+'\\n')
    sys.exit(1 if (mode == 'setup-fail' and 'kern.coredump=0' in sys.argv) or
        (mode == 'restore-fail' and 'debug.sce_xlate.match=saved-debug.sce_xlate.match' in sys.argv) else 0)
if name == 'dtrace':
    out=pathlib.Path(sys.argv[sys.argv.index('-o')+1])
    def stop(*args):
        with out.open('a') as f: f.write('C1|1|END|110\\n')
        sys.exit(0)
    # Match FreeBSD dtrace: retain SIG_IGN inherited from background sh.
    assert signal.getsignal(signal.SIGINT) == signal.SIG_IGN
    signal.signal(signal.SIGTERM, stop)
    out.write_text('C1|1|BEGIN|10\\n')
    while True: time.sleep(.01)
if name == 'timeout':
    if mode == 'term': os.kill(os.getppid(), signal.SIGTERM); time.sleep(.02)
    sys.exit(124 if mode == 'timeout' else 7 if mode == 'empty' else 0)
''')
            stub.chmod(0o755)
            for tool in ('sysctl','sha256','kldload','dtrace','timeout'):
                (directory/tool).symlink_to(stub)
            for mode in ('success', 'empty', 'timeout', 'setup-fail', 'term', 'restore-fail'):
                with self.subTest(mode=mode):
                    a['image'] = 'xlate_lk_empty_timing' if mode == 'empty' else 'xlate_c1_static_integer_warm'
                    log = directory/'sysctl.log'
                    log.write_text('')
                    script = c1.command(p, a).replace('/root/orbis', str(directory)).replace(
                        '/tmp/c1-h.', str(directory/'guest.'))
                    # Independently prove cleanup guards work even with -e
                    # re-enabled, including kill failure and signalled wait.
                    if mode in ('term', 'restore-fail'):
                        script = script.replace('c1_cleanup() {', '''c1_cleanup() {
    set -e
    kill() { command kill "$@"; return 1; }''')
                    # Hash shim covers all frozen inputs equally, so this tests
                    # cleanup paths after the independent hash parser tests.
                    for digest in ('2'*64, '4'*64, '5'*64, '6'*64):
                        script = script.replace(digest, '1'*64)
                    env = dict(os.environ, PATH=str(directory)+os.pathsep+os.environ['PATH'],
                               C1_TEST_MODE=mode, C1_TEST_LOG=str(log))
                    proc = subprocess.run(['/bin/sh', '-e', '-c', script], env=env, capture_output=True,
                                          text=True, timeout=10)
                    self.assertIn('C1-CLEANUP ' + ('1' if mode == 'restore-fail' else '0'), proc.stdout, proc.stderr)
                    if mode in ('empty', 'timeout'):
                        self.assertIn('C1-RUN-RC ' + ('7' if mode == 'empty' else '124'), proc.stdout)
                        self.assertIn('C1-RESULT ', proc.stdout)
                    for knob in ('debug.sce_xlate.exec_manifest', 'debug.sce_xlate.match', 'debug.sce_xlate.translator',
                                 'debug.sce_xlate.start_flags', 'kern.coredump'):
                        self.assertIn(knob+'=saved-'+knob, log.read_text())
                    self.assertFalse(list(directory.glob('guest.*')))


if __name__ == '__main__':
    unittest.main()
