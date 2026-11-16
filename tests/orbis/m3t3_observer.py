"""Private M3t-3 evidence; v2 terminal reports retain all scalars.

Event identity is (PID, birth, exec image, TID, ordinal). Explicit predecessor
edges, not timestamps, order different threads and processes. Rich reset
records and gated scalar REPORT sites are independently validated. Fixture
stdout and runtime symbol sites cannot earn lifecycle or executed-tier proof.
"""
from collections import defaultdict
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import re
import shlex
import subprocess

import m3t3_fixtures as fixtures

VERSION = 'm3t3-sdt-v2'
LEGACY_VERSION = 'm3t3-sdt-v1'
HASH = re.compile('[0-9a-f]{64}\\Z')
SCHEMA = {
    'fault': 'form detail signo', 'runtime': 'ki epoch stage generation slot detail', 'cell': 'cell phase',
    'root': '', 'spawn': 'child birth', 'exec': '', 'entry': '', 'death': 'status',
    'register': 'flags', 'state': 'ki epoch coordinator generation phase',
    'bootstrap': 'ki epoch coordinator generation phase',
    'native': 'ki epoch rc child', 'notify': 'generation epoch token',
    'host': 'generation token reason', 'host-return': 'token rc',
    'report': 'kind flags', 'stop': 'kind arg1 arg2 arg3',
    # Only a reviewed gated REPORT adapter may eventually produce these.
    'members': 'ki epoch members', 'snapshot': 'ki epoch generation slot continuation phase',
    'lease-release': 'ki epoch slot', 'guard-enter': 'ki epoch guard',
    'guard-release': 'ki epoch guard', 'worker': 'ki epoch queued inflight done joined',
    'disposed': 'ki epoch owners tokens builds workers',
    'arm': 'ki epoch members', 'consume': 'ki epoch approval',
    'rebuild': 'ki epoch role generation slots', 'finish': 'ki epoch role',
    'progress': 'ki epoch role', 'approval': 'ki epoch generation',
    'completion': 'ki epoch slot continuation', 'import': 'ki epoch slot continuation',
    'write': 'ki epoch', 'freeze': 'ki epoch tokens builds',
    'held': 'request owner target generation blob', 'resume': 'request target',
    'hold-admit': 'request owner target generation',
}
COMMON = {'p', 'b', 'i', 't', 'q', 'ns', 'k', 'd', 'after'}
RICH = set(SCHEMA) - {'root', 'spawn', 'exec', 'entry', 'death', 'register', 'state',
                      'native', 'notify', 'host', 'host-return', 'report', 'stop', 'held', 'resume', 'hold-admit', 'bootstrap', 'runtime', 'cell', 'fault'}
# Pin e0be30d retains xj-ir6.3/.20 and adds syscall evidence; proof stays mandatory.
PIN_GAPS = ()
PRODUCER_GAPS = ()  # Requirements are selected per cell, never blanket gaps.
SYSCALL_EXIT_PATH = 1 << 63
LIFECYCLE_CALLS = (2, 251, 59, 7)
METRICS = {'suspend-admit', 'suspend-ready', 'suspend-copy', 'suspend-cancel',
           'checkpoint', 'host', 'host-return', 'report', 'lwp-create', 'lwp-exit'}


class EvidenceError(ValueError):
    pass


def need(value, reason):
    if not value:
        raise EvidenceError(reason)


def integer(value):
    return type(value) is int and 0 <= value < 2**64


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        need(key not in result, 'duplicate JSON field')
        result[key] = value
    return result


def decode(text):
    return json.loads(text, object_pairs_hook=unique_object)


def identity(e):
    return '.'.join(str(e[n]) for n in ('p', 'b', 'i', 't', 'q'))


def stop_reason(data):
    """Public names only; REPORT scalars (including RIP/line) stay private."""
    protocol = {
        0x52300001: 'bad return', 0x52300002: 'bad context',
        0x52300003: 'bad event order', 0x52300004: 'delivery failed',
        0x52300005: 'checkpoint failed', 0x52300006: 'page error unavailable',
        0x52300007: 'bad guest map', 0x52300008: 'guest map N2',
        0x52310001: 'lifecycle protocol', 0x52310002: 'lifecycle completion',
        0x52310003: 'child rebuild', 0x52310004: 'parent rebuild',
        0x52310005: 'shared VM unsupported', 0x52310006: 'lifecycle shutdown',
    }
    if 'reason' in data:
        return 'legacy runtime stop: ' + protocol.get(data['reason'],
            'report kind/arguments unavailable in v1 capture')
    kind, arg = data['kind'], data['arg1']
    if kind == 3:
        return 'runtime PANIC (source line in private capture)'
    if kind == 2:
        return 'runtime INIT: ' + {1: 'registration', 2: 'start', 3: 'map',
                                   4: 'host band', 5: 'guest span'}.get(arg, 'private detail')
    if kind == 6:
        return 'runtime SELFTEST failed'
    exits = {1: 'halt', 2: 'unmapped', 3: 'unknown instruction', 4: 'exception',
             5: 'port I/O', 6: 'int80', 7: 'other', 8: 'trap returned'}
    reason = 'runtime EXIT: ' + exits.get(arg, 'private stop kind')
    if arg == 4:
        detail = data['arg3']
        if detail in protocol:
            reason += ' / ' + protocol[detail]
        elif detail < 32:
            reason += f' / vector {detail}'
    return reason


def bundle_hash():
    paths = [Path(__file__), Path(__file__).with_name('m3t3_fixtures.py')]
    paths += [Path(__file__).with_name(n) for n in ('m3t3_orbdata.py', 'build.py', 'run.py')]
    paths += sorted(Path(__file__).with_name('m3t3').glob('*'))
    return hashlib.sha256(b''.join(p.name.encode() + b'\0' + p.read_bytes()
                                   for p in paths if p.is_file())).hexdigest()


