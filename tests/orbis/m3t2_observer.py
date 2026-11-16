"""M3t-2 private evidence v2. Saved M3t-1 captures keep their old grammar.

The decoder never orders CPUs by timestamp and never makes a witness from a
stdout marker. Failures return sanitized field names; full bytes stay private.
"""
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
import re
import shlex
import struct
import math
from typing import NamedTuple

import m3t2_fixtures as fixtures

IMAGES = tuple(n for n in fixtures.IMAGES) + tuple(n + '_public' for n in fixtures.IMAGES)
AUTOMATIC_IMAGES = tuple(n for n in IMAGES if 'races' not in n) + ('thread_suspend',)
TIERS = fixtures.ALL_TIERS

CORE_TIERS = fixtures.CORE_TIERS
SIMPLIFY_GAP = 'Simplify (2026-11-08): tier outside required native/interpreter/block core; strict execution validation deferred'
DEPENDENCY = 'NOT EXERCISED: Simplify (2026-11-08) accepts full original-suite acceptance as a gap; original fork/exec/debugger lifecycle coverage is incomplete'
FULL_SUITE_ANNOUNCEMENT = 'M3T2 full-suite BLOCKED M3t-3 guest fork exec debugger lifecycle'
# Exact informational notices seen in the first run, not a general stderr
# allowlist. Retain them in private captures; drops/errors remain fatal.
DTRACE_NOTICES = {'dtrace: buffer size lowered to 2m',
                  'dtrace: aggregation size lowered to 2m'}

# Fixed field sets reject extensions silently misread as v2 evidence.
SCHEMA = {
    'admit': 'req owner target oe epoch prior cell',
    'entry': 'epoch held release blob', 'leave': 'epoch entry ready',
    'ready': 'req target epoch source cause boundary blob',
    'checkpoint': 'req epoch boundary cause',
    'checkpoint-return': 'req epoch rc checkpoint release',
    'copy': 'req owner target rc ready blob', 'cancel': 'req target rc cause ready checkpoint',
    'notify': 'epoch req token cause host', 'host': 'token reason epoch',
    'host-return': 'token rc host', 'engine': 'flags fault after held release blob',
    'boundary': 'after blob', 'completion-boundary': 'entry blob',
    'handler': 'sequence held', 'import': 'commit blob',
    'sigcommit': 'mode held blob', 'sigreturn': 'rc', 'native-resume': 'commit blob',
    'call': 'op target req', 'result': 'op target rc req ready', 'exec': '',
    'stop': 'code detail',
    'fault-path': 'descriptor hostpc entrypc rip site width',
    'policy': 'precise',
    'interruption': 'req epoch token host after deferred kinds count',
    'interrupted-path': 'req epoch token host after descriptor hostpc entrypc rip site width chain unit',
    'compiled-unit': 'entrypc hostpc size',
    # Independent guard rendezvous remains a separate controlled-driver proof.
    'guard-enter': 'req epoch section generation cause',
    'guard-release': 'req epoch section generation enter',
    # Actual interrupted block PC, emitted only after its owning async return.
    'executed': 'req epoch tier site token host',
}
REFS = {'prior', 'cause', 'boundary', 'host', 'after', 'ready', 'checkpoint', 'entry', 'release', 'enter', 'commit'}
TEXT = {'tier', 'section'}
BLOB_SIZES = {'entry': 1280, 'ready': 1280, 'copy': 1280,
              'engine': 1024, 'boundary': 1024, 'completion-boundary': 1024, 'import': 1024,
              'sigcommit': 1280, 'native-resume': 1280}


class EvidenceError(ValueError):
    pass


class CoreResult(NamedTuple):
    """True validates the core; None names a gap. Original acceptance is separate."""
    core_success: bool | None
    detail: str

    @property
    def status(self):
        return ('NOT EXERCISED' if self.core_success is None else
                'PASS' if self.core_success else 'FAIL')


def need(ok, reason):
    if not ok:
        raise EvidenceError(reason)


def stop_reason(code, detail):
    # EXIT detail may otherwise be an address. Only named protocol codes and
    # architectural exception vectors may reach the public verdict.
    protocol = {0x52300001: 'bad return', 0x52300002: 'bad context',
                0x52300003: 'bad event order', 0x52300004: 'delivery failed',
                0x52300005: 'checkpoint failed', 0x52300006: 'page error unavailable',
                0x52300007: 'bad guest map', 0x52300008: 'guest map N2'}
    if code == 4 and detail in protocol:
        return 'runtime protocol stop: ' + protocol[detail]
    if code == 4 and 0 <= detail < 32:
        return f'runtime exception vector {detail}'
    return 'runtime stop (private detail)'


@dataclass
class Event:
    tid: int
    seq: int
    time: int
    kind: str
    data: dict

    @property
    def id(self):
        return self.tid * 2**32 + self.seq


