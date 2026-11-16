#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Decode private A2/native replays into field differences; never run a guest.

JSON on stdout contains private authored-capture values. Redirect it to private
storage. This is a diagnostic, never a verdict or a trace-rewriting operation.
"""
import argparse
from collections import defaultdict
from difflib import SequenceMatcher
import json
from pathlib import Path
import struct

import capture_transport
import xlate_trace as xl
import m3t2_observer

AUX_NAMES = {3: 'PHDR', 4: 'PHENT', 5: 'PHNUM', 6: 'PAGESZ', 7: 'BASE',
             8: 'FLAGS', 9: 'ENTRY', 15: 'EXECPATH', 16: 'CANARY', 17: 'CANARYLEN',
             18: 'OSRELDATE', 19: 'NCPUS', 20: 'PAGESIZES', 21: 'PAGESIZESLEN',
             22: 'TIMEKEEP', 23: 'STACKPROT', 24: 'EHDRFLAGS', 25: 'HWCAP',
             26: 'HWCAP2', 27: 'BSDFLAGS', 28: 'ARGC', 29: 'ARGV', 30: 'ENVC',
             31: 'ENVV', 32: 'PS_STRINGS', 34: 'FXRNG', 35: 'USRSTACKBASE',
             36: 'USRSTACKLIM'}
REGISTERS = 'rax rcx rdx rbx rsp rbp rsi rdi r8 r9 r10 r11 r12 r13 r14 r15 flags df'.split()


def delta(field, native, translated, **where):
    row = dict(field=field, native=native, translated=translated, **where)
    if isinstance(native, int) and isinstance(translated, int):
        row['delta'] = translated - native
    return row


def auxv(run):
    """xlate_auxv: argc, NUL-terminated argv[0], aux pairs, trailing selfcheck."""
    data = run.stdout
    argc, = struct.unpack_from('<Q', data)
    end = data.index(b'\0', 8) + 1
    result = {'argc': argc, 'argv0': data[8:end].decode('ascii')}
    types = []
    while end + 16 <= len(data):
        tag, value = struct.unpack_from('<QQ', data, end)
        end += 16
        types.append(tag)
        if tag == 0:
            break
        name = 'AT_' + AUX_NAMES.get(tag, str(tag))
        if name in result:
            raise ValueError('duplicate aux type')
        result[name] = value
    else:
        raise ValueError('missing AT_NULL')
    result['order'] = types
    result['selfcheck'] = data[end:].hex()
    return result


def stdout_fields(run):
    if run.fixture == 'xlate_auxv':
        return auxv(run)
    if run.fixture == 'xlate_sig':
        if len(run.stdout) != 4216:
            raise ValueError('incomplete xlate_sig output')
        result = {}
        for n in range(128):
            handler, flags, *mask = struct.unpack_from('<QI4I', run.stdout, n * 32)
            result.update({f'action[{n+1}].handler': handler, f'action[{n+1}].flags': flags,
                           **{f'action[{n+1}].mask[{i}]': v for i, v in enumerate(mask)},
                           f'action[{n+1}].padding': struct.unpack_from('<I', run.stdout, n*32+28)[0]})
        for offset, size, name in ((4096, 16, 'oldmask'), (4112, 24, 'oldstack'),
                                   (4136, 64, 'queried'), (4200, 16, 'blocked')):
            for i in range(0, size, 4):
                result[f'{name}.u32[{i//4}]'] = struct.unpack_from('<I', run.stdout, offset+i)[0]
        return result
    if run.fixture == 'xlate_regs':
        result = {'message': run.stdout[:20].hex()}
        for slot in range(11):
            values = struct.unpack_from('<18Q', run.stdout, 20+144*slot)
            result.update({f'record[{slot}].{name}': value for name, value in zip(REGISTERS, values)})
        return result
    return {'bytes': run.stdout.hex()}


def states(run):
    result = {}
    records = xl._m3_records(run)
    for tid, rows in records.items():
        for row in rows:
            if row[3] != 'state':
                continue
            stage, event, values = xl._m3_state(row[4:], (1 << 64)-1)
            key = (*row[1:3], stage, event)
            # Identity handling is diagnostic only. Retain all raw state words;
            # the actual verdict also validates same-run self-signal provenance.
            result[key] = dict(zip((*xl.M3_STATE_FIELDS, 'fpstate', 'ymm'), values))
    return result


def mapping_differences(native, translated, **where):
    return [delta(k, native.get(k), translated.get(k), **where)
            for k in sorted(native.keys() | translated.keys()) if native.get(k) != translated.get(k)]


def streams(native, translated):
    def label(row):
        event, fields = row
        return event, fields[0] if event in ('entry', 'return', 'idout', 'idin', 'idwrite') else ''
    def fields(row):
        event, values = row
        if event == 'entry':
            names = ('syscall', *(f'arg{i}' for i in range(6)))
        elif event == 'return':
            names = ('syscall', 'retval0', 'retval1', 'errno')
        elif event == 'signal':
            names = ('signo', 'code', 'trapno', 'addr')
        else:
            names = tuple(f'word{i}' for i in range(len(values)))
        return dict(zip(names, values))
    result = []
    # Use the existing comparator's reviewed PID/TID/retval1 rules. Keep raw
    # host signals here as well: the diagnostic must expose their EC/trapno.
    get = xl._sony_signature if native.fixture in xl.M3_IMAGES else xl._signature
    ns, ts = get(native)[2], get(translated)[2]
    for tid in sorted(ns.keys() | ts.keys()):
        n, t = ns.get(tid, []), ts.get(tid, [])
        matcher = SequenceMatcher(a=list(map(label, n)), b=list(map(label, t)), autojunk=False)
        for op, a, b, c, d in matcher.get_opcodes():
            if op == 'equal':
                for i, j in zip(range(a, b), range(c, d)):
                    result.extend(mapping_differences(fields(n[i]), fields(t[j]),
                                  thread=tid, native_record=i, translated_record=j, event=label(n[i])))
            else:
                result.append(delta('records', n[a:b], t[c:d], thread=tid,
                                    native_record=a, translated_record=c))
    return result


def compare(native, translated):
    result = {'status': [] if native.status == translated.status else
              [delta('status', native.status, translated.status)],
              'stdout': mapping_differences(stdout_fields(native), stdout_fields(translated)),
              'stream': streams(native, translated), 'state': []}
    if native.fixture in xl.M3_IMAGES:
        ns, ts = states(native), states(translated)
        for cell in sorted(ns.keys() | ts.keys()):
            result['state'].extend(mapping_differences(ns.get(cell, {}), ts.get(cell, {}), boundary=cell))
    return result


def suspend_requests(text):
    """Describe actual freezes/reads, including non-REP precondition misses."""
    capture = m3t2_observer.Capture(text)
    requests = defaultdict(lambda: dict(copies=0, returns634=0))
    for event in capture.order:
        if 'req' not in event.data or not event.data['req']:
            continue
        r = requests[event.data['req']]
        if event.kind == 'ready':
            r.update(ready=True, source=event.data['source'])
            blob = bytes.fromhex(event.data['blob']) if isinstance(event.data['blob'], str) else event.data['blob']
            r.update({name: struct.unpack_from('<Q', blob, m3t2_observer.UC[name])[0]
                      for name in ('rip', 'rcx', 'rsi', 'rdi', 'rdx')})
        elif event.kind == 'copy' and event.data['rc'] == 0:
            r['copies'] += 1
        elif event.kind == 'result' and event.data['op'] == 634 and event.data['rc'] == 0:
            r['returns634'] += 1
    return dict(requests)


def diagnose(run_dir, archive):
    run_dir = Path(run_dir)
    saved = json.loads(Path(archive).read_text())
    result = []
    for row in json.loads((run_dir / 'arm64-plan.json').read_text()):
        image = row['image']
        path = run_dir / f"capture-{row['id']}.txt"
        if not path.is_file():
            continue
        body = path.read_text()
        if row['group'] == 'm3t2' and image == 'xlate_suspend_rep':
            result.append(dict(step=row['id'], image=image, mode=row['tier'], requests=suspend_requests(body)))
        if row['group'] not in ('xlate', 'm3t1') or image not in saved['captures']:
            continue
        baseline = capture_transport.decode(saved['captures'][image]).decode('utf-8')
        _, natives, errors = xl._parse(baseline)
        _, translated, failures = xl._parse(body, arch='arm64')
        if errors or failures:
            raise ValueError('malformed replay/capture')
        native = natives[image, 'native1']
        for (name, mode), leg in translated.items():
            if name == image:
                diff = compare(native, leg)
                if any(diff.values()):
                    result.append(dict(step=row['id'], image=image, mode=mode, differences=diff))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run', type=Path, required=True)
    parser.add_argument('--oracle', type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(diagnose(args.run, args.oracle), indent=2))


if __name__ == '__main__':
    main()