class Capture:
    def __init__(self, text, expected, *, private_details=None):
        lines = text.splitlines()
        need(lines and lines[0].startswith('M3T3-CAPTURE 1 '), 'partial capture/version')
        self.header = decode(lines[0].removeprefix('M3T3-CAPTURE 1 '))
        h = self.header
        need(set(h) == {'run', 'image', 'tier', 'root', 'source', 'pin', 'kernel', 'module',
                        'runtime', 'fixtures', 'observer', 'artifacts', 'producer', 'arguments', 'public_plan'}, 'header fields')
        need(re.fullmatch('[A-Za-z0-9-]+', h['run']) and h['producer'] in (VERSION, LEGACY_VERSION), 'run/producer')
        need(h['image'] in fixtures.DESTINATIONS and h['tier'] in fixtures.ALL_TIERS, 'image/tier')
        need(h['arguments'] in [list(c.arguments) for c in fixtures.CELLS if c.image == h['image']] or
             (h['image'] == 'thread_suspend' and h['arguments'] == []), 'fixture arguments')
        need(integer(h['root']) and h['root'] > 0, 'root process')
        for key in ('source', 'pin', 'kernel', 'module', 'runtime', 'fixtures', 'observer', 'public_plan'):
            need(isinstance(h[key], str) and HASH.fullmatch(h[key]), 'identity hash ' + key)
        need(isinstance(h['artifacts'], dict) and h['artifacts'] and all(name in fixtures.DESTINATIONS and isinstance(digest,str) and HASH.fullmatch(digest)
                                  for name, digest in h['artifacts'].items()), 'artifact inventory')
        need(all(h.get(k) == v for k, v in expected.items()), 'expected manifest identity')
        need(set(expected) >= {'source', 'pin', 'fixtures', 'observer', 'artifacts', 'image', 'tier'},
             'unbound supervisor manifest')
        need('M3T3-ERROR observer-startup' not in lines, 'observer startup failure (private diagnostics)')
        for reason in ('leg-timeout', 'process-limit', 'owner-timeout', 'runtime-startup-timeout',
                       'observer-seal-missing', 'native-reaper-seal-missing', 'owner-monitor-failure', 'leg-cancelled',
                       'controlled-exec-driver'):
            need('M3T3-ERROR ' + reason not in lines, reason)
        need(not any(line.startswith('M3T3-ERROR ') for line in lines), 'producer failure (private diagnostics)')
        need(lines[-1].startswith('M3T3-END 1 '), 'partial capture/seal')
        self.seal = decode(lines[-1].removeprefix('M3T3-END 1 '))
        need(set(self.seal) == {'rows', 'guest', 'tracer', 'cleanup', 'watchdog', 'descendants',
                               'reaped', 'rss_kib', 'samples', 'fds', 'threads', 'forced', 'processes', 'stdout'}, 'seal fields')
        s = self.seal
        need(all(integer(v) for k, v in s.items() if k != 'stdout'), 'seal integer')
        for field in ('tracer', 'cleanup', 'watchdog', 'descendants', 'forced'):
            need(s[field] == 0, field + ' failure ' + str(s[field]))
        # Counts are measurements, not positive minima: a short native leg
        # can fit between samples, and a guest can close every descriptor.
        need(s['samples'] > 0 and s['reaped'] > 0,
             'missing resource accounting')
        need(0 < s['processes'] <= 32, 'process count cap')
        need(isinstance(s['stdout'], str) and re.fullmatch('(?:[0-9a-f]{2})*', s['stdout']), 'fixture output')
        s['stdout'] = bytes.fromhex(s['stdout']).decode('ascii')
        self.events, self.aggregates = {}, {}
        self.ancestors = {}
        threads = defaultdict(list)
        for line in lines[1:-1]:
            if not line:
                continue  # printa separator, never an error/drop diagnostic
            if line.startswith('M3T3-AGG 1 '):
                a = decode(line.removeprefix('M3T3-AGG 1 '))
                need(set(a) == {'metric', 'value'} and a['metric'] in METRICS,
                     'aggregation fields')
                need(a['metric'] not in self.aggregates and integer(a['value']), 'aggregation duplicate/value')
                self.aggregates[a['metric']] = a['value']
                continue
            need(line.startswith('m3t3 1 '), 'trace loss/diagnostic/old grammar')
            e = decode(line.removeprefix('m3t3 1 '))
            need(set(e) == COMMON and e['k'] in SCHEMA and isinstance(e['d'], dict), 'event grammar')
            need(all(integer(e[k]) for k in ('p', 'b', 'i', 't', 'q', 'ns')) and
                 all(e[k] > 0 for k in ('p', 'b', 'i', 'q')) and e['q'] < 2**32, 'event identity')
            schema = ('reason' if e['k'] == 'stop' and h['producer'] == LEGACY_VERSION
                      else SCHEMA[e['k']])
            need(set(e['d']) == set(schema.split()), 'event fields')
            need(isinstance(e['after'], list) and all(isinstance(v, str) for v in e['after']), 'causal references')
            for key, value in e['d'].items():
                if key == 'members':
                    need(isinstance(value, list) and len(value) > 0 and len(set(map(tuple, value))) == len(value)
                         and all(len(x) == 2 and all(integer(y) and y > 0 for y in x) for x in value), 'member set')
                elif key == 'role':
                    need(value in ('parent', 'child', 'rollback'), 'rebuild role')
                elif key == 'blob':
                    need(isinstance(value, str) and re.fullmatch('[0-9a-f]{2560}', value), 'frozen634 bytes')
                elif key == 'rc':
                    need(type(value) is int and -(2**31) <= value < 2**31, 'signed result')
                else:
                    need(integer(value), 'event scalar')
            if e['k'] == 'stop' and h['producer'] == VERSION:
                need(e['d']['kind'] in (1, 2, 3, 6), 'stop report kind')
                need(e['d']['kind'] != 6 or e['d']['arg2'] != 255, 'successful selftest is not a stop')
            eid = identity(e)
            need(eid not in self.events, 'duplicate event')
            self.events[eid] = e
            threads[tuple(e[k] for k in ('p', 'b', 'i', 't'))].append(e)
        need(len(self.events) == s['rows'] and self.events, 'dropped rows/count seal')
        need(set(self.aggregates) == METRICS, 'partial aggregation seal')
        self.edges = {}
        for events in threads.values():
            events.sort(key=lambda e: e['q'])
            need([e['q'] for e in events] == list(range(1, len(events)+1)), 'lost/duplicate thread ordinal')
            for at, e in enumerate(events):
                refs = {v for v in e['after'] if v}
                if at:
                    refs.add(identity(events[at-1]))
                need(refs <= self.events.keys() and identity(e) not in refs, 'missing/self causal reference')
                self.edges[identity(e)] = refs
        # Kahn ordering uses only explicit edges and thread ordinals. Timestamp
        # fields are deliberately unused, including for cross-image transitions.
        pending = dict(self.edges)
        self.order = []
        while pending:
            ready = [eid for eid, refs in pending.items() if refs <= self.ancestors.keys()]
            need(ready, 'causal cycle')
            for eid in ready:
                refs = pending.pop(eid)
                self.ancestors[eid] = refs | set().union(*(self.ancestors[r] for r in refs))
                self.order.append(self.events[eid])
        stops = [e for e in self.order if e['k'] == 'stop']
        if private_details is not None:
            private_details.append(repr({'fixture_stdout': s['stdout'], 'stops': stops,
                                         'guest_wait_status': s['guest']}))
        failures = []
        if s['guest']:
            failures.append('guest wait status ' + str(s['guest']) +
                            (' (exit 70)' if s['guest'] == 70 << 8 else ''))
        if 'FAIL' in s['stdout'] or any(line.startswith('M3T3 ') and line.endswith(' fail')
                                      for line in s['stdout'].splitlines()):
            failures.append('fixture assertion failure')
        # Name authored setup failures without exposing arbitrary stdout.
        for marker in ('secondary await failed', 'join failed', 'mmap-shared failed', 'mmap-private failed'):
            if 'M3T3-SETUP ' + marker in s['stdout'].splitlines():
                failures.append('fixture setup: ' + marker)
        failures.extend(stop_reason(e['d']) for e in stops)
        if failures and not any(line.startswith('M3T3 1 fixture ') for line in s['stdout'].splitlines()):
            failures.append('before first fixture marker')
        need(not failures, '; '.join(failures))
        self.validate()

    def before(self, a, b):
        return identity(a) in self.ancestors[identity(b)]

    def validate(self):
        ownership = {(self.header['root'], 1): None}
        roots = [e for e in self.order if e['k'] == 'root']
        need(len(roots) == 1 and roots[0]['p'] == self.header['root'] and roots[0]['b'] == roots[0]['i'] == 1,
             'root ownership identity')
        root = roots[0]
        latest_birth = {root['p']: 1}
        death_events, kernel_images, pending_bootstrap, child_bootstrap = {}, {}, {}, {}
        entries, dead, revoked = {}, set(), {}
        tokens, returned, native, phases, generations = {}, set(), set(), {}, {}
        rich = defaultdict(list)
        held, admits, imports = {}, {}, set()
        for e in self.order:
            p = (e['p'], e['b']); image = (*p, e['i']); d = e['d']; k = e['k']
            need(p in ownership, 'unowned descendant/PID birth')
            need(e is root or self.before(root, e), 'missing root ownership edge')
            birth = ownership[p]
            need(birth is None or self.before(birth, e), 'missing descendant creation edge')
            need(p not in dead, 'event after native death')
            if image in revoked:
                need(k == 'death' or self.before(e, revoked[image]), 'old-context event after exec')
            if k == 'spawn':
                child = (d['child'], d['birth'])
                need(child not in ownership and d['child'] != e['p'], 'duplicate child creation')
                last = latest_birth.get(d['child'], 0)
                need(d['birth'] == last + 1, 'stale/PID birth generation')
                if last:
                    prior_death = death_events.get((d['child'], last))
                    need(prior_death is not None and self.before(prior_death,e), 'PID reuse without causal death')
                latest_birth[d['child']] = d['birth']
                ownership[child] = e
                constructor = pending_bootstrap.pop((*image,e['t']), None)
                if constructor:
                    need(self.before(constructor,e), 'missing child constructor edge')
                    child_bootstrap[child] = constructor
            elif k == 'entry':
                need(image not in entries, 'duplicate image entry')
                if e['i'] > 1:
                    prior = revoked.get((*p, e['i']-1))
                    need(prior is not None and self.before(prior, e), 'exec image identity/edge')
                entries[image] = e
            elif k == 'exec':
                need(image not in revoked, 'duplicate exec commit')
                revoked[image] = e
            elif k == 'death':
                dead.add(p)
                death_events[p] = e
            elif k == 'state':
                need(kernel_images.get(image, d['ki']) == d['ki'], 'stale kernel image identity')
                kernel_images[image] = d['ki']
                key = (*image, d['ki'])
                old = phases.get(key)
                if old:
                    need(d['epoch'] >= old['d']['epoch'], 'stale lifecycle epoch')
                    if d['epoch'] == old['d']['epoch']:
                        need((d['coordinator'], d['generation']) ==
                             (old['d']['coordinator'], old['d']['generation']), 'coordinator generation')
                        transitions = {1: {4,8}, 2: {3,8}, 3: {4,8}, 4: {5,9,8},
                                       5: {6}, 6: {7}, 7: set(), 8: {7}, 9: {7}, 10: {7}}
                        need(d['phase'] in transitions.get(old['d']['phase'], set()) and self.before(old, e),
                             'early ARM/invalid phase transition')
                    else:
                        need(old['d']['phase'] == 7 and d['phase'] in (1,2), 'new lifecycle before release')
                else:
                    constructor = child_bootstrap.get(p)
                    inherited = (constructor is not None and self.before(constructor,e) and
                                 all(constructor['d'][n] == d[n] for n in ('ki','epoch','coordinator','generation')))
                    need(d['phase'] in (1,2) or (d['phase'] == 7 and inherited), 'early ARM/missing lifecycle admission')
                need(d['ki'] > 0 and d['epoch'] > 0 and d['generation'] > 0 and 0 <= d['phase'] <= 10,
                     'lifecycle identity/phase')
                phases[key] = e
            elif k == 'bootstrap':
                need(d['phase'] == 10 and d['coordinator'] > 0 and d['generation'] > 0 and
                     (*image,e['t']) not in pending_bootstrap, 'duplicate/invalid child constructor')
                pending_bootstrap[(*image,e['t'])] = e
            elif k == 'native':
                key = (*image, d['ki'], d['epoch'])
                need(key not in native and (d['rc'] == 0) == (d['child'] > 0), 'duplicate native child/result')
                native.add(key)
            elif k == 'notify':
                need(d['generation'] > 0 and d['epoch'] > 0 and d['token'] > 0, 'partial lifecycle token')
            elif k == 'host':
                key = (*image, e['t'], d['token'])
                need(d['generation'] > 0 and d['token'] > 0 and key not in tokens, 'old/duplicate host token')
                regkey = (*image, e['t'])
                need(d['generation'] >= generations.get(regkey, 0), 'stale registration generation')
                generations[regkey] = d['generation']; tokens[key] = e
            elif k == 'host-return':
                key = (*image, e['t'], d['token'])
                need(key in tokens and key not in returned and self.before(tokens[key], e), 'old-token acceptance')
                need(d['rc'] in (0, -2), 'host token return failure')
                returned.add(key)
            elif k == 'hold-admit':
                key = (*image, d['request'])
                need(key not in admits, 'duplicate632 request')
                admits[key] = e
            elif k == 'held':
                key = (*image, d['request'])
                admit = admits.get(key)
                need(admit is not None and self.before(admit, e) and
                     all(admit['d'][n] == d[n] for n in ('owner','target','generation')), 'stale632 ownership')
                need(key not in held or held[key]['d'] == d, 'changed parent632 ownership/snapshot')
                held[key] = e
            elif k == 'resume':
                key = (*image, d['request'])
                need(key in held and held[key]['d']['target'] == d['target'] and self.before(held[key], e),
                     'foreign/stale633')
            elif k == 'stop':
                raise EvidenceError(stop_reason(d))
            if k in RICH:
                rich[(*image, d['ki'], d['epoch'])].append(e)
            if k == 'import':
                key = (*image, d['ki'], d['epoch'], d['slot'], d['continuation'])
                need(key not in imports, 'duplicate completion import')
                imports.add(key)
        need(set(tokens) == returned, 'partial token capture')
        need(set(ownership) == dead, 'partial descendant death capture')
        need(not pending_bootstrap, 'partial child constructor capture')
        for e in self.order:
            if e['i'] > 1 and e['k'] != 'entry':
                entry = entries.get((e['p'], e['b'], e['i']))
                need(entry is not None and self.before(entry, e), 'missing exec image entry')
        for e in self.order:
            commit = revoked.get((e['p'], e['b'], e['i']))
            need(commit is None or e is commit or e['k'] == 'death' or self.before(e, commit),
                 'old-context event after/unordered with exec')
        for events in rich.values():
            for e in events:
                states = [s for s in self.order if s['k'] == 'state' and
                          (s['p'], s['b'], s['i'], s['d']['ki'], s['d']['epoch']) ==
                          (e['p'], e['b'], e['i'], e['d']['ki'], e['d']['epoch']) and self.before(s, e)]
                need(states, 'stale/unbound runtime lifecycle epoch')
            self.validate_transaction(events)
        # Kernel phases alone cannot prove missing runtime facts. A runtime
        # adapter must supply rich records before this gap can be removed.
        self.gaps = list(PIN_GAPS + PRODUCER_GAPS)
        self.validate_runtime()

    def validate_runtime(self):
        rows = [e for e in self.order if e['k'] == 'runtime']
        states = [e for e in self.order if e['k'] == 'state']
        def same(a, b):
            return all(a[n] == b[n] for n in ('p','b','i')) and all(
                a['d'][n] == b['d'][n] for n in ('ki','epoch'))
        def prior(stage, target):
            return [e for e in rows if e['d']['stage'] == stage and same(e,target) and self.before(e,target)]
        for e in rows:
            d = e['d']
            need(1 <= d['stage'] <= 25 and d['ki'] > 0, 'invalid runtime witness')
            if d['stage'] == 10:
                need(d['generation'] in LIFECYCLE_CALLS and d['slot'] > 0 and
                     (d['detail'] == 0 or 2 <= d['detail'] <= 15),
                     'invalid syscall exit boundary')
                continue
            if d['stage'] == 24:
                need(d['generation'] in (1,2) and d['slot'] == d['detail'] == 1,
                     'host atfork callback/allocator failure')
            if d['stage'] == 25:
                need(d['generation'] in (1,2) and d['slot'] == 0 and d['detail'] == 1,
                     'host renewed pthread/allocator failure')
            if d['stage'] == 22:
                need(d['generation'] == d['slot'] == 0 and d['detail'] == 7,
                     'invalid compiler product rendezvous')
            if d['stage'] == 23:
                need(9 <= d['generation'] <= 13 and d['detail'] <= 2**32-1,
                     'invalid lifecycle control diagnostic')
            if d['stage'] == 21:
                need(d['generation'] <= 31 and d['detail'] <= 1 and
                     ((d['detail'] == 0 and d['generation'] == d['slot'] == 0) or
                      (d['detail'] == 1 and d['generation'] > 0 and d['slot'] > 0)),
                     'invalid guard deferral evidence')
                continue
            if d['stage'] == 19:
                path = d['generation']
                if d['slot'] & SYSCALL_EXIT_PATH:
                    need(path in (1,2,3) and (d['slot'] ^ SYSCALL_EXIT_PATH) in LIFECYCLE_CALLS and
                         d['detail'] > 0, 'invalid syscall exit path')
                    continue
                need((path in (1,2,3) or
                      (path & 255 == 4 and path >> 24 == 0 and
                       (path >> 8) & 255 in (1,2,3,4,5) and (path >> 16) & 255 in (1,2,3)))
                     and d['slot'] <= 1 and d['detail'] <= 1, 'invalid executed path')
                continue
            constructors = [c for c in self.order if c['k'] == 'bootstrap' and
                            c['d']['ki'] == d['ki'] and c['d']['epoch'] == d['epoch'] and self.before(c,e)]
            need(any(same(s,e) and self.before(s,e) for s in states) or constructors,
                 'unbound runtime lifecycle report')
        arms = [e for e in states if e['d']['phase'] == 5]
        for arm in arms:
            # Enabling the bridge makes missing reports a failed requirement,
            # including clean captures that would previously get a blanket gap.
            for stage in (1,2,6,11,12,13,17,18):
                need(prior(stage,arm), 'missing pre-ARM runtime stage ' + str(stage))
            for stage in (13,18):
                need(prior(stage,arm)[-1]['d']['detail'] == 0, 'live runtime owners at ARM')
            members = prior(17,arm)[-1]['d']['detail']
            snapshots = {e['d']['slot']: e for e in prior(1,arm)}
            need(members > 0 and len(snapshots) == members, 'partial runtime snapshot inventory')
            for slot, snapshot in snapshots.items():
                # Engine logical source IDs start at zero; slot IDs do not.
                need(slot > 0 and any(x['d']['slot'] == slot and
                     x['d']['generation'] == snapshot['d']['generation'] and
                     self.before(snapshot,x) for x in prior(2,arm)), 'missing saved lease release')
            disposed = prior(6,arm)[-1]
            need(all(self.before(prior(s,arm)[-1],disposed) for s in (11,12,13)),
                 'disposal before shutdown report')
        for finish in [e for e in states if e['d']['phase'] == 7]:
            rebuilds = prior(7,finish)
            # BEGIN retry/returning exec need no engine reconstruction.
            needs_reset = any(same(a,finish) and self.before(a,finish) for a in arms)
            child = any(c['k'] == 'bootstrap' and c['d']['ki'] == finish['d']['ki'] and
                        self.before(c,finish) for c in self.order)
            if needs_reset or child:
                need(len(rebuilds) == 1, 'FINISH missing runtime rebuild')
                rebuilt = rebuilds[0]
                restored = prior(14,rebuilt)
                need(len({e['d']['slot'] for e in restored}) == len(restored), 'duplicate restored slot')
                need(all(e['d']['generation'] == rebuilt['d']['generation'] for e in restored),
                     'stale restored generation')
                need(len(restored) == rebuilt['d']['detail'] > 0, 'partial restored source IDs')
                for source in restored:
                    constructors = [c for c in self.order if c['k'] == 'bootstrap' and
                                    c['d']['ki'] == source['d']['ki'] and self.before(c,source)]
                    saved = [e for e in rows if e['d']['stage'] == 1 and
                             e['d']['slot'] == source['d']['slot'] and self.before(e,source) and
                             (same(e,source) or any(
                                 (e['p'],e['b'],e['i'],e['d']['epoch']) ==
                                 (c['p'],c['b'],c['i'],c['d']['epoch']) and self.before(e,c)
                                 for c in constructors))]
                    need(any(e['d']['detail'] == source['d']['detail'] for e in saved),
                         'restored source ID differs from saved continuation')
                    for stage in (15,16):
                        need(any(x['d']['slot'] == source['d']['slot'] and
                                 x['d']['generation'] == rebuilt['d']['generation'] and x['d']['detail'] == 7
                                 for x in prior(stage,rebuilt)), 'missing restored policy/CPUID/AUX')

    def cell_products(self, name):
        """Required products at the retiring-generation cut, before disposal/ARM.

        Products must be gone at native fork. A product flag alone proves nothing;
        require the same kernel image/epoch's actual cancellation/join/zero handles.
        """
        index = next(i for i,c in enumerate(fixtures.CELLS,1) if c.name == name)
        starts = [e for e in self.order if e['k'] == 'cell' and e['d'] == dict(cell=index,phase=1)]
        ends = [e for e in self.order if e['k'] == 'cell' and e['d'] == dict(cell=index,phase=2)]
        arms = [a for a in self.order if a['k'] == 'state' and a['d']['phase'] == 5 and
                any(all(s[n] == a[n] == end[n] for n in ('p','b','i')) and
                    self.before(s,a) and self.before(a,end) for s in starts for end in ends)]
        if not arms:
            return False
        for arm in arms:
            def rows(stage):
                return [e for e in self.order if e['k'] == 'runtime' and e['d']['stage'] == stage and
                        all(e[n] == arm[n] for n in ('p','b','i')) and
                        all(e['d'][n] == arm['d'][n] for n in ('ki','epoch')) and self.before(e,arm)]
            products = rows(22)
            need(len(products) == 1, 'missing/duplicate required compiler product phases for ' + name)
            product = products[0]
            need(any(all(s[n] == arm[n] for n in ('p','b','i')) and self.before(s,product)
                     for s in starts), 'compiler products precede cell ' + name)
            serials = set()
            for stage, count in ((11,1),(12,1),(13,0)):
                reports = rows(stage)
                need(len(reports) == 1 and reports[0]['d']['generation'] > 0 and
                     reports[0]['d']['detail'] == count and self.before(product,reports[0]),
                     'compiler product phases lack bound shutdown for ' + name)
                serials.add(reports[0]['d']['generation'])
            need(len(serials) == 1, 'compiler product shutdown generation mismatch for ' + name)
        return True

    def cell_window(self, name):
        index = next(i for i,c in enumerate(fixtures.CELLS,1) if c.name == name)
        starts = [e for e in self.order if e['k'] == 'cell' and e['d'] == dict(cell=index,phase=1)]
        ends = [e for e in self.order if e['k'] == 'cell' and e['d'] == dict(cell=index,phase=2)]
        need(len(starts) == len(ends) == 1 and self.before(starts[0],ends[0]),
             'missing/duplicate cell boundary for ' + name)
        start, end = starts[0], ends[0]
        def inside(e):
            return all(e[n] == start[n] for n in ('p','b','i')) and self.before(start,e) and self.before(e,end)
        return start, end, [e for e in self.order if inside(e)]

    def cell_host_atfork(self, name):
        _, _, rows = self.cell_window(name)
        arms = [e for e in rows if e['k'] == 'state' and e['d']['phase'] == 5]
        need(len(arms) == 1, 'dedicated host fork boundary missing/duplicate')
        arm = arms[0]
        for role in (1,2):
            # The child has a fresh PID/image and explicit spawn ancestry.
            callbacks = [e for e in self.order if e['k'] == 'runtime' and e['d']['stage'] == 24 and
                         e['d']['generation'] == role and self.before(arm,e) and
                         ((role == 1 and e in rows and
                           all(e['d'][n] == arm['d'][n] for n in ('ki','epoch'))) or
                          (role == 2 and any(c['k'] == 'bootstrap' and
                           all(c[n] == arm[n] for n in ('p','b','i')) and self.before(arm,c) and
                           self.before(c,e) and all(c['d'][n] == e['d'][n] for n in ('ki','epoch')) and
                           any(s['k'] == 'spawn' and s['d'] == dict(child=e['p'],birth=e['b']) and
                               self.before(c,s) and self.before(s,e) for s in rows)
                           for c in rows)))]
            need(len(callbacks) == 1, 'missing/duplicate host atfork side ' + str(role))
            callback = callbacks[0]
            activity = [e for e in self.order if e['k'] == 'runtime' and e['d']['stage'] == 25 and
                        e['d']['generation'] == role and self.before(callback,e) and
                        all(e[n] == callback[n] for n in ('p','b','i')) and
                        all(e['d'][n] == callback['d'][n] for n in ('ki','epoch'))]
            need(len(activity) == 1, 'missing/duplicate renewed host pthread/allocator side ' + str(role))
            need(any(e['k'] == 'state' and e['d']['phase'] == 7 and
                     all(e[n] == callback[n] for n in ('p','b','i')) and
                     all(e['d'][n] == callback['d'][n] for n in ('ki','epoch')) and
                     self.before(callback,e) and self.before(e,activity[0]) for e in self.order),
                 'host activity before FINISH')

    def cell_continuity(self, name):
        _, _, rows = self.cell_window(name)
        arms = [e for e in rows if e['k'] == 'state' and e['d']['phase'] == 5]
        need(len(arms) == 1, 'dedicated632 fork boundary missing/duplicate')
        arm = arms[0]
        before = [e for e in rows if e['k'] == 'held' and self.before(e,arm)]
        after = [e for e in rows if e['k'] == 'held' and self.before(arm,e)]
        pairs = [(a,b) for a in before for b in after if a['d'] == b['d']]
        need(pairs, 'missing parent632 snapshot continuity across fork')
        snapshot, _ = pairs[0]
        resumes = [e for e in rows if e['k'] == 'resume' and
                   e['d'] == dict(request=snapshot['d']['request'], target=snapshot['d']['target']) and
                   all(self.before(h,e) for h in after)]
        need(len(resumes) == 1, 'missing/duplicate original633 release')
        resume = resumes[0]
        completed = []
        for stage in (4,5):
            completions = [e for e in rows if e['k'] == 'runtime' and e['d']['stage'] == stage and
                           e['t'] == snapshot['d']['target']]
            need(len(completions) == 1 and self.before(resume,completions[0]),
                 'original held read completed/imported before633 or more than once')
            completed.append(completions[0])
        ready, imported = completed
        need(self.before(ready,imported) and all(ready['d'][n] == imported['d'][n]
             for n in ('ki','epoch','generation','slot')) and any(
             e['k'] == 'runtime' and e['d']['stage'] == 7 and self.before(arm,e) and
             self.before(e,ready) and e['d']['generation'] == ready['d']['generation']
             for e in rows), 'held read completion differs from rebuilt continuation')

    def cell_guard(self, name):
        index = next(i for i,c in enumerate(fixtures.CELLS,1) if c.name == name)
        for start in self.order:
            if start['k'] != 'cell' or start['d'] != dict(cell=index,phase=1):
                continue
            for end in self.order:
                if end['k'] != 'cell' or end['d'] != dict(cell=index,phase=2):
                    continue
                if any(e['k'] == 'runtime' and e['d']['stage'] == 21 and e['d']['detail'] == 1 and
                       (e['p'],e['b'],e['i']) == (start['p'],start['b'],start['i']) and
                       e['d']['generation'] & 2 and e['d']['slot'] > 0 and
                       self.before(start,e) and self.before(e,end) for e in self.order):
                    return True
        return False

    def cell_tier(self, name):
        index = next(i for i,c in enumerate(fixtures.CELLS,1) if c.name == name)
        starts = [e for e in self.order if e['k'] == 'cell' and e['d'] == dict(cell=index,phase=1)]
        ends = [e for e in self.order if e['k'] == 'cell' and e['d'] == dict(cell=index,phase=2)]
        tier = self.header['tier']
        for start in starts:
            for end in ends:
                if not self.before(start,end):
                    continue
                if tier == 'block':
                    # Every actual fork/exec/wait exit must bind its own engine
                    # path. A fault/interruption elsewhere in the cell cannot
                    # stand in for the path that reached the lifecycle call.
                    spawns = [e for e in self.order if e['k'] == 'spawn' and
                              self.before(start,e) and self.before(e,end)]
                    boundaries = [e for e in self.order if e['k'] == 'runtime' and
                                  e['d']['stage'] == 10 and self.before(start,e) and
                                  (self.before(e,end) or (e['p'] != start['p'] and
                                   any(self.before(s,e) for s in spawns)))]
                    admissions = [e for e in self.order if e['k'] == 'state' and
                                  e['d']['phase'] == 2 and self.before(start,e) and self.before(e,end)]
                    preceding = [max((b for b in boundaries if self.before(b,a) and
                                     all(b[n] == a[n] for n in ('p','b','i','t'))),
                                     key=lambda b:b['q'],default=None) for a in admissions]
                    if (boundaries and all(self.syscall_exit_bound(e, 2) for e in boundaries) and
                        all(b is not None and b['d']['generation'] in (2,251,59) for b in preceding) and
                        len({identity(b) for b in preceding if b is not None}) == len(admissions)):
                        return True
                    continue
                rows = [e for e in self.order if e['k'] == 'runtime' and e['d']['stage'] == 19
                        and (e['p'],e['b'],e['i']) == (start['p'],start['b'],start['i'])
                        and self.before(start,e) and self.before(e,end)]
                for row in rows:
                    d = row['d']
                    path = d['generation'] & 255
                    caller = (d['generation'] >> 16) & 255 if path == 4 else path
                    if ((tier == 'interpreter' and caller == 1) or
                        (tier == 'block' and caller == 2) or
                        (tier == 'chain' and caller == 2 and d['slot'] == 1) or
                        (tier == 'region' and caller == 3) or
                        (tier == 'helper' and path == 4) or
                        (tier == 'background' and caller in (2,3) and any(
                            w['k'] == 'runtime' and w['d']['stage'] == 11 and w['d']['detail'] > 0
                            and self.before(start,w) and self.before(w,end) for w in self.order))):
                        return True
        return False

    def syscall_exit_bound(self, boundary, path):
        # Immediate prior runtime row on this dispatcher, same K image/epoch,
        # guest call and validated instruction-to-resume RIP span. The runtime
        # checked the length in stage10 detail covers only legacy prefixes plus
        # one SYSCALL. Zero means no qualifying path, including old captures.
        # Syscall evidence records no chain_link. A prior run cannot be reused.
        rows = [e for e in self.order if e['k'] == 'runtime' and
                all(e[n] == boundary[n] for n in ('p','b','i','t')) and self.before(e,boundary)]
        if not rows:
            return False
        e = max(rows, key=lambda row: row['q'])
        d, b = e['d'], boundary['d']
        return (d['stage'] == 19 and d['generation'] == path and
                d['slot'] == (SYSCALL_EXIT_PATH | b['generation']) and
                2 <= b['detail'] <= 15 and d['detail'] + b['detail'] == b['slot'] and
                all(d[n] == b[n] for n in ('ki','epoch')))

    def validate_transaction(self, events):
        def prior(kind, target):
            return [e for e in events if e['k'] == kind and self.before(e, target)]
        def one(kind, target):
            found = prior(kind, target)
            need(len(found) == 1, 'missing/duplicate causal ' + kind)
            return found[0]['d']
        for e in events:
            d, k = e['d'], e['k']
            if k == 'arm':
                members = one('members', e)['members']
                need(d['members'] == members, 'wrong frozen participant set')
                disposed = one('disposed', e)
                need(not any(disposed[n] for n in ('owners', 'tokens', 'builds', 'workers')), 'early ARM/old owners')
                worker = one('worker', e)
                need(worker['joined'] == 1 and not any(worker[n] for n in ('queued', 'inflight', 'done')), 'missing worker join/disposal')
                frozen = one('freeze', e)
                need(frozen['tokens'] == frozen['builds'] == 0, 'partial token/build freeze')
                for tid, generation in members:
                    snapshots = [x for x in prior('snapshot', e) if x['t'] == tid and x['d']['generation'] == generation]
                    need(len(snapshots) == 1 and snapshots[0]['d']['continuation'] > 0, 'missing member continuation')
                    need(any(x['d']['slot'] == snapshots[0]['d']['slot'] and self.before(snapshots[0], x)
                             for x in prior('lease-release', e)), 'missing lease release')
                for guard in prior('guard-enter', e):
                    need(any(x['d']['guard'] == guard['d']['guard'] and self.before(guard, x)
                             for x in prior('guard-release', e)), 'live compiler guard at ARM')
            elif k == 'consume':
                one('arm', e)
                approval = one('approval', e)
                need(approval['generation'] == d['approval'] and not prior('consume', e), 'inherited/duplicate approval')
            elif k == 'finish':
                rebuild = one('rebuild', e)
                need(rebuild['role'] == d['role'] and rebuild['generation'] > 0 and rebuild['slots'] > 0,
                     'FINISH before independent rebuild/rebind')
            elif k == 'progress':
                need(one('finish', e)['role'] == d['role'], 'guest continuation before FINISH')
            elif k == 'import':
                need(any(x['d']['slot'] == d['slot'] and x['d']['continuation'] == d['continuation']
                         for x in prior('completion', e)), 'stale/replayed completion')