class Capture:
    def __init__(self, text):
        lines = text.splitlines()
        need(len(lines) >= 5, 'partial capture')
        header = lines.pop(0).split()
        need(len(header) == 13 and header[:2] == ['M3T2-CAPTURE', '2'], 'capture header/version')
        (_, _, self.run, self.exec, self.image, self.tier, pid, self.kernel_hash,
         self.module_hash, self.runtime_hash, self.image_hash, self.clock, self.observer) = header
        need(re.fullmatch(r'[A-Za-z0-9-]+', self.run) and self.exec == '1', 'run/exec identity')
        need(self.image in (*IMAGES, 'thread_suspend') and self.tier in TIERS, 'image/tier identity')
        need(all(re.fullmatch('[0-9a-f]{64}', h) for h in
                 (self.kernel_hash, self.module_hash, self.runtime_hash, self.image_hash)), 'artifact hashes')
        need(self.clock == 'dtrace-monotonic-ns' and self.observer == 'm3t2-v2', 'clock/observer identity')
        self.pid = int(pid)
        need(self.pid > 0, 'process identity')
        trailer = lines.pop().split()
        need(len(trailer) == 4 and trailer[0] == 'M3T2-END' and
             all(re.fullmatch(r'[0-9]+', v) for v in trailer[1:]), 'partial capture/status trailer')
        statuses = dict(zip(('guest', 'cleanup', 'tracer'), map(int, trailer[1:])))
        resources = [line.split() for line in lines if line.startswith('M3T2-RESOURCES')]
        need(len(resources) <= 1, 'duplicate resource measurements')
        self.resources = None
        if resources:
            fields = resources[0]
            need(len(fields) == 8 and fields[:2] == ['M3T2-RESOURCES', '1'] and
                 all(re.fullmatch('[0-9]+', v) for v in fields[2:]), 'malformed resource measurements')
            values = list(map(int, fields[2:]))
            need(values[0] > 0 and values[4] > 0 and values[5] in (0, 1), 'invalid resource measurements')
            self.resources = dict(zip(('samples', 'guest_rss_kib', 'tracer_rss_kib',
                                       'free_min_pages', 'page_bytes', 'forced_stop'), values))
            lines = [line for line in lines if not line.startswith('M3T2-RESOURCES')]
        failures = [f'{name} status {value}' for name, value in statuses.items() if value]
        if self.resources and self.resources['forced_stop']:
            failures.append('tracer flush watchdog fired')
        for line in lines:
            if ' stop ' not in line:
                continue
            f = line.split()
            if (len(f) == 11 and f[:5] == ['m3t2', '2', self.run, self.exec, pid]
                    and f[8] == 'stop' and re.fullmatch(r'code=[0-9]+', f[9])
                    and re.fullmatch(r'detail=[0-9]+', f[10])):
                failures.append(stop_reason(int(f[9][5:]), int(f[10][7:])))
        diagnostics = [line for line in lines if line.startswith('dtrace:') and line not in DTRACE_NOTICES]
        if diagnostics:
            failures.append('DTrace drops/errors')
        need(not failures, '; '.join(failures))
        # FreeBSD printa also emits empty aggregation separators, which can
        # interleave with the last CPU buffer's rows. Count/ordinal checks
        # still detect missing evidence; no nonempty diagnostic is discarded.
        lines = [line for line in lines if line and line not in DTRACE_NOTICES]
        need(len(lines) >= 3, 'partial capture')
        output = lines.pop().split()
        need(len(output) == 2 and output[0] == 'M3T2-STDOUT', 'missing fixture output')
        need(re.fullmatch(r'(?:[0-9a-f]{2})*', output[1]) is not None, 'fixture output encoding')
        self.stdout = bytes.fromhex(output[1]).decode('ascii', errors='strict')
        count = lines.pop().split()
        need(len(count) == 2 and count[0] == 'M3T2-COUNT', 'missing trace seal')
        self.aggregates, self.modes, self.aggregate_total = {}, {}, None
        self.symbols = {}
        symbol_lines = [line for line in lines if line.startswith('M3T2-SYMBOL')]
        for line in symbol_lines:
            f = line.split()
            need(len(f) == 4 and f[0] == 'M3T2-SYMBOL' and f[1] == self.image and
                 f[2] not in self.symbols and re.fullmatch(r'sf_[a-z_]+', f[2]), 'authored symbol identity')
            pc = int(f[3], 0) + (0x400000 if self.image.endswith('_public') else 0)
            need(0 < pc < 0x200000000000, 'authored symbol address')
            self.symbols[f[2]] = pc
        lines = [line for line in lines if not line.startswith('M3T2-SYMBOL')]
        records = []
        for line in lines:
            if line.startswith('M3T2-AGG'):
                f = line.split()
                need(self.image == 'thread_suspend' and len(f) == 6 and f[:2] == ['M3T2-AGG', '1']
                     and all(re.fullmatch('[0-9]+', f[i]) for i in (2, 4, 5)), 'aggregation grammar')
                key = (int(f[2]), f[3], int(f[4]))
                need(key not in self.aggregates and int(f[5]) > 0, 'duplicate/empty aggregation')
                self.aggregates[key] = int(f[5])
            elif line.startswith('M3T2-TOTAL'):
                f = line.split()
                need(self.image == 'thread_suspend' and len(f) == 3 and f[:2] == ['M3T2-TOTAL', '1']
                     and re.fullmatch('[0-9]+', f[2]) and self.aggregate_total is None,
                     'aggregation seal grammar/duplicate')
                self.aggregate_total = int(f[2])
            elif line.startswith('M3T2-MODE'):
                f = line.split()
                need(self.image == 'thread_suspend' and len(f) == 4 and f[:2] == ['M3T2-MODE', '1']
                     and f[2] in ('0', '1') and f[3] == '1' and int(f[2]) not in self.modes,
                     'observation mode transition')
                self.modes[int(f[2])] = int(f[3])
            else:
                records.append(line)
        lines = records
        self.events = {}
        by_thread = defaultdict(list)
        for line in lines:
            f = line.split()
            need(len(f) >= 9 and f[:2] == ['m3t2', '2'], 'trace loss/diagnostic/unknown grammar')
            need(f[2:5] == [self.run, self.exec, pid], 'foreign run/exec/process')
            tid, seq, time = map(int, f[5:8])
            kind = f[8]
            need(tid > 0 and 0 < seq < 2**32 and time > 0 and kind in SCHEMA, 'event identity/kind')
            fields = [p.split('=', 1) for p in f[9:]]
            need(all(len(p) == 2 for p in fields), 'record fields')
            data = dict(fields)
            need(len(data) == len(fields) and set(data) == set(SCHEMA[kind].split()), 'record shape')
            for k, v in data.items():
                if k == 'blob':
                    need(re.fullmatch('[0-9a-f]{' + str(2 * BLOB_SIZES[kind]) + '}', v), 'partial state')
                    data[k] = bytes.fromhex(v)
                elif k in TEXT:
                    need(re.fullmatch('[a-z][a-z0-9-]*', v), 'witness identity')
                else:
                    data[k] = int(v, 0)
                    need((-2 if kind == 'sigreturn' and k == 'rc' else 0) <= data[k] < 2**64,
                         'negative/overflow evidence')
            event = Event(tid, seq, time, kind, data)
            need(event.id not in self.events, 'event replay')
            self.events[event.id] = event
            by_thread[tid].append(event)
        need(len(self.events) == int(count[1]) and self.events, 'trace seal/count loss')
        self.parents = {}
        for events in by_thread.values():
            events.sort(key=lambda e: e.seq)
            need([e.seq for e in events] == list(range(1, len(events)+1)), 'thread ordinal loss')
            for i, event in enumerate(events):
                parents = {v for k, v in event.data.items() if k in REFS and v}
                need(parents <= self.events.keys(), 'missing causal endpoint')
                if i:
                    parents.add(events[i-1].id)
                    need(events[i-1].time <= event.time, 'thread clock/order corruption')
                self.parents[event.id] = parents
        # Explicit causal references and per-thread program order must form a
        # DAG. Cross-CPU timestamps never contribute an edge.
        children, indegree = defaultdict(list), {}
        for id_, parents in self.parents.items():
            indegree[id_] = len(parents)
            for p in parents:
                children[p].append(id_)
        ready = [id_ for id_, n in indegree.items() if not n]
        self.order = []
        while ready:
            id_ = ready.pop()
            self.order.append(self.events[id_])
            for child in children[id_]:
                indegree[child] -= 1
                if not indegree[child]:
                    ready.append(child)
        need(len(self.order) == len(self.events), 'causal order cycle')
        self.frontier, self.requests, self.releases = {}, defaultdict(list), defaultdict(list)
        for event in self.order:
            frontier = {}
            for parent in self.parents[event.id]:
                for tid, seq in self.frontier[parent].items():
                    frontier[tid] = max(frontier.get(tid, 0), seq)
            frontier[event.tid] = event.seq
            self.frontier[event.id] = frontier
            if 'req' in event.data:
                self.requests[event.data['req']].append(event)
            if event.data.get('release'):
                self.releases[event.data['release']].append(event)

    def ref(self, event, field, kind):
        other = self.events.get(event.data[field])
        need(other is not None and other.kind in ((kind,) if isinstance(kind, str) else kind),
             'wrong causal ' + field)
        return other

    def before(self, a, b):
        return self.frontier[b.id].get(a.tid, 0) >= a.seq


UC = dict(zip(('rdi', 'rsi', 'rdx', 'rcx', 'r8', 'r9', 'rax', 'rbx', 'rbp',
               'r10', 'r11', 'r12', 'r13', 'r14', 'r15'), range(72, 192, 8)))
UC.update(rsp=248, rip=224, rflags=240, cs=232, ss=256, fs=196, gs=198, es=212, ds=214)


