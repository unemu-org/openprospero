#!/usr/bin/env python3
"""Summarize a private S27 title file/klog. Never print IDs or raw buffers."""
import argparse
from collections import Counter, defaultdict
from pathlib import Path
import re
import sys

PHASES = ('initial_neutral', 'unplug', 'wired_neutral', 'cross', 'circle', 'dpad_up',
          'dpad_right', 'dpad_down', 'dpad_left', 'ps', 'reconnect', 'idle', 'late_reader')
BUTTON_PHASES = PHASES[3:10]

def spans(offsets):
    ranges = []
    for x in sorted(offsets):
        if ranges and ranges[-1][1] == x:
            ranges[-1][1] = x + 1
        else:
            ranges.append([x, x + 1])
    return ','.join(f'[{a},{b})' for a, b in ranges) or 'none'

def read_records(text):
    rows, errors = [], []
    begins = ends = 0
    stamps = []
    previous = -1
    seen_seq = set()
    for number, line in enumerate(text.splitlines(), 1):
        if 'run.begin s27_pad_probe' in line:
            begins += 1
        if 'run.end s27_pad_probe' in line:
            ends += 1
        if 'stamp ' in line:
            stamps.append(line[line.index('stamp '):])
        if 'sce.s27 ' not in line:
            continue
        try:
            words = line.split('sce.s27 ', 1)[1].split()
            if len(words) % 2:
                raise ValueError('odd record fields or truncated line')
            r = dict(zip(words[::2], words[1::2]))
            if len(r) * 2 != len(words):
                raise ValueError('duplicate record keys')
            if not {'t_us', 'phase', 'stage'} <= r.keys() or not ('op' in r or 'event' in r):
                raise ValueError('missing record fields')
            if 'event' in r and r['event'] not in ('availability', 'sdk_layout', 'wallclock', 'usb_count', 'usb_path') and 'detail' not in r:
                raise ValueError('missing event detail')
            event_fields = {'availability': ('name', 'present'), 'usb_count': ('count',)}
            if not set(event_fields.get(r.get('event'), ())) <= r.keys():
                raise ValueError('missing event fields')
            for key in ('t_us', 'start_us', 'seq', 'rc', 'errno', 'generation',
                        'fill', 'size', 'changed', 'first', 'end', 'guard',
                        'final_seq', 'operation_count', 'count'):
                if key in r:
                    r[key] = int(r[key])
            if 'op' in r:
                for key in ('start_us', 'phase', 'stage', 'seq', 'rc', 'errno', 'cf'):
                    if key not in r:
                        raise ValueError('missing operation field: ' + key)
                if r['start_us'] > r['t_us'] or r['cf'] not in ('na', '0', '1'):
                    raise ValueError('invalid time/status channel')
            if r.get('event') == 'sdk_layout':
                for key in ('buttons', 'connected', 'timestamp', 'count', 'info_connection', 'info_connected'):
                    r[key] = int(r[key])
            if r['t_us'] < previous:
                raise ValueError('nonmonotonic timestamp (mixed launches?)')
            previous = r['t_us']
            if 'seq' in r:
                if r['seq'] in seen_seq:
                    raise ValueError('duplicate sequence (do not concatenate file and klog)')
                seen_seq.add(r['seq'])
            if 'data' in r:
                if not {'fill', 'size', 'changed', 'first', 'end', 'guard'} <= r.keys():
                    raise ValueError('missing buffer fields')
                data = bytes.fromhex(r['data'])
                if len(data) != r['size'] or not 0 < len(data) <= 512:
                    raise ValueError('output size mismatch')
                changed = {i for i, v in enumerate(data) if v != r['fill']}
                if len(changed) != r['changed'] or min(changed, default=len(data)) != r['first'] or max(changed, default=-1)+1 != r['end']:
                    raise ValueError('extent metadata mismatch')
                r['bytes'], r['offsets'] = data, changed
            elif 'guard' in r or 'fill' in r:
                raise ValueError('missing buffer data')
            if begins != 1 or ends:
                raise ValueError('record outside run begin/end')
            rows.append(r)
        except (ValueError, KeyError) as e:
            errors.append(f'line {number}: {e}')
    if begins != 1 or ends != 1:
        errors.append(f'expected one begin/end, found {begins}/{ends}')
    if ends == 0:
        errors.append('finalization unconfirmed: run.end is a post-close klog receipt, absent from the result file')
    if not any(re.search(r'\btitle TMPS10060\s*$', s) and
               re.search(r'\bpackage IV0000-TMPS10060_00-OPS27PADPROBE000\.pkg\s', s) for s in stamps):
        errors.append('missing installed-title/package stamp')
    if not any('firmware ' in s and '0x1100' in s.lower() and re.search(r'rc (?:0|0x0)\b', s) for s in stamps):
        errors.append('missing successful 11.00 firmware stamp')
    completions = [r for r in rows if r.get('event') == 'complete']
    if len(completions) != 1 or not rows or rows[-1] is not completions[0]:
        errors.append('expected one final measurement checkpoint after cleanup')
    else:
        final = completions[0]
        count = final.get('operation_count', 0)
        if (count <= 0 or final.get('final_seq') != count or
                count != len(seen_seq) or seen_seq != set(range(1, count + 1))):
            errors.append('final operation count/sequence mismatch')
    if not seen_seq or sorted(seen_seq) != list(range(1, len(seen_seq) + 1)):
        errors.append('missing operation sequence records')
    return rows, errors

