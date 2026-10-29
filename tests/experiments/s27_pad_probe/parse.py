#!/usr/bin/env python3
"""Summarize a private S27 title file/klog. Never print IDs or raw buffers."""
import argparse
from collections import Counter, defaultdict
from pathlib import Path
import re
import sys

PHASES = ('initial_neutral', 'cross', 'circle', 'dpad_up', 'dpad_right',
          'dpad_down', 'dpad_left', 'ps', 'detach', 'reconnect', 'reconnect_cross')
BUTTON_PHASES = (*PHASES[1:8], 'reconnect_cross')
HANDLE_OPS = {'scePadOpen', 'hid_open', 'mbus_open', 'hid_register', 'sceMbusEventCreate_'}
TRIAL_ROLES = {
    'hid_register': {'outer': 12}, 'hid_unregister': {'outer': 8},
    'hid_samples': {'outer': 48, 'samples': 10752, 'scalar_a': 4, 'scalar_b': 4},
    'hid_info': {'outer': 16, 'nested': 512},
    'hid_calibration': {'outer': 16, 'nested': 512},
    'hid_controller_info': {'outer': 16, 'nested': 64},
    'hid_idle': {'outer': 16, 'nested': 8}, 'mbus_info': {'outer': 40},
    'scePadGetDeviceId': {'key': 4},
    'sceMbusEventReceive': {'notification': 48},
    'sceMbusGetDeviceInfoByCondition_': {'condition': 256, 'listing': 4096, 'count': 4, 'aux': 4},
    'sceMbusGetDeviceInfo_': {'info': 256},
    'sceMbusConvertToLocalDeviceId2': {'key64': 8},
    'sceMbusConvertToLocalDeviceId': {'key32': 4, 'bus': 4},
}
RAW_OPS = {n for n in TRIAL_ROLES if n.startswith('hid_')} | {'mbus_info'}
EXPORTS = ('sceMbusInit', 'sceMbusGetDeviceInfoByCondition_', 'sceMbusGetDeviceInfo_',
           'sceMbusConvertToLocalDeviceId2', 'sceMbusConvertToLocalDeviceId',
           'sceMbusEventCreate_', 'sceMbusEventDestroy', 'sceMbusEventReceive', 'scePadGetDeviceId')
SKIP_DETAILS = {
    'pad_handle_unavailable', 'hid_fd_unavailable', 'raw_handle_unavailable',
    'same_controller_key_unavailable', 'pad_device_export_absent',
    'mbus_fd_unavailable', 'mbus_conversion_invalid',
    'mbus_snapshot_exports_or_init_unavailable', 'mbus_enumeration_cap',
    'mbus_same_controller_unresolved', 'mbus_info_export_absent',
    'mbus_legacy_conversion_export_absent', 'mbus_init_export_absent',
    'mbus_subscription_exports_or_init_unavailable', 'mbus_receive_tick_cap',
}
# Every symbolic field rendered by the summary must have a known spelling,
# even in an invalid capture. Diagnostics must never repeat rejected values.
STAGES = {'setup', 'arm', 'prepare', 'before', 'hold', 'observe', 'release', 'after', 'cleanup'}
OPS = set(TRIAL_ROLES) | set(EXPORTS) | HANDLE_OPS | {
    'capture', 'sceKernelGetSystemSwVersion', 'screen_open',
    'sceSystemServiceHideSplashScreen', 'sceUserServiceInitialize',
    'sceUserServiceGetInitialUser', 'scePadInit', 'scePadReadState',
    'sceUserServiceGetEvent', 'scePadClose', 'hid_close', 'mbus_close',
    'sceUserServiceTerminate',
}
ABORT_DETAILS = {
    'guard_corruption', 'screen_failed', 'pad_close_failed', 'evidence_io_failed',
    'owner_arm_timeout', 'firmware_unresolved', 'firmware_requires_11_00',
    'screen_open_failed', 'hide_splash_failed', 'user_initialize_not_owned',
    'initial_user_changed', 'initial_user_failed', 'initial_user_invalid',
    'pad_init_failed_no_ownership_changes', 'hid_close_failed', 'user_terminate_failed',
    'raw_unregister_failed', 'raw_handle_out_of_range', 'mbus_receive_count_exceeded',
    'mbus_enumeration_count_exceeded', 'mbus_subscription_out_of_range',
    'report_allocation_failed', 'mbus_destroy_failed', 'mbus_close_failed',
}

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
            if r['phase'] not in ('setup', *PHASES, 'cleanup') or r['stage'] not in STAGES:
                raise ValueError('unknown phase/stage')
            if 'op' in r and r['op'] not in OPS:
                raise ValueError('unknown operation')
            if r.get('event') == 'skip' and r['detail'] not in SKIP_DETAILS:
                raise ValueError('unknown skip detail')
            if r.get('event') == 'abort' and r['detail'] not in ABORT_DETAILS:
                raise ValueError('unknown abort detail')
            if r.get('event') == 'availability' and (
                    r['name'] not in EXPORTS or r['present'] not in ('0', '1')):
                raise ValueError('unknown export name/availability')
            if r.get('event') == 'callback_order':
                for key in ('before', 'after'):
                    r[key] = int(r[key])
            for key in ('t_us', 'start_us', 'seq', 'rc', 'errno', 'generation',
                        'fill', 'size', 'changed', 'first', 'end', 'guard',
                        'final_seq', 'operation_count', 'count', 'trial', 'offset', 'total', 'capacity', 'address', 'entry_us', 'completion_us'):
                if key in r:
                    r[key] = int(r[key])
            if 'op' in r:
                for key in ('start_us', 'phase', 'stage', 'seq', 'rc', 'errno', 'cf'):
                    if key not in r:
                        raise ValueError('missing operation field: ' + key)
                if r['start_us'] > r['t_us'] or r['cf'] not in ('na', '0', '1'):
                    raise ValueError('invalid time/status channel')
            if r.get('cf') in ('0', '1') and not (r.get('start_us', 0) <= r.get('entry_us', -1) <= r.get('completion_us', -1) <= r['t_us']):
                raise ValueError('missing/invalid raw call timestamps')
            if r.get('cf') in ('0', '1') and r['errno'] != (r['rc'] if r['cf'] == '1' else 0):
                raise ValueError('incorrect raw errno')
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
                if len(data) != r['size'] or not 0 < len(data) <= (192 if r.get('op') == 'capture' else 512):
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
            errors.append(f'line {number}: malformed record (private values withheld)')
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