def check_snapshot(snapshot, xi=None, native=False):
    need(len(snapshot) == 1280, 'snapshot size')
    q = lambda off: struct.unpack_from('<Q', snapshot, off)[0]
    need(snapshot[16:64] == bytes(48) and snapshot[800:] == bytes(480), 'opaque snapshot bytes')
    need(q(264) == 0x480 and q(272) == 0x10002 and
         q(280) in ((0x20001, 0x20002) if native else (0x20002,)), 'FP representation')
    if xi is None:
        return
    need(len(xi) == 1024 and struct.unpack_from('<II', xi) == (1024, 1), 'actual CpuState FP envelope')
    fields = {name: (8 + 8*i, 8) for i, name in enumerate(fixtures.GPRS)}
    fields.update(rip=(136, 8), rflags=(144, 8),
                  **{name: (984 + 2*i, 2) for i, name in enumerate(('cs', 'ss', 'ds', 'es', 'fs', 'gs'))})
    for name, (off, size) in fields.items():
        need(int.from_bytes(snapshot[UC[name]:UC[name]+(2 if name in {'fs','gs','es','ds'} else 8)], 'little') ==
             int.from_bytes(xi[off:off+size], 'little'), 'CpuState/snapshot ' + name)
    need(snapshot[288:800] == xi[192:704], 'CpuState/snapshot FP payload')