def verdict(text, image, expected, *, private_details=None, native_checks=None, cell_name=None):
    selected = [cell for cell in fixtures.CELLS if cell.image == image and
                list(cell.arguments) == expected.get('arguments', []) and
                (cell_name is None or cell.name == cell_name)]
    if image == 'thread_suspend' or (selected and not any(
            fixtures.requirements(cell, expected.get('tier')) for cell in selected)):
        return None, fixtures.DEFERRED
    try:
        c = Capture(text, expected, private_details=private_details)
        need(c.header['image'] == image, 'selected image')
        markers = [fixtures.parse_marker(line) for line in c.seal['stdout'].splitlines() if line.startswith('M3T3 ')]
        cells = {cell.name for cell in fixtures.CELLS if cell.image == image and list(cell.arguments) == c.header['arguments']}
        need(cells and all((name, 'begin') in markers and (name, 'pass') in markers for name in cells),
             'missing fixture assertions')
        if cell_name is not None:
            need(cell_name in cells, 'unselected cell')
            cells = {cell_name}
        for cell in fixtures.CELLS:
            if cell.name not in cells:
                continue
            required = fixtures.requirements(cell, c.header['tier'])
            if not required:
                continue
            if 'execution' in required and not c.cell_tier(cell.name):
                c.gaps.append('executed ' + c.header['tier'] + ' path missing for ' + cell.name)
            if 'products' in required:
                need(c.cell_products(cell.name), 'compiler product fork boundary not observed for ' + cell.name)
            if 'host-atfork' in required:
                c.cell_host_atfork(cell.name)
            if '632-continuity' in required:
                c.cell_continuity(cell.name)
        if private_details is not None:
            private_details.append(repr({'resources': c.seal, 'aggregates': c.aggregates, 'gaps': c.gaps}))
        if c.gaps:
            return None, 'M3t-3 NOT EXERCISED: ' + '; '.join(c.gaps)
        return True, 'M3t-3 PASS: required core evidence validated'
    except (ValueError, KeyError, TypeError, IndexError) as exc:
        if private_details is not None:
            private_details.append(repr(exc))
        return False, 'M3t-3 FAIL: ' + (str(exc) if isinstance(exc, EvidenceError) else 'malformed private capture')