def validate_measurements(rows):
    """Validate phase windows and the executed subset, independently of counts.

    Counts detect lost tail records; this contract also rejects captures whose
    counters were rewritten or whose measurements were moved between windows.
    Calls may fail: the observation is required, never a successful API result.
    """
    errors = []

    def require(ok, message):
        if not ok:
            errors.append(message)

    operations = [r for r in rows if 'op' in r]
    require([r['seq'] for r in operations] == list(range(1, len(operations) + 1)),
            'operations are not in sequence order')
    # A skip is valid only when our most recent open did not supply a handle.
    pad_owned = hid_owned = False
    for r in rows:
        op = r.get('op')
        if op == 'scePadOpen':
            pad_owned = r['rc'] >= 0
        elif op == 'scePadClose':
            require(pad_owned, 'pad close without owned handle')
            pad_owned = False
        elif op == 'hid_open':
            hid_owned = r['cf'] == '0' and r['rc'] >= 0
        elif op == 'hid_close':
            require(hid_owned, 'HID close without owned descriptor')
            hid_owned = False
        elif r.get('event') == 'skip':
            if r.get('detail') == 'pad_handle_unavailable':
                require(not pad_owned, 'pad skip with owned handle')
            if r.get('detail') == 'hid_fd_unavailable':
                require(not hid_owned, 'HID skip with owned descriptor')
    require(not pad_owned and not hid_owned, 'missing owned-handle cleanup')
    setup = [r for r in operations if r['phase'] == 'setup' and r['stage'] == 'setup']
    for op, count in (('sceKernelGetSystemSwVersion', 1), ('screen_open', 1),
                      ('sceSystemServiceHideSplashScreen', 1), ('sceUserServiceInitialize', 1),
                      ('sceUserServiceGetInitialUser', 2), ('scePadInit', 1),
                      ('scePadOpen', 1), ('hid_open', 1)):
        require(sum(r['op'] == op for r in setup) == count, 'missing setup operation: ' + op)
    require(sum(r['phase'] == 'cleanup' and r['stage'] == 'cleanup' and
                r['op'] == 'sceUserServiceTerminate' for r in operations) == 1,
            'missing final UserService termination')
    for detail in ('pad_extra_getters_signature_unestablished',
                   'hid_observed_key_and_private_selector_unestablished_id0_only',
                   'mbus_signatures_and_local_subscription_unestablished_no_calls',
                   'systemservice_status_event_signatures_unestablished',
                   'usb_descriptors_backend_readonly_setup_unestablished_metadata_only',
                   'owned_syscall_trace_unavailable_public_to_raw_mapping_open'):
        require(any(r.get('event') == 'skip' and r.get('phase') == 'setup' and
                    r.get('detail') == detail for r in rows), 'missing scope skip: ' + detail)

    phase_order = ('setup', *PHASES, 'cleanup')
    positions = [phase_order.index(r['phase']) for r in rows if r.get('phase') in phase_order]
    require(len(positions) == len(rows) and positions == sorted(positions), 'invalid phase order')
    for phase in PHASES:
        group = [r for r in rows if r.get('phase') == phase]
        first_stage = 'hold' if phase in BUTTON_PHASES else 'observe'
        stages = ['arm', 'prepare', 'before']
        if phase == 'late_reader':
            stages += ['reader_pause', 'late_first']
        stages += [first_stage, 'release', 'after']
        positions = [stages.index(r['stage']) for r in group if r.get('stage') in stages]
        require(len(positions) == len(group) and positions == sorted(positions),
                phase + ': invalid stage order')

        def events(stage, event):
            return [r for r in group if r.get('stage') == stage and r.get('event') == event]

        require(len(events('arm', 'phase_ready')) == len(events('arm', 'armed')) == 1,
                phase + ': missing/duplicate arming checkpoints')
        require(len(events('prepare', 'window_begin')) == 1, phase + ': missing preparation')
        require(sum(r.get('stage') == 'prepare' and r.get('op') == 'sceUserServiceGetEvent'
                    for r in group) >= 5,
                phase + ': missing preparation user events')
        require(len(events('after', 'phase_end')) == 1 and group and
                group[-1].get('event') == 'phase_end', phase + ': missing/duplicate phase end')

        def calls(stage, op):
            return [r for r in group if r.get('stage') == stage and r.get('op') == op]

        def skipped(stage, detail):
            return any(r.get('detail') == detail for r in events(stage, 'skip'))

        def pair(stage, op, skip=None, exact=False):
            found = calls(stage, op)
            omitted = skip and skipped(stage, skip)
            require((not found and omitted) or
                    (not omitted and len(found) >= 2 and (not exact or len(found) == 2) and
                     {r.get('fill') for r in found} == {90, 165} and
                     all('bytes' in r for r in found)), phase + '/' + stage + ': missing two-fill ' + op)

        for stage in ('before', 'after'):
            pair(stage, 'scePadGetControllerInformation', 'pad_handle_unavailable', exact=True)
            pair(stage, 'sceUserServiceGetLoginUserIdList', exact=True)
            pair(stage, 'hid_battery_id0_buffer', 'hid_fd_unavailable', exact=True)
            raw = calls(stage, 'hid_battery_id0')
            buffers = calls(stage, 'hid_battery_id0_buffer')
            require(len(raw) == len(buffers) and all(
                a['cf'] in ('0', '1') and a['start_us'] == b['start_us'] and
                a['rc'] == b['rc'] and a['errno'] == b['errno']
                for a, b in zip(raw, buffers)), phase + '/' + stage + ': missing HID raw status')
            opened = calls(stage, 'opendir_dev')
            require(len(opened) == 1, phase + '/' + stage + ': missing USB directory observation')
            if opened and opened[0]['rc'] == 0:
                require(len(calls(stage, 'closedir_dev')) == 1 and
                        (len(calls(stage, 'readdir_dev_end')) == 1 or
                         skipped(stage, 'dev_directory_cap_reached')) and
                        len(events(stage, 'usb_count')) == 1,
                        phase + '/' + stage + ': incomplete USB directory observation')

        for stage in (first_stage, 'release'):
            begin, end = events(stage, 'window_begin'), events(stage, 'window_end')
            require(len(begin) == len(end) == 1, phase + '/' + stage + ': missing window boundary')
            if len(begin) == len(end) == 1:
                require(end[0]['t_us'] - begin[0]['t_us'] >= 4000000,
                        phase + '/' + stage + ': truncated observation window')
                require(all(begin[0]['t_us'] <= r['start_us'] <= r['t_us'] <= end[0]['t_us']
                            for r in group if r.get('stage') == stage and 'op' in r),
                        phase + '/' + stage + ': operation outside observation window')
            pair(stage, 'scePadReadState', 'pad_handle_unavailable')
            pair(stage, 'scePadRead', 'pad_handle_unavailable')
            require(bool(calls(stage, 'sceUserServiceGetEvent')), phase + '/' + stage + ': missing user event observation')
        if phase == 'late_reader':
            pause, first = events('reader_pause', 'window_begin'), events('late_first', 'window_begin')
            require(len(pause) == len(first) == 1 and
                    first[0]['t_us'] - pause[0]['t_us'] >= 3000000,
                    'late_reader: missing/truncated pause')
            require(not calls('reader_pause', 'scePadRead') and not calls('reader_pause', 'scePadReadState'),
                    'late_reader: pad polled during pause')
            pair('late_first', 'scePadRead', 'pad_handle_unavailable', exact=True)
            require(not calls('late_first', 'scePadReadState'), 'late_reader: ReadState before history')
    return errors