def validate(c):
    """Validate all requests, including canceled ones; return accepted samples.

    Individual obligations still need native calibration, fixture predicates,
    controlled-race stimuli, and upstream witnesses in the matrix verdict.
    """
    requests, tokens, calls, entries = {}, {}, {}, {}
    checkpoints, retrying, copyouts, normal_releases = {}, set(), {}, set()
    retries, completed_entries = {}, set()
    seen_tokens = set()
    imported_commits = set()
    commit_entries, imported_entries = {}, set()
    returning_commits = {}
    samples = []
    last_returns, last_leaves, last_engines = {}, {}, {}
    c.checkpoint_returns, c.boundary_leaves, c.boundary_engines, c.ready_returns = {}, {}, {}, {}
    native = c.tier == 'native'
    pending_paths, pending_interruptions, pending_execution = {}, {}, {}
    c.engine_execution, c.compiled_units = {}, []
    interruption_tokens = set()
    c.engine_interruptions, c.compile_cells = {}, set()
    pending_policy = set()
    from execution_paths import region_entry
    c.operations = {}
    need(sum(e.kind == 'exec' for e in c.order) == (1 if native else 0), 'missing/replaced launch exec')
    need(c.image == 'thread_suspend' or c.symbols, 'missing authored symbols')
    for e in c.order:
        d, kind = e.data, e.kind
        if kind == 'exec':
            need(native and sum(x.kind == 'exec' for x in c.order) == 1, 'unexpected exec/lifetime replacement')
        elif kind == 'stop':
            need(False, stop_reason(d['code'], d['detail']))
        elif kind == 'admit':
            need(d['req'] > 0 and d['req'] not in requests and e.tid == d['owner'] and
                 d['owner'] != d['target'], 'request replay/owner/target')
            need(native or (d['oe'] > 0 and d['epoch'] > 0), 'registration generation')
            if not native:
                owner_entry = entries.get(e.tid)
                need(owner_entry is not None and owner_entry.data['epoch'] == d['oe'] and
                     struct.unpack_from('<Q', owner_entry.data['blob'], 120)[0] == 632,
                     'request owner registration/original632 entry')
            if d['prior']:
                prior = c.ref(e, 'prior', 'host-return')
                host = c.ref(prior, 'host', 'host')
                need(prior.tid == d['target'] and host.data['epoch'] == d['epoch'],
                     'prior return target/registration epoch')
            need(d['cell'] in fixtures.ORIGINAL_CASE_IDS.values() if c.image == 'thread_suspend' else
                 d['cell'] in (0, *(fixtures.CELL_IDS[n] for n in fixtures.IMAGE_CELLS[c.image.removesuffix('_public')])),
                 'request sample case')
            requests[d['req']] = dict(admit=e, copies=[], gets=0, ready=None, cancel=None, result=None)
        elif kind == 'compiled-unit':
            need(not native and all(d[k] > 0 for k in ('entrypc','hostpc','size')) and
                 d['size'] < 2**32 and d['hostpc'] + d['size'] <= 2**64, 'invalid compiled unit')
            c.compiled_units.append((d['entrypc'], d['hostpc'], d['size']))
        elif kind == 'interrupted-path':
            need(not native and e.tid not in pending_execution, 'duplicate/native interruption path')
            pending_execution[e.tid] = e
        elif kind == 'interruption':
            from interruption import valid
            need(not native and valid(d['deferred'], d['kinds'], d['count']),
                 'malformed interruption evidence')
            host = c.ref(e, 'host', 'host')
            returned = c.ref(e, 'after', 'host-return')
            need(e.tid not in pending_interruptions and d['token'] not in interruption_tokens,
                 'interruption replay/unconsumed engine witness')
            need(host.tid == returned.tid == e.tid and host.data['reason'] == 2 and
                 host.data['token'] == returned.data['token'] == d['token'] and
                 host.data['epoch'] == d['epoch'] and returned.data['host'] == host.id and
                 last_returns.get(e.tid) == returned and c.before(returned, e),
                 'interruption owner/epoch/async return/token')
            need(any(x.kind == 'notify' and x.tid == e.tid and x.data['token'] == d['token']
                     and c.before(x, returned) for x in c.requests[d['req']]),
                 'interruption missing authored request notification')
            if e.tid in pending_execution:
                path = pending_execution[e.tid]
                need(all(path.data[k] == d[k] for k in ('req','epoch','token','host','after')) and
                     c.before(path, e), 'interruption path owner/return mismatch')
            interruption_tokens.add(d['token'])
            pending_interruptions[e.tid] = e
        elif kind == 'policy':
            need(not native and d['precise'] == 1 and e.tid not in pending_policy, 'precise split-store policy absent/disabled/duplicate')
            pending_policy.add(e.tid)
        elif kind == 'fault-path':
            need(not native and e.tid not in pending_paths, 'duplicate/native fault path')
            pending_paths[e.tid] = e
        elif kind in {'entry', 'engine', 'handler'}:
            need(e.tid not in checkpoints and e.tid not in retrying,
                 'target execution before successful checkpoint return')
            need(not d['held'], 'guest execution/handler/wait replay while held')
            if kind == 'engine':
                need(e.tid in pending_policy, 'missing precise split-store getter witness')
                pending_policy.remove(e.tid)
            if kind == 'engine' and e.tid in pending_paths:
                from fault_paths import validate_path
                path = pending_paths.pop(e.tid).data
                need(d['fault'] != 0 and validate_path(*(path[k] for k in
                     ('descriptor', 'hostpc', 'entrypc', 'rip', 'site', 'width')), c.tier,
                     expected_entry=region_entry(c.compiled_units, path['hostpc'])),
                     'fault metadata path/tier mismatch')
                need(struct.unpack_from('<Q', d['blob'], 136)[0] == path['rip'],
                     'fault path differs from engine RIP')
            if kind == 'engine':
                if e.tid in pending_interruptions:
                    interruption = pending_interruptions.pop(e.tid)
                    need(d['fault'] == 0 and d['after'] == interruption.data['after'],
                         'interruption differs from normal engine return')
                    c.engine_interruptions[e.id] = interruption
                    if e.tid in pending_execution:
                        path = pending_execution.pop(e.tid)
                        need(struct.unpack_from('<Q', d['blob'], 136)[0] == path.data['rip'],
                             'interruption path differs from engine RIP')
                        c.engine_execution[e.id] = path
                last_engines[e.tid] = e
            if kind == 'entry':
                need(e.tid not in entries, 'wait entry replay')
                entries[e.tid] = e
                check_snapshot(d['blob'], native=native)
            if d.get('release'):
                cancel = c.ref(e, 'release', 'cancel')
                need(cancel.data['target'] == e.tid, 'continuation target')
        elif kind == 'leave':
            entry = c.ref(e, 'entry', 'entry')
            need(entries.pop(e.tid, None) == entry and d['epoch'] == entry.data['epoch'], 'completion entry/epoch')
            if d['ready']:
                ready = c.ref(e, 'ready', 'ready')
                need(ready.data['target'] == e.tid and ready.data['epoch'] == d['epoch'] and
                     ready.data['boundary'] == entry.id and ready.data['source'] == (3 if native else 1),
                     'completion readiness entry/epoch')
            last_leaves[e.tid] = e
        elif kind == 'host':
            need(d['token'] > 0 and d['epoch'] > 0 and d['token'] not in seen_tokens and d['reason'] in (1, 2), 'host token replay')
            seen_tokens.add(d['token'])
            tokens[d['token']] = e
        elif kind == 'sigcommit':
            entry = entries.get(e.tid)
            need((not d['held'] or (entry is not None and
                 struct.unpack_from('<Q', entry.data['blob'], 120)[0] == 417)) and
                 d['mode'] == (0 if native else 1), '417 committed while held/wrong mode')
            need(e.tid not in returning_commits, '417 commit replay')
            if not native:
                need(entry is not None and struct.unpack_from('<Q', entry.data['blob'], 120)[0] == 417,
                     '417 commit without corresponding entry')
                commit_entries[e.id] = entry.id
            returning_commits[e.tid] = e
        elif kind == 'sigreturn':
            if d['rc'] == (-2 if native else 0):
                need(returning_commits.pop(e.tid, None) is not None, '417 success without commit')
            else:
                need(d['rc'] in (14, 22) and e.tid not in returning_commits, 'rejected417 committed context')
        elif kind in {'import', 'native-resume'}:
            if not native:
                need(e.tid not in checkpoints and e.tid not in retrying,
                     '417 import before successful checkpoint return')
            commit = c.ref(e, 'commit', 'sigcommit')
            need(commit.tid == e.tid and commit.id not in imported_commits, '417 import owner/replay')
            need((kind == 'native-resume') == native, '417 import mode')
            if not native:
                # A successful gate for another call cannot authorize this
                # committed context. Consume only its own completed entry.
                entry_id = commit_entries[commit.id]
                need(entry_id in completed_entries and entry_id not in imported_entries,
                     '417 import without corresponding successful completion/replayed entry')
                imported_entries.add(entry_id)
            imported_commits.add(commit.id)
            before, after = commit.data['blob'], d['blob']
            for name, off in UC.items():
                size = 2 if name in {'fs', 'gs', 'es', 'ds'} else 8
                if native:
                    observed = after[off:off+size]
                else:
                    xi_off = (8+8*fixtures.GPRS.index(name) if name in fixtures.GPRS else
                              {'rip':136, 'rflags':144, 'cs':984, 'ss':986, 'ds':988, 'es':990, 'fs':992, 'gs':994}[name])
                    observed = after[xi_off:xi_off+(2 if name in {'cs','ss','ds','es','fs','gs'} else 8)]
                need(int.from_bytes(before[off:off+size], 'little') == int.from_bytes(observed, 'little'),
                     '417 actual import ' + name)
            need(before[320:832] == after[320:832] if native else before[320:832] == after[192:704],
                 '417 actual import FP')
        elif kind == 'host-return':
            host = c.ref(e, 'host', 'host')
            need(tokens.pop(d['token'], None) == host and host.tid == e.tid and d['rc'] == 0,
                 'missing/unsuccessful owned host return')
            last_returns[e.tid] = e
        elif kind in {'boundary', 'completion-boundary'}:
            # REPORT17 is synchronous immediately before each typed CHECKPOINT
            # attempt, including the common no-request path. Kernel enter
            # probes inside its wait loop may repeat within this transaction.
            need(e.tid not in checkpoints, 'checkpoint transaction overlap/missing return')
            need(not any(x.tid == e.tid for x in tokens.values()),
                 'publication with active host token')
            previous = retries.get(e.tid)
            need(previous is None or previous.kind == kind, 'checkpoint retry kind changed')
            if kind == 'completion-boundary':
                entry = c.ref(e, 'entry', 'entry')
                leave = last_leaves.get(e.tid)
                need(not native and leave is not None and leave.data['entry'] == entry.id and
                     entry.tid == e.tid and entry.id not in completed_entries and
                     e.tid not in entries, 'completion boundary without returning call/replayed completion')
                blob = d['blob']
                need(struct.unpack_from('<II', blob) == (1024, 1) and
                     struct.unpack_from('<I', blob, 168)[0] in (4, 12) and
                     struct.unpack_from('<I', blob, 996)[0] in (1, 3) and
                     struct.unpack_from('<I', blob, 980)[0] & ~3 == 0 and
                     struct.unpack_from('<Q', blob, 1008)[0] & ~7 == 0 and
                     blob[172:176] == bytes(4) and blob[1016:] == bytes(8),
                     'completion checkpoint mailbox envelope')
                need(previous is None or previous.data == d, 'completion checkpoint retry mailbox changed')
            checkpoints[e.tid] = dict(boundary=e, accepted=[])
            c.boundary_leaves[e.id] = last_leaves.get(e.tid)
            c.boundary_engines[e.id] = last_engines.get(e.tid)
        elif kind == 'call':
            need(e.tid not in calls and d['op'] in (632, 633, 634), 'operation overlap')
            calls[e.tid] = e
        elif kind == 'result':
            call = calls.pop(e.tid, None)
            need(call is not None and all(call.data[k] == d[k] for k in ('op', 'target')), 'operation result owner/target')
            c.operations[e.id] = call
            if d['op'] == 632 and d['rc'] == 0:
                r = requests.get(d['req'])
                need(r is not None and r['ready'] is not None and r['cancel'] is None,
                     '632 success before readiness/released generation')
                need(r['admit'].tid == e.tid and r['admit'].data['target'] == d['target'], '632 result owner')
                need(c.before(r['ready'], e), '632 result missing readiness edge')
                r['result'] = e
            elif d['op'] == 634:
                copied = copyouts.pop(call.id, None)
                if d['rc'] in (0, 14):
                    need(copied is not None and all(copied.data[k] == d[k] for k in ('req', 'target', 'rc', 'ready')),
                         '634 result caller/request/copyout')
                    r = requests.get(d['req'])
                    need(r is not None and r['admit'].data['target'] == d['target'], '634 result request/target')
                    if d['rc'] == 0:
                        r['gets'] += 1
                else:
                    need(copied is None, '634 failed result after copyout')
            elif d['op'] == 633 and d['rc'] == 0:
                r = requests.get(d['req'])
                need(r is not None and r['cancel'] is not None and
                     r['admit'].data['target'] == d['target'] and call.data['req'] == d['req'] and
                     r['cancel'].data['rc'] == 85 and  # FreeBSD ECANCELED, also used by owner exit
                     c.before(call, r['cancel']) and c.before(r['cancel'], e),
                     '633 result missing matching normal release')
                normal_releases.add(r['cancel'].id)
        elif kind == 'checkpoint-return':
            transaction = checkpoints.pop(e.tid, None)
            need(transaction is not None, 'checkpoint return without transaction/replayed return')
            accepted = transaction['accepted']
            # With no active request K emits no checkpoint-enter. Its return
            # must reference this attempt's REPORT17 boundary, never a stale
            # checkpoint from a previous request. Accepted enter probes bind
            # request/epoch and all close at this same invocation's return.
            boundary = transaction['boundary']
            checkpoint = c.ref(e, 'checkpoint', 'checkpoint' if accepted else boundary.kind)
            need(checkpoint == (accepted[-1] if accepted else transaction['boundary']) and
                 checkpoint.tid == e.tid and d['epoch'] > 0 and
                 (all(x.data['epoch'] == d['epoch'] for x in accepted)) and
                 (checkpoint.data['req'] == d['req'] if accepted else d['req'] == 0),
                 'checkpoint return owner/generation/epoch')
            if boundary.kind == 'completion-boundary':
                entry = c.ref(boundary, 'entry', 'entry')
                need(d['epoch'] == entry.data['epoch'], 'completion checkpoint return epoch')
            need(d['rc'] in (0, 4), 'checkpoint protocol error')
            if d['release']:
                need(c.ref(e, 'release', 'cancel').data['target'] == e.tid, 'checkpoint return release target')
            if d['req']:
                r = requests.get(d['req'])
                need(r is not None and (d['rc'] == 4 or
                     (r['cancel'] is not None and c.ref(e, 'release', 'cancel') == r['cancel'])),
                     'checkpoint success before release')
            if d['rc'] == 4:
                retrying.add(e.tid)
                retries[e.tid] = boundary
            else:
                retrying.discard(e.tid)
                retries.pop(e.tid, None)
                if boundary.kind == 'completion-boundary':
                    completed_entries.add(boundary.data['entry'])
        if 'req' not in d or kind in {'admit', 'call', 'result', 'checkpoint-return'}:
            continue
        if kind == 'checkpoint':
            transaction = checkpoints.get(e.tid)
            b = c.ref(e, 'boundary', ('boundary', 'completion-boundary'))
            need(transaction is not None and transaction['boundary'] == b and e.tid == b.tid,
                 'checkpoint transaction owner/boundary')
            if b.kind == 'boundary':
                need(struct.unpack_from('<I', b.data['blob'], 996)[0] == 3, 'checkpoint host snapshot/state kind')
            else:
                need(d['epoch'] == c.ref(b, 'entry', 'entry').data['epoch'],
                     'completion checkpoint epoch')
            transaction['accepted'].append(e)
            if d['req'] == 0:
                need(d['cause'] == 0 and d['epoch'] > 0, 'idle checkpoint generation/epoch')
                continue
        r = requests.get(d['req'])
        need(r is not None and r['cancel'] is None, 'stale/replaced request generation')
        a = r['admit']
        need(c.before(a, e), 'missing admission causality')
        if 'cause' in d:
            need(c.ref(e, 'cause', 'admit') == a, 'wrong causal request generation')
        if 'epoch' in d:
            need(d['epoch'] == a.data['epoch'], 'wrong request registration/epoch')
        if 'target' in d:
            need(d['target'] == a.data['target'], 'wrong request target')
        if kind in {'checkpoint', 'notify', 'guard-enter', 'guard-release', 'executed', 'interruption', 'interrupted-path'}:
            need(e.tid == a.data['target'], 'wrong target witness owner')
        if kind == 'notify':
            host = c.ref(e, 'host', 'host')
            need(e.tid == a.data['target'] and d['token'] == host.data['token'] and
                 host.tid == e.tid and host.data['epoch'] == d['epoch'] and c.before(host, e),
                 'notify owner/token/causality')
        elif kind == 'checkpoint':
            b = c.ref(e, 'boundary', ('boundary', 'completion-boundary'))
            need(e.tid == a.data['target'] == b.tid, 'checkpoint owner')
            # REPORT17 precedes the host call. A real notification and CTL5
            # may run between publication and K accepting this checkpoint.
            need(not any(x.tid == e.tid for x in tokens.values()),
                 'checkpoint with active host token')
            c.checkpoint_returns[e.id] = last_returns.get(e.tid)
        elif kind == 'ready':
            need(r['ready'] is None, 'snapshot readiness replay')
            check_snapshot(d['blob'], native=native)
            if not native:
                if d['source'] == 1:
                    entry = c.ref(e, 'boundary', 'entry')
                    need(entry == entries.get(a.data['target']) and entry.data['epoch'] == d['epoch'] and
                         entry.data['blob'] == d['blob'], 'inactive/stale entry snapshot')
                else:
                    need(d['source'] == 2, 'native host snapshot substitution')
                    checkpoint = c.ref(e, 'boundary', 'checkpoint')
                    need(checkpoint.data['req'] == d['req'], 'checkpoint generation')
                    b = c.ref(checkpoint, 'boundary', ('boundary', 'completion-boundary'))
                    check_snapshot(d['blob'], b.data['blob'])
                    if b.kind == 'completion-boundary':
                        # A returned mailbox can establish readiness, but never
                        # supplies an engine/interruption execution witness.
                        notify = [x for x in c.requests[d['req']] if x.kind == 'notify']
                        returned = c.checkpoint_returns[checkpoint.id]
                        if notify:
                            need(len(notify) == 1 and returned is not None and
                                 returned.data['token'] == notify[0].data['token'] and
                                 c.before(notify[0], returned) and c.before(returned, checkpoint),
                                 'missing normal completion/notification/return chain')
                        elif returned is not None:
                            need(c.before(returned, a) and
                                 c.ref(returned, 'host', 'host').data['epoch'] == d['epoch'],
                                 'unbound notification/return')
                        r['ready'] = e
                        continue
                    engine = c.ref(b, 'after', 'engine')
                    need(engine == c.boundary_engines[b.id] and
                         engine.tid == b.tid == a.data['target'] and c.before(engine, b),
                         'missing normal engine/checkpoint chain')
                    notify = [x for x in c.requests[d['req']] if x.kind == 'notify']
                    if notify:
                        # A notification may interrupt the engine OR R's
                        # signal drain after an actual GUEST completion. R
                        # reaches CHECKPOINT directly in the latter case;
                        # never manufacture another engine exit for it.
                        returned = c.checkpoint_returns[checkpoint.id]
                        need(returned is not None, 'missing normal owned return before checkpoint')
                        need(len(notify) == 1 and notify[0].data['token'] == returned.data['token'] and
                             returned.tid == b.tid and c.before(notify[0], returned) and c.before(returned, checkpoint),
                             'missing normal engine/notification/return chain')
                        if c.before(returned, engine):
                            need(c.ref(engine, 'after', 'host-return') == returned,
                                 'missing normal engine/notification/return chain')
                            c.ready_returns[e.id] = (returned, True)
                        else:
                            # The ASYNC notification reached R after this engine
                            # returned: in its signal drain after a completed GUEST
                            # call, or at its boundary loop outside the engine. The
                            # frozen bytes are this engine's boundary export (checked
                            # above) and the notify/return/checkpoint chain is bound;
                            # no engine exit is manufactured. MEASURED outside-engine
                            # deliveries without a GUEST call (op-xe1.26.7.19):
                            # 20261109-105830 thread_suspend block req 0x3494, back to
                            # back after req 0x3493's release; 20261116-182737
                            # xlate_suspend_wait block req 0x100f, after an engine
                            # return without guest progress at the handler trampoline.
                            host = c.ref(returned, 'host', 'host')
                            need(host.data['reason'] == 2, 'runtime notification without ASYNC host entry')
                            need(c.before(engine, host) and c.before(engine, notify[0]),
                                 'runtime notification before the engine return it follows')
                            c.ready_returns[e.id] = (returned, False)
                    else:
                        # Admission can meet R already outside the engine.
                        # Q section5 also permits this guard-free checkpoint;
                        # no callback/hostreturn is manufactured for that path.
                        need(not any(x.tid == e.tid for x in tokens.values()),
                             'checkpoint with active host token')
                        returned = c.checkpoint_returns[checkpoint.id]
                        if returned is not None:
                            need(c.before(returned, a) and
                                 c.ref(returned, 'host', 'host').data['epoch'] == d['epoch'],
                                 'unbound notification/return')
                    need(c.tier != 'interpreter' or engine.data['flags'] & 0xc00 == 0xc00,
                         'missing actual interpreter execution')
            else:
                need(d['source'] == 3, 'native calibration source')
            r['ready'] = e
        elif kind == 'copy':
            ready = c.ref(e, 'ready', 'ready')
            call = calls.get(e.tid)
            need(r['ready'] == ready and e.tid == d['owner'] and call is not None and
                 call.data == dict(op=634, target=d['target'], req=d['req']) and call.id not in copyouts,
                 '634 before ready/wrong caller/operation')
            copyouts[call.id] = e
            need(d['blob'] == ready.data['blob'], 'changed frozen634 bytes')
            need(d['rc'] in (0, 14), '634 copy result')
            if d['rc'] == 0:
                r['copies'].append(e)
        elif kind == 'cancel':
            need(not d['ready'] or c.ref(e, 'ready', 'ready') == r['ready'], 'release readiness generation')
            r['cancel'] = e
        elif kind == 'guard-release':
            enter = c.ref(e, 'enter', 'guard-enter')
            need(e.tid == enter.tid and all(d[k] == enter.data[k] for k in ('req', 'epoch', 'section', 'generation')),
                 'guard owner/section/generation')
        elif kind == 'executed':
            host = c.ref(e, 'host', 'host')
            need(c.tier == 'block' and d['tier'] == c.tier and d['site'] > 0 and host.tid == e.tid and
                 host.data['reason'] == 2 and last_returns.get(e.tid) is not None and
                 last_returns[e.tid].data['host'] == host.id and
                 c.before(last_returns[e.tid], e) and d['token'] == host.data['token'], 'executed tier/site/host token')
    need(not pending_paths and not pending_policy and not pending_interruptions and not pending_execution,
         'fault path/policy/interruption without owning engine exit')
    need(not calls and not tokens and not copyouts, 'partial operation/host token capture')
    need(not checkpoints and not retrying, 'missing successful checkpoint return')
    need(not returning_commits, 'missing actual417 return')
    need(imported_commits == {e.id for e in c.order if e.kind == 'sigcommit'}, 'missing actual417 import')
    # The wait fixture's capture() suspends the target, checks the frozen PC and
    # registers, and releases an unmet precondition before it suspends again
    # (images/xlate_suspend_wait.c; README "Wait-fixture capture retries are
    # accepted stops"). Such a released retry froze the target wherever it ran,
    # e.g. in target() or at the handler trampoline. The authored unit/tier
    # binding below belongs to the stop the fixture selects for its cell, the
    # last one; a retry keeps every other per-request check. A retry is only a
    # request whose release precedes the next same-cell admission.
    # MEASURED (op-xe1.26.7.19): 20261116-191659 interpreter req 0x1001 froze at
    # 0x400a90 in target() and was released, req 0x1002 was selected at
    # sf_handler_loop; the verdict depended on how many retries a run needed.
    wait_retries = set()
    if c.image.removesuffix('_public') == 'xlate_suspend_wait':
        ordered = sorted(requests.values(), key=lambda r: r['admit'].id)
        for i, r in enumerate(ordered):
            cell = r['admit'].data['cell']
            later = next((s for s in ordered[i+1:] if s['admit'].data['cell'] == cell), None)
            if (later is not None and r['cancel'] is not None
                    and c.before(r['cancel'], later['admit'])):
                wait_retries.add(r['admit'].data['req'])
    for r in requests.values():
        need(r['cancel'] is not None, 'partial request capture/cleanup')
        if r['ready'] is None:
            need(r['cancel'].data['rc'] != 0, 'released request missing readiness')
            continue
        need(r['result'] is not None and len(r['copies']) == r['gets'], 'missing632/634 return or copyout')
        if c.image != 'thread_suspend':
            need(len(r['copies']) >= 2, 'missing actual repeated634')
        a, ready, release = r['admit'], r['ready'], r['cancel']
        if c.tier == 'compile-deferral' and ready.data['source'] == 2:
            from interruption import compile_deferred
            checkpoint = c.ref(ready, 'boundary', 'checkpoint')
            boundary = c.ref(checkpoint, 'boundary', ('boundary', 'completion-boundary'))
            engine = c.ref(boundary, 'after', 'engine') if boundary.kind == 'boundary' else None
            witness = c.engine_interruptions.get(engine.id) if engine else None
            if witness is not None and witness.data['req'] == a.data['req'] and compile_deferred(
                    *(witness.data[k] for k in ('deferred', 'kinds', 'count'))):
                need(engine.data['flags'] & 0x2400 == 0x2400 and c.before(witness, ready),
                     'compile deferral profile/readiness')
                c.compile_cells.add(a.data['cell'])
        if c.tier not in ('native', 'compile-deferral') and a.data['req'] not in wait_retries and (
                c.tier != 'interpreter' or (c.image != 'thread_suspend' and ready.data['source'] == 2)):
            path = None
            if ready.data['source'] == 2:
                checkpoint = c.ref(ready, 'boundary', 'checkpoint')
                boundary = c.ref(checkpoint, 'boundary', ('boundary', 'completion-boundary'))
                if boundary.kind == 'boundary':
                    engine = c.ref(boundary, 'after', 'engine')
                    path = c.engine_execution.get(engine.id)
            need(path is not None and path.data['req'] == a.data['req'],
                 'NOT EXERCISED: no owned interruption execution witness for suspend request')
            need(authored_execution(c, a.data['cell'], path.data, engine.data['blob'], ready.data['blob']),
                 'interruption differs from authored execution unit/tier')
        if release.id in normal_releases:
            progress = [e for e in c.releases[release.id] if e.tid == a.data['target'] and
                        e.kind in {'engine', 'entry'} and e.data['release'] == release.id]
            need(progress or native or c.image == 'thread_suspend', 'missing post633 continuation')
        # No actual guard can cross readiness, even when unrelated to the
        # compiler witness dependency. Guard generation is not request ID.
        guards = [e for e in c.requests[a.data['req']] if e.kind == 'guard-enter']
        for guard in guards:
            ends = [e for e in c.requests[a.data['req']] if e.kind == 'guard-release' and e.data['enter'] == guard.id]
            need(len(ends) == 1 and c.before(ends[0], ready), 'ready before guard release')
            need(any(e.kind == 'notify' and e.data['req'] == a.data['req'] and
                     c.before(guard, e) and c.before(e, ends[0]) for e in c.requests[a.data['req']]),
                 'no notification inside actual guard')
        intervals = ready.time - a.time, r['result'].time - a.time
        need(min(intervals) >= 0, 'causal monotonic clock inconsistency')
        samples.append(intervals)
    if c.tier == 'compile-deferral':
        expected = ({r['admit'].data['cell'] for r in requests.values() if r['ready'] is not None}
                    if c.image == 'thread_suspend' else
                    {fixtures.CELL_IDS[n] for n in fixtures.IMAGE_CELLS[c.image.removesuffix('_public')]})
        need(expected <= c.compile_cells,
             'NOT EXERCISED: missing deferred=yes kind=compile witness for authored cell/request')
    need(samples, 'no accepted suspend requests')
    c.valid_requests = requests
    return samples