def command(image, tier, header, arguments=()):
    need(image in fixtures.DESTINATIONS and tier in fixtures.ALL_TIERS, 'controlled image/tier')
    need(len(arguments) <= 1 and all(re.fullmatch('[a-z-]+', a) for a in arguments), 'fixture argument selection')
    stable = {k: header[k] for k in ('source', 'pin', 'fixtures', 'observer', 'artifacts', 'public_plan')}
    stable.update(image=image, tier=tier, arguments=list(arguments))
    check = ''
    for name, path in (('runtime', '/root/orbis/orbis-xlate'),
                       ('libkernel', '/root/title/system/common/lib/libkernel.sprx')):
        digest = header.get('binaries', {}).get(name)
        if digest is not None:
            need(HASH.fullmatch(digest), 'staged binary digest')
            check += f'test "$(sha256 -q {path})" = {digest} || exit 1\n'
    if arguments == ('postcommit',):
        digest = hashlib.sha256(fixtures.INVALID_CONTENT).hexdigest()
        check += f'test "$(sha256 -q /root/orbis/xlate_fork_invalid)" = {digest} || exit 1\n'
    for name, digest in {**header['artifacts'], **header.get('plumbing', {})}.items():
        need(name in fixtures.DESTINATIONS or name in ('m3t3-observer.d','m3t3-run.sh','m3t3_reaper'), 'staged artifact name')
        need(HASH.fullmatch(digest), 'staged artifact digest')
        check += f'test "$(sha256 -q /root/orbis/{name})" = {digest} || exit 1\n'
    if image == fixtures.PUBLIC_IMAGE:
        need(HASH.fullmatch(header['public_delta']), 'unbound public stub delta')
        check += 'test "$(sha256 -q m3t3-public.delta)" = ' + shlex.quote(header['public_delta']) + ' || exit 1\n'
    return ('cd /root/orbis || exit 1\n. ./m3t3-run.sh || exit 1\n' + check +
            f'm3_main {shlex.quote(image)} {tier} {shlex.quote(json.dumps(stable, separators=(",", ":")))} ' +
            shlex.quote(arguments[0] if arguments else '') + '\n')