def summarize(text):
    rows, errors = read_records(text)
    errors.extend(validate_measurements(rows))
    lines = ['S27 installed-title observation; identifiers and raw buffers withheld.']
    completed = {r['phase'] for r in rows if r.get('event') == 'phase_end'}
    missing = set(PHASES) - completed
    if missing:
        errors.append('missing phases: ' + ', '.join(p for p in PHASES if p in missing))
    if not any(r.get('event') == 'complete' for r in rows):
        errors.append('missing application completion checkpoint')
    if not any(r.get('event') == 'schema' and r.get('detail') == '2_installed_title_private_raw_capture' for r in rows):
        errors.append('unknown or missing schema')
    for r in rows:
        if r.get('guard') == 0:
            errors.append(f"guard failure: {r['phase']}/{r['stage']} {r['op']}")
        if r.get('event') == 'abort':
            errors.append('application abort: ' + r['detail'])
    lines.append('Integrity: ' + ('INCOMPLETE/INVALID' if errors else 'complete measurements and klog finalization receipt; conditional subcases may be skipped'))
    lines.append('Phases completed: ' + ', '.join(p for p in PHASES if p in completed))
    lines.append('Skipped/unresolved:')
    lines.extend('  ' + d for d in sorted({r['detail'] for r in rows if r.get('event') == 'skip'}))
    available = [r for r in rows if r.get('event') == 'availability']
    if available:
        lines.append('Export availability (lookup only; no API/subscription validation): ' +
                     ', '.join(r['name'] + '=' + r['present'] for r in available))

    operations = defaultdict(list)
    for r in rows:
        if 'op' in r:
            operations[(r['phase'], r['stage'], r['op'])].append(r)
    lines.append('Calls: raw rc / captured errno / CF; buffers show observed changed-byte lower bounds.')
    for (phase, stage, op), group in sorted(operations.items()):
        statuses = Counter((r['rc'], r['errno'], r['cf']) for r in group)
        status = ', '.join(f'{rc}/{err}/{cf} x{n}' for (rc, err, cf), n in sorted(statuses.items()))
        # Positive own handles are private. Preserve status distinction only.
        if op in ('scePadOpen', 'hid_open'):
            status = ', '.join(f'{"owned_handle" if rc >= 0 and cf != "1" else rc}/{err}/{cf} x{n}'
                               for (rc, err, cf), n in sorted(statuses.items()))
        suffix = ''
        buffers = [r for r in group if 'bytes' in r]
        if buffers:
            changed = set().union(*(r['offsets'] for r in buffers))
            fills = sorted({r['fill'] for r in buffers})
            suffix = f'; fills={fills} changed_union={spans(changed)} guards={min(r["guard"] for r in buffers)}'
        durations = [r['t_us'] - r['start_us'] for r in group]
        lines.append(f'  {phase}/{stage} {op}: {status}; duration_us={min(durations)}..{max(durations)}{suffix}')

    layout = next((r for r in rows if r.get('event') == 'sdk_layout'), None)
    samples = [r for r in rows if r.get('op') == 'scePadReadState' and r['rc'] == 0 and r.get('guard') == 1]
    if layout and samples:
        bpos, cpos, npos = (int(layout[k]) for k in ('buttons', 'connected', 'count'))
        if not (0 <= bpos <= 116 and 0 <= cpos < 120 and 0 <= npos < 120):
            errors.append('invalid SDK report layout')
        else:
            def buttons(r):
                return int.from_bytes(r['bytes'][bpos:bpos+4], 'little')
            neutral = [r for r in samples if r['phase'] == 'wired_neutral' and r['stage'] == 'observe']
            baseline = Counter(buttons(r) for r in neutral).most_common(1)
            lines.append('SDK field hypotheses (public reports only; physical actions require owner confirmation):')
            for p in PHASES:
                observed = [r for r in samples if r['phase'] == p and r['stage'] in ('observe', 'hold', 'release')]
                if observed:
                    connections = sorted({r['bytes'][cpos] for r in observed})
                    counts = sorted({r['bytes'][npos] for r in observed})
                    lines.append(f'  {p}: connected_values={connections}; connection_count_values={counts}')
                if p in BUTTON_PHASES:
                    hold = Counter(buttons(r) for r in observed if r['stage'] == 'hold')
                    release = Counter(buttons(r) for r in observed if r['stage'] == 'release')
                    base = baseline[0][0] if baseline else None
                    mask = 0
                    if base is not None:
                        for value in hold:
                            mask |= value & ~base
                    lines.append(f'  {p}: hold_words={dict(hold)} release_words={dict(release)}; candidate_added_bits=' +
                                 (f'0x{mask:08x}' if base is not None else 'unknown_no_neutral'))
            for p in PHASES:
                group = [r for r in samples if r['phase'] == p and r['stage'] in ('hold', 'release', 'observe')]
                gaps = [b['t_us']-a['t_us'] for a, b in zip(group, group[1:]) if b['t_us']-a['t_us'] > 1000000]
                if gaps:
                    lines.append(f'  {p}: sampling gaps >1s: {gaps}; focus/suspension cause unproven')
    infos = [r for r in rows if r.get('op') == 'scePadGetControllerInformation' and r['rc'] == 0 and r.get('guard') == 1]
    if layout and infos:
        pos = int(layout['info_connection'])
        if 0 <= pos < 28:
            lines.append('SDK controller connection-type bytes (no wired meaning inferred): ' + ', '.join(
                f'{p}={sorted({r["bytes"][pos] for r in infos if r["phase"] == p})}' for p in PHASES))
    events = [r for r in rows if r.get('op') == 'sceUserServiceGetEvent' and r['rc'] == 0]
    lines.append(f'UserService events received on own client: {len(events)}; user IDs withheld; event pairs are not two-fill repeats.')
    for r in events:
        if r.get('guard') == 1:
            kind = int.from_bytes(r['bytes'][:4], 'little')
            lines.append(f'  user_event {r["phase"]}/{r["stage"]} t_us={r["t_us"]} SDK_type={kind}')
    for p in PHASES:
        counts = sorted({int(r['count']) for r in rows if r.get('event') == 'usb_count' and r['phase'] == p})
        if counts:
            lines.append(f'  {p}: visible USB node counts={counts}; node identifiers withheld')
    lines.append('USB evidence: device-node metadata only; no DS4 identity or descriptor is established.')
    lines.append('Mbus records, private HID selector/key, and public-to-kernel marshaling remain OPEN.')
    lines.append('PS absence in title input cannot exclude system-only delivery. Cable insertion alone does not prove wired transport.')
    if errors:
        lines[1] = 'Integrity: INCOMPLETE/INVALID'
        lines.append('Integrity findings:')
        lines.extend('  ' + e for e in dict.fromkeys(errors))
    return '\n'.join(lines) + '\n', bool(errors)

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('result', type=Path, help='one private result file OR its klog capture')
    a = p.parse_args()
    report, invalid = summarize(a.result.read_text(errors='replace'))
    print(report, end='')
    return 2 if invalid else 0

if __name__ == '__main__':
    sys.exit(main())