def authored_execution(c, cell, path, blob, snapshot):
    from execution_paths import validate_execution
    symbols = c.symbols
    rep = c.image.removesuffix('_public') == 'xlate_suspend_rep'
    if rep:
        names = ('sf_copy', 'sf_rep_copy', 'sf_rep_done')
        need(all(n in symbols for n in names), 'missing authored REP symbols')
        entries = {symbols['sf_copy'], symbols['sf_rep_copy']}
        boundaries = {symbols['sf_rep_copy']}
        # The checkpoint export may follow runtime signal draining. Bind the
        # partial helper exit to K's frozen state; actual634 copies have
        # already been compared with this snapshot byte for byte.
        offsets = dict(rcx=16, rdx=24, rsi=56, rdi=64, rip=136)
        need(all(blob[off:off+8] == snapshot[UC[name]:UC[name]+8]
                 for name, off in offsets.items()), 'partial REP engine/frozen progress mismatch')
    elif c.image.removesuffix('_public') == 'xlate_suspend_compile':
        names = ('sf_compile_enter', 'sf_compile_cold', 'sf_compile_branch')
        need(all(n in symbols for n in names), 'NOT EXERCISED: missing authored compile symbols')
        entries = boundaries = {symbols[n] for n in names}
    else:
        need(c.image != 'thread_suspend', 'NOT EXERCISED: original compiled suite lacks authored unit symbols')
        prefix = 'sf_handler_' if cell == fixtures.CELL_IDS['active-handler'] else 'sf_exact_'
        names = tuple(prefix+n for n in ('inc','cmp','branch')) if prefix == 'sf_exact_' else tuple(prefix+n for n in ('loop','cmp','branch'))
        need(all(n in symbols for n in names), 'missing authored loop symbols')
        entries = boundaries = {symbols[n] for n in names}
    # REP RCX and original copy length (RDX) are now bound to the frozen state.
    rcx, count = struct.unpack_from('<Q', blob, 16)[0], struct.unpack_from('<Q', blob, 24)[0]
    return validate_execution(*(path[k] for k in ('descriptor','hostpc','entrypc','rip','site','width','chain','unit')),
                              c.tier, entries=entries, boundaries=boundaries, rep=rep,
                              rcx=rcx, count=count, units=c.compiled_units)