def source_hash():
    root = Path(__file__).resolve().parents[2]
    names = subprocess.check_output(['git', '-C', str(root), 'ls-files', '--cached', '--others',
                                     '--exclude-standard', '-z', '--',
                                     'kernel', 'runtime', 'tests/orbis', 'contracts', 'tools/pins']).split(b'\0')
    h = hashlib.sha256()
    for name in sorted(set(n for n in names if n)):
        path = root / name.decode()
        if path.is_file():
            h.update(name + b'\0' + path.read_bytes())
    # New H files are independently covered by the observer bundle and F's
    # complete fixture inventory. Include native ownership plumbing too.
    h.update(root.joinpath('tests/orbis/images/m3t3_reaper.c').read_bytes())
    return h.hexdigest()


def binary_hashes(out):
    """Bind the runtime and title library, including an absent title library."""
    extra = Path(out) / 'extra'
    library = extra / 'root/title/system/common/lib/libkernel.sprx'
    return {'runtime': hashlib.sha256((extra/'root/orbis/orbis-xlate').read_bytes()).hexdigest(),
            'libkernel': hashlib.sha256(library.read_bytes()).hexdigest() if library.is_file() else None}


def validate_binding(out, evidence, *, public_delta=None):
    """Reject stale sources, payloads or private deltas before image/VM use."""
    root = Path(__file__).resolve().parents[2]
    out = Path(out).resolve()
    need(not out.is_relative_to(root), 'private destination under repository')
    need(evidence.get('observer') == bundle_hash() and evidence.get('source') == source_hash(),
         'stale M3t-3 observer/source manifest')
    need(evidence.get('pin') == hashlib.sha256((root/'tools/pins').read_bytes()).hexdigest(),
         'stale M3t-3 pin')
    guest = out / 'extra/root/orbis'
    need(evidence.get('binaries') == binary_hashes(out), 'stale runtime/libkernel identity')
    f = json.loads((out/'payloads.json').read_text())['m3t3_fixtures']
    artifacts = {name: row['sha256'] for name, row in f['destinations'].items()
                 if name in fixtures.CORE_ARTIFACTS and row['sha256']}
    need(f['xi_version'] == 5 and f['observer_sha256'] == bundle_hash(), 'stale fixture/observer bundle')
    need(evidence.get('artifacts') == artifacts, 'stale fixture inventory')
    need(evidence.get('fixtures') == hashlib.sha256((guest/'m3t3-fixtures.json').read_bytes()).hexdigest(),
         'stale fixture manifest')
    need(set(evidence.get('plumbing', {})) == {'m3t3-observer.d', 'm3t3-run.sh', 'm3t3_reaper'},
         'missing observer plumbing')
    for name, digest in {**artifacts, **evidence['plumbing']}.items():
        need(hashlib.sha256((guest/name).read_bytes()).hexdigest() == digest, 'stale fixture artifact')
    for source, staged in (('observer.d', 'm3t3-observer.d'), ('run.sh', 'm3t3-run.sh')):
        need((guest/staged).read_bytes() == (root/'tests/orbis/m3t3'/source).read_bytes(), 'stale observer plumbing')
    need(HASH.fullmatch(evidence.get('public_plan', '')), 'invalid public plan identity')
    if evidence['public_plan'] != '0'*64:
        delta = (guest/'m3t3-public.delta').read_bytes() if public_delta is None else public_delta
        need(evidence.get('public_delta') == hashlib.sha256(delta).hexdigest(),
             'stale private public delta')