def assemble(rows):
    """Reassemble each private before/after allocation; never expose its bytes."""
    errors, groups, blobs = [], defaultdict(list), []
    for r in rows:
        if r.get('op') != 'capture':
            continue
        if not {'trial', 'target', 'role', 'when', 'offset', 'total', 'capacity', 'address', 'bytes'} <= r.keys():
            errors.append('missing capture metadata')
            continue
        groups[(r['trial'], r['target'], r['role'], r['when'])].append(r)
    for (trial, target, role, when), parts in groups.items():
        r = parts[0]
        total = TRIAL_ROLES.get(target, {}).get(role)
        if total is None or when not in ('before', 'after') or r['total'] != total:
            errors.append('unknown capture contract')
            continue
        offset = 0
        for part in parts:
            if (part['offset'] != offset or part['total'] != total or
                any(part.get(k) != r.get(k) for k in
                    ('capacity', 'address', 'phase', 'stage', 'generation', 'fill', 'start_us', 'rc', 'errno', 'guard'))):
                errors.append('inconsistent/overlapping capture chunks')
            offset += part['size']
        if offset != total or not total <= r['capacity'] <= 16384:
            errors.append('incomplete allocation capture')
            continue
        b = dict(r, bytes=b''.join(p['bytes'] for p in parts), size=total,
                 offsets={p['offset'] + i for p in parts for i in p['offsets']}, trial=trial)
        blobs.append(b)
    return blobs, errors