def distribution(values):
    """Nearest-rank percentiles; retain maxima, never trim outliers/timeouts."""
    values = sorted(values)
    need(all(v >= 0 for v in values), 'causal monotonic clock inconsistency')
    return dict(count=len(values), **{name: values[max(0, math.ceil(p*len(values))-1)] if values else None
                for name, p in (('p50', .5), ('p95', .95), ('p99', .99), ('max', 1))})


def latency(c):
    """Component distributions are causally bound, without global time sorting."""
    values = {name: [] for name in ('caller632', 'request-ready', 'request-hostreturn',
                                    'notify-engine', 'notify-checkpoint', 'hostreturn-checkpoint',
                                    'engine-checkpoint', 'release-progress')}
    for req, r in c.valid_requests.items():
        if r['ready'] is None:
            continue
        a, ready, result, release = r['admit'], r['ready'], r['result'], r['cancel']
        values['caller632'].append(result.time - c.operations[result.id].time)
        values['request-ready'].append(ready.time - a.time)
        progress = [e for e in c.releases[release.id] if e.kind in {'engine', 'entry'} and
                    e.tid == a.data['target']]
        if progress:
            first = min(progress, key=lambda e: e.seq)  #one target's program order
            values['release-progress'].append(first.time-release.time)
        if ready.data['source'] == 2:
            checkpoint = c.ref(ready, 'boundary', 'checkpoint')
            boundary = c.ref(checkpoint, 'boundary', ('boundary', 'completion-boundary'))
            if boundary.kind == 'completion-boundary':
                continue
            engine = c.ref(boundary, 'after', 'engine')
            notify = [e for e in c.requests[req] if e.kind == 'notify']
            if notify:
                returned, through_engine = c.ready_returns[ready.id]
                values['request-hostreturn'].append(returned.time-a.time)
                if through_engine:
                    values['notify-engine'].append(engine.time-notify[0].time)
                values['notify-checkpoint'].append(checkpoint.time-notify[0].time)
                values['hostreturn-checkpoint'].append(checkpoint.time-returned.time)
            values['engine-checkpoint'].append(checkpoint.time-engine.time)
    return {name: dict(distribution(samples), unit='ns',
                       status='MEASURED' if samples else 'NOT EXERCISED')
            for name, samples in values.items()}