def prepare(out, public_plan=None):
    """Bind an existing private payload directory. No builds or VM launch."""
    root = Path(__file__).resolve().parents[2]
    out = Path(out).resolve()
    need(not out.is_relative_to(root), 'private destination under repository')
    payloads_path = out / 'payloads.json'
    payloads = json.loads(payloads_path.read_text())
    f = payloads['m3t3_fixtures']
    need(f['xi_version'] == 5 and f['observer_sha256'] == bundle_hash(), 'stale fixture/observer bundle')
    artifacts = {name: row['sha256'] for name, row in f['destinations'].items()
                 if name in fixtures.CORE_ARTIFACTS and row['sha256']}
    guest = out / 'extra/root/orbis'
    for name, digest in artifacts.items():
        need(hashlib.sha256((guest/name).read_bytes()).hexdigest() == digest, 'stale fixture artifact')
    base = {'source': source_hash(), 'pin': hashlib.sha256((root/'tools/pins').read_bytes()).hexdigest(),
            'fixtures': hashlib.sha256((guest/'m3t3-fixtures.json').read_bytes()).hexdigest(),
            'observer': bundle_hash(), 'artifacts': artifacts, 'public_plan': '0'*64,
            'binaries': binary_hashes(out)}
    base['plumbing'] = {name: hashlib.sha256((guest/name).read_bytes()).hexdigest()
                        for name in ('m3t3-observer.d','m3t3-run.sh','m3t3_reaper')}
    for source, staged in (('observer.d','m3t3-observer.d'),('run.sh','m3t3-run.sh')):
        need((guest/staged).read_bytes() == (root/'tests/orbis/m3t3'/source).read_bytes(), 'stale observer plumbing')
    if public_plan:
        plan = json.loads(Path(public_plan).read_text())
        need(plan['route'] == 'RAW_LIBKERNEL_STUB_NO_PUBLIC_FORK' and type(plan['fork_delta']) is int,
             'private public-stub plan')
        # The loaded title library is selected by existing private firmware
        # staging. Require its exact image identity, never libkernel_sys.
        library = out / 'extra/root/title/system/common/lib/libkernel.sprx'
        need(library.is_file() and hashlib.sha256(library.read_bytes()).hexdigest() == plan['library_sha256'],
             'staged title libkernel identity differs from public-stub plan')
        (guest/'m3t3-public.delta').write_text(str(plan['fork_delta']) + '\n')
        (guest/'m3t3-public.delta').chmod(0o600)
        base['public_plan'] = hashlib.sha256(Path(public_plan).read_bytes()).hexdigest()
        base['public_delta'] = hashlib.sha256((guest/'m3t3-public.delta').read_bytes()).hexdigest()
    path = out / 'm3t3-evidence.json'
    path.write_text(json.dumps(base, indent=2) + '\n'); path.chmod(0o600)
    return path


if __name__ == '__main__':
    import argparse
    ap = argparse.ArgumentParser(description='Bind existing private M3t-3 fixtures; no build or VM')
    ap.add_argument('--out', required=True)
    ap.add_argument('--public-plan')
    a = ap.parse_args()
    print(prepare(a.out, a.public_plan))