def validate_measurements(rows):
    errors = []
    def require(ok, message):
        if not ok:
            errors.append(message)
    ops = [r for r in rows if 'op' in r]
    require([r['seq'] for r in ops] == list(range(1, len(ops) + 1)), 'operations are not in sequence order')
    blobs, blob_errors = assemble(rows)
    errors.extend(blob_errors)
    bytrial = defaultdict(list)
    # Captures surround precisely one API completion. Bind by before/after
    # ordering instead of trusting user-controlled advertised operation counts.
    for b in blobs:
        bytrial[b['trial']].append(b)
    ops_by_name = defaultdict(list)
    for r in ops:
        ops_by_name[r["op"]].append(r)
    captured_completions = set()
    trial_for_seq = {}
    for trial, group in bytrial.items():
        target = group[0]['target']
        require(all(b['target'] == target for b in group), 'mixed trial targets')
        before = [b for b in group if b['when'] == 'before']
        after = [b for b in group if b['when'] == 'after']
        require({b['role'] for b in before} == {b['role'] for b in after} == set(TRIAL_ROLES[target]),
                'missing trial allocation')
        calls = [r for r in ops_by_name[target] if
                 r['seq'] > max((b['seq'] for b in before), default=0) and
                 r['seq'] < min((b['seq'] for b in after), default=0)]
        require(len(calls) == 1, 'missing/duplicate trial completion')
        if len(calls) != 1:
            continue
        call = calls[0]
        captured_completions.add(call['seq'])
        trial_for_seq[call['seq']] = group
        require(call['cf'] in ('0', '1') if target in RAW_OPS else call['cf'] == 'na', 'incorrect result channel')
        for a in after:
            matching = [b for b in before if b['role'] == a['role']]
            require(len(matching) == 1 and all(a[k] == matching[0][k] for k in
                ('address', 'capacity', 'fill', 'phase', 'stage', 'generation', 'start_us')),
                'allocation identity changed within trial')
            require((a['rc'], a['errno']) == (call['rc'], call['errno']), 'capture/completion result mismatch')
        addresses = [b['address'] for b in before]
        require(len(addresses) == len(set(addresses)), 'aliased trial allocations')
        def data(role):
            return next((b['bytes'] for b in before if b['role'] == role), b'')
        q = data('outer')
        word = lambda off, n=4: int.from_bytes(q[off:off+n], 'little')
        if target == 'hid_register':
            require(q == bytes.fromhex('03000000ffffffff00000000'), 'incorrect raw registration')
        elif target == 'hid_unregister':
            require(word(0) == 3, 'incorrect raw unregister selector')
        elif target == 'hid_samples':
            require(word(4) == word(20) == word(40) == word(44) == 0 and word(16) == 1,
                    'incorrect raw sample outer')
            for role, off in (('samples', 8), ('scalar_a', 24), ('scalar_b', 32)):
                require(any(b['role'] == role and b['address'] == word(off, 8) for b in before), 'incorrect nested pointer')
        elif target == 'mbus_info':
            require(word(8) == 0 and word(12) in (0, 1) and not any(q[16:]), 'incorrect Mbus info baseline')
        elif target in ('hid_info', 'hid_calibration', 'hid_controller_info', 'hid_idle'):
            require(word(4 if target != 'hid_idle' else 12) == 0, 'incorrect HID padding')
            if target == 'hid_idle':
                require(word(8) == 3, 'incorrect idle selector')
            require(any(b['role'] == 'nested' and b['address'] == word(0 if target == 'hid_idle' else 8, 8)
                        for b in before), 'incorrect HID nested pointer')
    # Every operation requiring allocations must have its own full trial.
    for r in ops:
        if r['op'] in TRIAL_ROLES:
            require(r['seq'] in captured_completions, 'operation missing capture trial')
    owned = dict(pad=False, hid=False, mbus=False, raw=False, subscription=False)
    handles = {}
    current_key = None
    mapping = {'scePadOpen': 'pad', 'hid_open': 'hid', 'mbus_open': 'mbus',
               'hid_register': 'raw', 'sceMbusEventCreate_': 'subscription'}
    closes = {'scePadClose': 'pad', 'hid_close': 'hid', 'mbus_close': 'mbus',
              'hid_unregister': 'raw', 'sceMbusEventDestroy': 'subscription'}
    for r in rows:
        op = r.get('op')
        if op in mapping:
            k = mapping[op]
            require(not owned[k], 'duplicate owned resource')
            owned[k] = r['rc'] >= 0 and r['cf'] != '1'
            if owned[k]:
                handles[k] = r['rc']
            if k == 'pad':
                current_key = None
        elif op in closes:
            k = closes[op]
            require(owned[k], 'close without owned resource')
            if k == 'raw':
                q = next((b['bytes'] for b in trial_for_seq.get(r['seq'], ()) if b['role'] == 'outer' and b['when'] == 'before'), b'')
                require(int.from_bytes(q[4:8], 'little') == handles.get('raw'), 'unregister of foreign raw handle')
            owned[k] = False
            if k == 'pad':
                current_key = None
        elif op in RAW_OPS:
            require(owned['mbus' if op == 'mbus_info' else 'hid'], 'ioctl without own fd')
            if op == 'hid_samples':
                require(owned['raw'], 'sample without own raw handle')
        elif op == 'sceMbusEventReceive':
            require(owned['subscription'], 'receive without own subscription')
        if op in TRIAL_ROLES:
            group = trial_for_seq.get(r['seq'], ())
            before = {b['role']: b for b in group if b['when'] == 'before'}
            after = {b['role']: b for b in group if b['when'] == 'after'}
            q = before.get('outer', {}).get('bytes', b'')
            word = int.from_bytes(q[:4], 'little')
            if op == 'scePadGetDeviceId':
                require(owned['pad'], 'device getter without owned Pad handle')
                value = int.from_bytes(after.get('key', {}).get('bytes', b''), 'little')
                current_key = value if r['rc'] >= 0 and value not in (0, 0xffffffff, 0xa5a5a5a5, 0x5a5a5a5a) else None
            elif op in ('hid_info', 'hid_calibration'):
                require(current_key is not None and word == current_key, 'metadata without same-controller key')
            elif op == 'hid_controller_info':
                require(owned['pad'] and word == handles.get('pad'), 'controller info of foreign Pad handle')
            elif op == 'hid_samples':
                require(word == handles.get('raw'), 'sample of foreign raw handle')
        if r.get('event') == 'skip':
            for detail, k in (('pad_handle_unavailable', 'pad'), ('hid_fd_unavailable', 'hid'),
                              ('mbus_fd_unavailable', 'mbus'), ('raw_handle_unavailable', 'raw')):
                if r.get('detail') == detail:
                    require(not owned[k], 'false resource skip')
    require(not any(owned.values()), 'missing owned-resource cleanup')
    setup = [r for r in ops if r['phase'] == r['stage'] == 'setup']
    for op, count in (('sceKernelGetSystemSwVersion', 1), ('screen_open', 1),
                      ('sceSystemServiceHideSplashScreen', 1), ('sceUserServiceInitialize', 1),
                      ('sceUserServiceGetInitialUser', 2), ('scePadInit', 1),
                      ('scePadOpen', 1), ('hid_open', 1), ('mbus_open', 1)):
        require(sum(r['op'] == op for r in setup) == count, 'missing setup operation: ' + op)
    require(sum(r['phase'] == 'cleanup' and r['op'] == 'sceUserServiceTerminate' for r in ops) == 1,
            'missing final UserService termination')
    availability = {r['name']: r['present'] for r in rows if r.get('event') == 'availability'}
    require(set(availability) == set(EXPORTS), 'missing export availability records')
    if availability.get('sceMbusInit') == '1':
        require(any(r['op'] == 'sceMbusInit' for r in setup), 'missing Mbus initialization')
    if any(r['op'] == 'sceMbusInit' and r['rc'] == 0 for r in setup) and all(
        availability.get(n) == '1' for n in ('sceMbusEventCreate_', 'sceMbusEventDestroy', 'sceMbusEventReceive')):
        require(any(r['op'] == 'sceMbusEventCreate_' for r in setup), 'missing own subscription attempt')
    order = ('setup', *PHASES, 'cleanup')
    positions = [order.index(r['phase']) for r in rows if r.get('phase') in order]
    require(len(positions) == len(rows) and positions == sorted(positions), 'invalid phase order')
    for phase in PHASES:
        group = [r for r in rows if r['phase'] == phase]
        first = 'hold' if phase in BUTTON_PHASES else 'observe'
        stages = ('arm', 'prepare', 'before', first, 'release', 'after')
        positions = [stages.index(r['stage']) for r in group if r['stage'] in stages]
        require(len(positions) == len(group) and positions == sorted(positions), phase + ': invalid stage order')
        def ev(stage, event):
            return [r for r in group if r['stage'] == stage and r.get('event') == event]
        def calls(stage, op):
            return [r for r in group if r['stage'] == stage and r.get('op') == op]
        def skip(stage, *details):
            return any(r.get('detail') in details for r in ev(stage, 'skip'))
        def pair(stage, target, role, *skips):
            found = [b for b in blobs if b['phase'] == phase and b['stage'] == stage and
                     b['target'] == target and b['role'] == role and b['when'] == 'after']
            require(({b['fill'] for b in found} == {90, 165}) or (not found and skip(stage, *skips)),
                    phase + '/' + stage + ': missing two-fill ' + target)
        require(len(ev('arm', 'phase_ready')) == len(ev('arm', 'armed')) == 1, phase + ': missing arming')
        require(len(ev('prepare', 'window_begin')) == 1 and len(calls('prepare', 'sceUserServiceGetEvent')) >= 5,
                phase + ': missing preparation')
        require(len(ev('after', 'phase_end')) == 1 and group and group[-1].get('event') == 'phase_end', phase + ': missing phase end')
        for stage in ('before', 'after'):
            pair(stage, 'scePadGetDeviceId', 'key', 'pad_handle_unavailable', 'pad_device_export_absent')
            for op, role, skips in (
                ('hid_samples', 'samples', ('hid_fd_unavailable', 'raw_handle_unavailable')),
                ('hid_info', 'nested', ('hid_fd_unavailable', 'same_controller_key_unavailable')),
                ('hid_calibration', 'nested', ('hid_fd_unavailable', 'same_controller_key_unavailable')),
                ('hid_controller_info', 'nested', ('hid_fd_unavailable', 'pad_handle_unavailable')),
                ('hid_idle', 'nested', ('hid_fd_unavailable',)),
                ('sceMbusGetDeviceInfoByCondition_', 'listing', ('mbus_snapshot_exports_or_init_unavailable', 'same_controller_key_unavailable')),
                ('sceMbusGetDeviceInfo_', 'info', ('mbus_snapshot_exports_or_init_unavailable', 'same_controller_key_unavailable', 'mbus_same_controller_unresolved', 'mbus_info_export_absent')),
            ):
                pair(stage, op, role, *skips)
            if calls(stage, 'sceMbusGetDeviceInfo_'):
                pair(stage, 'sceMbusConvertToLocalDeviceId', 'key32', 'mbus_legacy_conversion_export_absent')
                pair(stage, 'sceMbusConvertToLocalDeviceId', 'bus', 'mbus_legacy_conversion_export_absent')
                conversions = [r for r in group if r['stage'] == stage and r.get('event') == 'conversion']
                require({r.get('bus') for r in conversions} == {'0', '1'}, phase + ': missing bus conversion')
                fd_available = any(r['op'] == 'mbus_open' and r['cf'] == '0' and r['rc'] >= 0 for r in setup)
                if fd_available and not skip(stage, 'mbus_conversion_invalid'):
                    info = [b for b in blobs if b['phase'] == phase and b['stage'] == stage and b['target'] == 'mbus_info' and b['role'] == 'outer' and b['when'] == 'before']
                    require({int.from_bytes(b['bytes'][12:16], 'little') for b in info} == {0, 1}, phase + ': missing raw parent/logical info')
        for stage in (first, 'release'):
            begin, end = ev(stage, 'window_begin'), ev(stage, 'window_end')
            require(len(begin) == len(end) == 1, phase + '/' + stage + ': missing window boundary')
            if len(begin) == len(end) == 1:
                require(end[0]['t_us'] - begin[0]['t_us'] >= 4000000, phase + ': truncated window')
                require(all(begin[0]['t_us'] <= r['start_us'] <= r['t_us'] <= end[0]['t_us']
                            for r in group if r['stage'] == stage and 'op' in r), phase + ': operation outside window')
            reads = calls(stage, 'scePadReadState')
            require({r.get('fill') for r in reads} == {90, 165} or (not reads and skip(stage, 'pad_handle_unavailable')),
                    phase + ': missing public samples')
            pair(stage, 'hid_samples', 'samples', 'hid_fd_unavailable', 'raw_handle_unavailable')
            require(bool(calls(stage, 'sceUserServiceGetEvent')), phase + ': missing user events')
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
    if not any(r.get('event') == 'schema' and r.get('detail') == '3_installed_title_round2_private_capture' for r in rows):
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
        lines.append('Runtime export availability: ' +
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
        if op in HANDLE_OPS or (op == 'capture' and any(r.get('target') in HANDLE_OPS for r in group)):
            status = ', '.join(f'{"owned_handle" if rc >= 0 and cf != "1" else rc}/{err}/{cf} x{n}'
                               for (rc, err, cf), n in sorted(statuses.items()))
        suffix = ''
        buffers = [r for r in group if 'bytes' in r]
        if buffers:
            changed = set().union(*(r['offsets'] for r in buffers))
            fills = sorted({r['fill'] for r in buffers})
            suffix = f'; fills={fills} changed_union={spans(changed)} guards={min(r["guard"] for r in buffers)}'
        durations = [r['t_us'] - r['start_us'] for r in group]
        raw_times = [r['completion_us'] - r['entry_us'] for r in group if 'entry_us' in r]
        if raw_times:
            suffix += f'; syscall_us={min(raw_times)}..{max(raw_times)}'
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
            neutral = [r for r in samples if r['phase'] == 'initial_neutral' and r['stage'] == 'observe']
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
    blobs, _ = assemble(rows)
    captures = defaultdict(list)
    for b in blobs:
        if b['when'] == 'after':
            captures[(b['phase'], b['stage'], b['target'], b['role'])].append(b)
    before = {(b['trial'], b['role']): b for b in blobs if b['when'] == 'before'}
    for (p, stage, target, role), group in sorted(captures.items()):
        offsets = set().union(*(b['offsets'] for b in group))
        differences = set()
        for b in group:
            previous = before.get((b['trial'], role))
            if previous:
                differences.update(i for i, (a, v) in enumerate(zip(previous['bytes'], b['bytes'])) if a != v)
        lines.append(f'  capture {p}/{stage} {target}/{role}: changed_union={spans(offsets)}; before_after_changes={spans(differences)}; capacity={group[0]["capacity"]}; identities/bytes withheld')
    lines.append('Candidate fields (offsets only; meanings require corroboration): Mbus info +28/+29, u16 +32, VID/PID +34/+36; HID info type +0, u64 +8, VID/PID +16/+18, pairing +22/+23, flags +36.')
    for p in PHASES:
        infos = [b for b in blobs if b['phase'] == p and b['target'] == 'hid_info' and b['role'] == 'nested' and b['when'] == 'after' and b['rc'] == 0 and b['guard'] == 1]
        if {b['fill'] for b in infos} == {90, 165}:
            fields = []
            for label, pos, n in (('type_byte', 0, 1), ('pairing_22', 22, 1), ('pairing_23', 23, 1), ('flags_36', 36, 4)):
                values = [{int.from_bytes(b['bytes'][pos:pos+n], 'little') for b in infos if b['fill'] == f} for f in (90, 165)]
                # Only values corroborated across fills become candidates.
                fields.append(label + '=' + str(sorted(values[0] & values[1])))
            comparisons = {b['bytes'][8:16] for b in infos}
            lines.append(f'  {p}: HID candidate fields ' + ' '.join(fields) + f'; u64_at_8_distinct={len(comparisons)} (values withheld)')
        for bus in (0, 1):
            infos = [b for b in blobs if b['phase'] == p and b['target'] == 'mbus_info' and b['role'] == 'outer' and b['when'] == 'after' and b['rc'] == 0 and b['guard'] == 1 and int.from_bytes(b['bytes'][12:16], 'little') == bus]
            if infos:
                fields = [label + '=' + str(sorted({int.from_bytes(b['bytes'][pos:pos+n], 'little') for b in infos}))
                          for label, pos, n in (('byte_28', 28, 1), ('byte_29', 29, 1), ('u16_32', 32, 2))]
                lines.append(f'  {p}: Mbus bus={bus} candidate fields ' + ' '.join(fields) + '; body had zero baseline; identities withheld')
    for target, roles in (('hid_info', ('nested',)), ('hid_calibration', ('nested',)), ('hid_samples', ('samples',))):
        neutral = next((b for b in blobs if b['when'] == 'after' and b['target'] == target and b['role'] in roles and b['phase'] == 'initial_neutral' and b['rc'] >= 0), None)
        if neutral is not None:
            for p in BUTTON_PHASES:
                changes = set()
                for b in blobs:
                    if b['when'] == 'after' and b['target'] == target and b['role'] in roles and b['phase'] == p and b['stage'] == 'hold' and b['rc'] >= 0 and b['fill'] == neutral['fill']:
                        changes.update(i for i, (a, v) in enumerate(zip(neutral['bytes'], b['bytes'])) if a != v)
                lines.append(f'  {target}/{p}: candidate_changed_offsets_vs_neutral={spans(changes)}; timestamps/identities may also vary')
    notifications = [b for b in blobs if b['target'] == 'sceMbusEventReceive' and b['when'] == 'after' and b['rc'] == 1]
    lines.append(f'Mbus own-queue IPMI notifications received: {len(notifications)}; full 48-byte records retained privately; kernel topology tuple remains OPEN.')
    for r in rows:
        if r.get('event') == 'callback_order':
            # Sequence and time are safe; no client slot, key or payload value.
            lines.append(f'  queue observation {r["phase"]}/{r["stage"]} t_us={r["t_us"]} callbacks_before={r["before"]} callbacks_after={r["after"]}')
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