def validate_original(c):
    need(c.tier != 'interpreter' or c.resources is not None, 'missing original resource measurements')
    need(c.modes == {0: 1, 1: 1} and c.aggregates, 'missing bounded sample/stress aggregation')
    need(c.aggregate_total == sum(c.aggregates.values()), 'aggregation seal/count loss')
    groups = ('spin-read-signal', 'waits', 'gc', 'owner', 'sleeping-owner', 'evf-races')
    counts, sample_counts = {}, {}
    for line in c.stdout.splitlines():
        if line.startswith(('M3T2-STRESS', 'M3T2-SAMPLE-COUNT')):
            f = line.split()
            need(len(f) == 4 and f[0] in ('M3T2-STRESS', 'M3T2-SAMPLE-COUNT') and
                 f[1] == '1' and f[2] in fixtures.ORIGINAL_COUNTS and
                 re.fullmatch('[0-9]+', f[3]), 'suite stress count grammar')
            dest = counts if f[0] == 'M3T2-STRESS' else sample_counts
            need(f[2] not in dest, 'duplicate suite stress count')
            dest[f[2]] = int(f[3])
    need(counts == fixtures.ORIGINAL_COUNTS, 'missing/short suite stress counts')
    need(sample_counts == dict.fromkeys(fixtures.ORIGINAL_COUNTS, fixtures.ORIGINAL_SAMPLE_N),
         'missing/unbounded companion sample counts')
    sample_markers = [line for line in c.stdout.splitlines() if line.startswith('M3T2-SAMPLE ')]
    need(len(sample_markers) == 2 * len(groups), 'unexpected companion assertion')
    for group in groups:
        for phase in ('begin', 'pass'):
            need(c.stdout.splitlines().count(f'M3T2-SAMPLE 1 original {group} {phase}') == 1,
                 'missing/duplicate companion assertion ' + group)
    need(c.stdout.splitlines().count('M3T2-OBS 1 sample') == 1 and
         c.stdout.splitlines().count('M3T2-OBS 1 stress') == 1, 'suite observation modes')
    allowed = {'request': {0}, 'ready': {3} if c.tier == 'native' else {1, 2},
               'nanosleep': {0}, 'checkpoint': {0}, 'checkpoint-call': {0}, 'checkpoint-return': {0, 4},
               'copy': {0, 14}, 'cancel': {85}, 'host-return': {0}}
    for op in (632, 633, 634):
        allowed[f'call{op}'] = {0}
        allowed[f'return{op}'] = {0, 3, 11, 14, 22}
        allowed[f'error{op}'] = {3, 11, 14, 22}
    for (case, metric, outcome), value in c.aggregates.items():
        need(case in fixtures.ORIGINAL_CASE_IDS.values() and metric in allowed and
             outcome in allowed[metric] and value < 2**64, 'unknown aggregation case/metric/outcome')
    def total(case, metric, outcome=None):
        return sum(v for (k, m, o), v in c.aggregates.items()
                   if k == case and m == metric and (outcome is None or o == outcome))
    for name, case in fixtures.ORIGINAL_CASE_IDS.items():
        requests = total(case, 'request')
        need(requests == total(case, 'ready') == total(case, 'return632', 0) == total(case, 'cancel'),
             'aggregate request/ready/return/cleanup mismatch ' + name)
        need(total(case, 'copy', 0) == total(case, 'return634', 0) and
             total(case, 'copy', 14) == total(case, 'return634', 14),
             'aggregate actual634 copy/return mismatch ' + name)
        if name == 'signal':
            # The original signal test suspends, queues a signal, resumes,
            # and waits for handler exit. It never calls634.
            need(total(case, 'copy') == total(case, 'call634') == 0,
                 'aggregate unexpected signal634 operation')
        else:
            need(total(case, 'copy', 0) >= requests, 'aggregate missing successful634 ' + name)
        # Immediate re-suspension can accept several generations in one
        # checkpoint invocation. Count invocations/returns separately from
        # accepted wait-loop probes; never demand one return per readiness.
        need(total(case, 'checkpoint') >= total(case, 'ready', 2) and
             total(case, 'checkpoint-call') == total(case, 'checkpoint-return'),
             'aggregate missing accepted checkpoints ' + name)
        for op in (632, 633, 634):
            need(total(case, f'call{op}') == total(case, f'return{op}'),
                 'aggregate missing operation return ' + name)
            for error in (3, 11, 14, 22):
                need(total(case, f'error{op}', error) == total(case, f'return{op}', error),
                     'aggregate error/return mismatch ' + name)
        floor = {'spin-read-signal': 1, 'read': 1, 'signal': 1, 'owner': 2, 'sleeping-owner': 8}.get(name, 0)
        detailed = [r for r in c.valid_requests.values() if r['admit'].data['cell'] == case and r['ready']]
        need(requests >= floor and len(detailed) >= floor, 'missing original case evidence ' + name)
        if name in counts:
            completed = counts[name]
            need((requests >= completed if name.startswith('wait') else requests == completed) and
                 total(case, 'return633', 0) == requests,
                 'aggregate stress request/pass mismatch ' + name)
            copies = 3 if name.startswith('wait') or name == 'evf-races' else 1 if name == 'nanosleep' else 2
            need((total(case, 'copy', 0) >= copies * completed if name.startswith('wait') else
                  total(case, 'copy', 0) == copies * completed), 'aggregate stress copy floor ' + name)
            if name in ('spin', 'evf-races') or name.startswith('wait'):
                need(total(case, 'return632', 22) == completed and total(case, 'return633', 22) == completed,
                     'aggregate duplicate/second-resume stress count ' + name)
            need((len(detailed) >= fixtures.ORIGINAL_SAMPLE_N if name.startswith('wait') else
                  len(detailed) == fixtures.ORIGINAL_SAMPLE_N), 'missing/unbounded causal companion case ' + name)
    need(not any(metric == 'ready' and outcome == 2 for case, metric, outcome in c.aggregates) or
         any(metric == 'checkpoint-return' and outcome == 0 for case, metric, outcome in c.aggregates),
         'aggregate missing successful checkpoint invocation')
    need(total(fixtures.ORIGINAL_CASE_IDS['nanosleep'], 'nanosleep') >=
         fixtures.ORIGINAL_STRESS['nanosleep-entry-minimum'], 'missing original nanosleep entry coverage')
    return sum(v for (case, metric, outcome), v in c.aggregates.items() if metric == 'request')


def verdict(text, image, *, private_details=None):
    """A capture may prove core progress; unsupported cells stay explicit."""
    try:
        c = Capture(text)
        need(c.image == image, 'selected image identity')
        if c.tier not in CORE_TIERS:
            return CoreResult(None, 'M3t-2 NOT EXERCISED: ' + SIMPLIFY_GAP)
        samples = validate(c)
        timings = latency(c)
        markers = []
        announcements = 0
        for line in c.stdout.splitlines():
            if line == FULL_SUITE_ANNOUNCEMENT:
                need(image == 'thread_suspend' and announcements == 0, 'unexpected/duplicate full-suite announcement')
                announcements += 1
            elif line.startswith('M3T2 '):
                markers.append(fixtures.parse_marker(line))
        need(not any(phase == 'fail' or phase.endswith('-fail') for _, _, phase in markers) and
             'FAIL' not in c.stdout, 'fixture assertion failed')
        need(not any(phase == 'native-calibration' for _, _, phase in markers) or c.tier == 'native',
             'native calibration in translated leg')
        expected = fixtures.IMAGE_CELLS.get(image.removesuffix('_public'), ('spin-read-signal', 'waits', 'gc', 'owner', 'sleeping-owner', 'evf-races'))
        for cell in expected:
            need(sum(name == cell and phase == 'begin' for _, name, phase in markers) == 1 and
                 sum(name == cell and phase == 'pass' for _, name, phase in markers) == 1,
                 'missing/duplicate fixture assertion ' + cell)
        if image.removesuffix('_public') == 'xlate_suspend_wait':
            need(sum(e.kind == 'sigcommit' for e in c.order) >= 4, 'missing actual committed417')
            for error in (14, 22):
                need(sum(e.kind == 'sigreturn' and e.data['rc'] == error for e in c.order) >= 2,
                     'missing actual rejected417')
        # The fixture's memory/register predicates prove continuation and
        # symbolic exactness; they cannot satisfy any of the trace checks.
        minimum = sum(cell.iterations for cell in fixtures.CELLS if cell.name in expected)
        stress_requests = None
        if image == 'thread_suspend':
            stress_requests = validate_original(c)
        else:
            need(len(samples) >= minimum, 'insufficient accepted samples')
        if private_details is not None:
            private_details.append(repr({'samples': samples, 'clock': c.clock, 'tier': c.tier,
                                         'timeouts': 0, 'observer': c.observer,
                                         'resources': c.resources, 'stress_requests': stress_requests,
                                         'aggregates': c.aggregates,
                                         'components': timings}))
        return CoreResult(True, f'M3t-2 {c.tier} PASS: core evidence valid ({len(samples)} detailed requests' +
            (f', {stress_requests} aggregated stress requests' if stress_requests is not None else '') + ')')
    except (ValueError, KeyError, UnicodeError, struct.error) as exc:
        if private_details is not None:
            private_details.append('private parser failure: ' + repr(exc))
        reason = str(exc) if isinstance(exc, EvidenceError) else 'malformed private evidence'
        gap = reason.startswith('NOT EXERCISED:')
        return CoreResult(None if gap else False, 'M3t-2 ' + (reason if gap else 'FAIL: ' + reason))


def command(image, tier='interpreter'):
    need(image in AUTOMATIC_IMAGES, 'image requires controlled external driver')
    need(tier in TIERS, 'unknown tier')
    # Deterministic plan; unique run identity is allocated in the VM, not while
    # planning. Source own script only; never interpolate user-controlled code.
    executable = (f'test -x /root/orbis/{image} || exit 1\n' if image != 'thread_suspend' else
                  'm2_original=thread_suspend\ntest -x "/root/orbis/$m2_original" || exit 1\n')
    return (executable +
            'cd /root/orbis || exit 1\n. /root/orbis/m3t2-run.sh || exit 1\n'
            f'm2_main {shlex.quote(image)} {tier}\n')


def budget(image):
    return 2400 if image.endswith('_public') or image == 'thread_suspend' else 1200
