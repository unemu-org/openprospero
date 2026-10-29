"""Opt-in S24 userspace boundary probes for fingerprinted 11.00 ShellUI.

Only scalar input/state fields are captured. No firmware instructions, object
addresses, handles, device identities or user IDs belong in the summary.
Runtime relocation uses kern.sce.dynlib_maps, not native rtld symbol lookup.
"""
import hashlib
import re
from collections import Counter

LIMIT = 256
IMAGES = {
    'pad': ('system/common/lib/libScePad.sprx',
            '5e6ec9d7d3748d442dda6a1afed8fcce2f1c8fc55c90a767e954da03de2e1915'),
    'psm': ('system/common/lib/libScePsm.sprx',
            '3d706d9315e1216ed10e4b11ec177c66dc446533264f12e900427ff0efaf7664'),
    'app': ('system_ex/app/NPXS20001/psm/Application/app.exe.sprx',
            'ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c'),
}
# READ offsets in the note's P/M/app images; all are before the instruction.
POINTS = {
    'read-enter': ('psm', 0x2899e),
    'public-result': ('psm', 0x289a3),
    'raw-result': ('pad', 0xfe2),
    'key-check': ('pad', 0xffb),
    'library-state': ('pad', 0x1052),
    'conversion': ('pad', 0x1133),
    'library-disconnect': ('pad', 0x188a),
    'metadata-enter': ('pad', 0x19e0),
    'metadata-result': ('pad', 0x1d9f),
    'input-gates': ('psm', 0x28a40),
    'ps-dispatch': ('psm', 0x29ec0),
    'intercept-dispatch': ('psm', 0x2a517),
    'callback-mode': ('psm', 0x22904),
    'callback-suspend': ('psm', 0x22919),
    'callback-cache': ('psm', 0x2299a),
    'managed-enter': ('psm', 0x14f540),
    'managed-result': ('psm', 0x14fa16),
    'page-check': ('app', 0x37e01f),
    'page-type': ('app', 0x37e061),
    'page-accept': ('app', 0x37e0a8),
}
DATA = {'mode': ('psm', 0x2b9968), 'suspended': ('psm', 0x2b9cc0),
        'physical': ('psm', 0x228c0)}


def verify(firmware):
    for path, expected in IMAGES.values():
        if hashlib.sha256((firmware / path).read_bytes()).hexdigest() != expected:
            raise ValueError(f'--pad-native-trace requires fingerprinted 11.00 {path}')


def probe(stage):
    # The trailing wildcard bypasses libdtrace's FreeBSD rtld/AT_BASE resolver.
    # The registrar creates this exact pid provider and named offset probe.
    # The predicate still requires the exact PID and exact jail.
    return f'pidPN_PID*:s27-pad:{stage}:0'


def u8(address):
    return f'*(uint8_t *)copyin({address}, 1)'


def u32(address):
    return f'*(uint32_t *)copyin({address}, 4)'


def u64(address):
    return f'*(uint64_t *)copyin({address}, 8)'


def emit(stage, slot, fields, *, pre='', guard='', always=False):
    """Count every hit; log first/change only, with a separate per-stage cap.

    Fields are (name, D expression). Timestamp is recorded but deliberately
    excluded from change detection, so empty polling cannot consume a stage.
    """
    predicate = 'pid == PN_PID && curthread->td_ucred->cr_prison->pr_id == $1'
    if guard:
        predicate += ' && ' + guard
    head = f'\n{probe(stage)} /{predicate}/'
    d = head + ' {\n' + pre + f'\n this->pn_slot = {slot};\n'
    d += f' @pn_hits["{stage}"] = count();\n'
    for i, (_, expression) in enumerate(fields):
        d += f' this->pn_f{i} = (uint64_t)({expression});\n'
    comparisons = [f'pn_previous["{stage}", this->pn_slot, {i}] != this->pn_f{i}'
                   for i, (name, _) in enumerate(fields) if name != 'sample_us']
    changed = '1' if always else (f'!pn_seen["{stage}", this->pn_slot] || ' +
                                  ' || '.join(comparisons))
    d += f' this->pn_changed = {changed};\n}}\n'
    d += f'{probe(stage)} /{predicate} && this->pn_changed/ {{\n'
    d += f' @pn_changes["{stage}"] = count();\n'
    d += f' pn_seen["{stage}", this->pn_slot] = 1;\n'
    for i, _ in enumerate(fields):
        d += f' pn_previous["{stage}", this->pn_slot, {i}] = this->pn_f{i};\n'
    d += '}\n'
    d += f'{probe(stage)} /{predicate} && this->pn_changed && pn_used["{stage}", cpu] < {LIMIT}/ {{\n'
    d += f' pn_used["{stage}", cpu]++; @pn_records["{stage}"] = count();\n'
    names = ' '.join(name + ' %d' for name, _ in fields)
    args = ', '.join(f'this->pn_f{i}' for i in range(len(fields)))
    d += (f' printf("pad-native-event uptime_ms %d stage {stage} slot %d {names}\\n",\n'
          f'     timestamp/1000000, (int)this->pn_slot, {args});\n}}\n')
    return d


def template():
    d = '''#pragma D option quiet
#pragma D option bufsize=8m
#pragma D option dynvarsize=8m
self int pn_in_read;
self int pn_read_slot;
self uint64_t pn_metadata;
self uint64_t pn_info;
self uint64_t pn_system;
self uint64_t pn_buttons;
self int pn_index;
self int pn_managed_active;
BEGIN {
 pn_previous["seed", (int)0, (int)0] = (uint64_t)0;
 pn_seen["seed", (int)0] = 0; pn_used["seed", cpu] = 0;
 printf("pad-native-ready version 1 uptime_ms %d\\n", timestamp/1000000);
}
'''
    scope = 'pid == PN_PID && curthread->td_ucred->cr_prison->pr_id == $1'
    d += f'''{probe('read-enter')} /{scope}/ {{
 self->pn_in_read = 1;
 self->pn_read_slot = ((int64_t)uregs[R_RBX] + 64) / 8;
 @pn_hits["read-enter"] = count();
}}
'''
    d += emit('raw-result', 'self->pn_read_slot', [
        ('status', '(int)uregs[R_RAX]'),
        ('key_nonzero', u32('uregs[R_RBP] - 0x64') + ' != 0'),
        ('conversion', u32('uregs[R_RBP] - 0x68'))], guard='self->pn_in_read')
    d += emit('key-check', 'self->pn_read_slot', [
        ('equal', u32('uregs[R_R14] + 0x18') + ' == (uint32_t)uregs[R_RSI]'),
        ('cached_nonzero', u32('uregs[R_R14] + 0x18') + ' != 0'),
        ('connected', u32('uregs[R_R14]'))], guard='self->pn_in_read')
    state_fields = [('connected', u32('uregs[R_R14]')),
                    ('key_nonzero', u32('uregs[R_R14] + 0x18') + ' != 0'),
                    ('port_type', u32('uregs[R_R14] + 0x10')),
                    ('filter_active', u32('uregs[R_R14] + 0x20') + ' != 0')]
    d += emit('library-state', 'self->pn_read_slot', state_fields, guard='self->pn_in_read')
    d += emit('library-disconnect', 'self->pn_read_slot', state_fields, guard='self->pn_in_read')
    d += emit('conversion', 'self->pn_read_slot', [
        ('selector', u32('uregs[R_RBP] - 0x68'))], guard='self->pn_in_read', always=True)
    d += f'{probe("metadata-enter")} /{scope}/ {{ self->pn_metadata = uregs[R_RDI]; @pn_hits["metadata-enter"] = count(); }}\n'
    d += emit('metadata-result', 'self->pn_in_read ? self->pn_read_slot : 24', [
        ('connected', u32('self->pn_metadata')),
        ('port_type', u32('self->pn_metadata + 0x10')),
        ('capabilities', u32('self->pn_metadata + 0x5c'))], guard='self->pn_metadata != 0', always=True)
    d += f'{probe("metadata-result")} /{scope}/ {{ self->pn_metadata = 0; }}\n'
    d += emit('public-result', 'self->pn_read_slot', [
        ('status', '(int)uregs[R_RAX]'), ('buttons', u32('uregs[R_R15]')),
        ('connected', u8('uregs[R_R15] + 0x4c')),
        ('sample_us', u64('uregs[R_R15] + 0x50'))], guard='self->pn_in_read')
    d += f'{probe("public-result")} /{scope}/ {{ self->pn_in_read = 0; }}\n'
    ctx = 'uregs[R_RBX]'
    d += emit('input-gates', u8(ctx + ' + 0x2c'), [
        ('buttons', u32('uregs[R_R14]')),
        ('connected', u8('uregs[R_R14] + 0x4c')),
        ('initialized', u32(ctx + ' + 0x20') + ' != 0'),
        ('started', u32(ctx + ' + 0x24') + ' != 0'),
        ('stopped', u32(ctx + ' + 0x28') + ' != 0'),
        ('cap_button', '(' + u32(ctx + ' + 0x14') + ' & 1) != 0'),
        ('enabled_button', '(' + u32(ctx + ' + 0x10') + ' & 1) != 0'),
        ('callback', u64(ctx + ' + 0x148') + ' != 0'),
        ('processing_mode', u32('PN_MODE')),
        ('suspended', u8('PN_SUSPENDED'))])
    dispatch = [('kind', '(uint32_t)uregs[R_RSI]'),
                ('mask', '(uint32_t)uregs[R_RDX]'),
                ('pressed', '(uint32_t)uregs[R_RCX]'),
                ('physical_callback', u64('uregs[R_R15] + 0x148') + ' == PN_PHYSICAL'),
                ('callback_in_psm', '(' + u64('uregs[R_R15] + 0x148') + ' >= PN_PSM_LOW && ' +
                 u64('uregs[R_R15] + 0x148') + ' < PN_PSM_HIGH)'),
                ('callback_offset', '(' + u64('uregs[R_R15] + 0x148') + ' >= PN_PSM_LOW && ' +
                 u64('uregs[R_R15] + 0x148') + ' < PN_PSM_HIGH) ? (' +
                 u64('uregs[R_R15] + 0x148') + ' - PN_PSM_BASE) : 0')]
    for stage in ('ps-dispatch', 'intercept-dispatch'):
        d += emit(stage, '(uint8_t)uregs[R_RDI]', dispatch, always=True)
    for stage, name in (('callback-mode', 'mode'), ('callback-suspend', 'suspended')):
        d += emit(stage, '(uint8_t)uregs[R_R13]', [
            ('kind', '(uint32_t)uregs[R_R12]'),
            ('pressed', '(uint32_t)uregs[R_R15]'),
            (name, '(uint32_t)uregs[R_RAX]')], always=True)
    d += emit('callback-cache', u8('uregs[R_RBP] - 0x48'), [
        ('event', '(uint32_t)uregs[R_RSI]')], always=True)
    d += f'''{probe('managed-enter')} /{scope}/ {{
 self->pn_index = (int)uregs[R_RDI]; self->pn_info = uregs[R_RSI];
 self->pn_system = uregs[R_RDX]; self->pn_buttons = uregs[R_RCX];
 self->pn_managed_active = 1;
 @pn_hits["managed-enter"] = count();
}}
'''
    valid = ('(uint32_t)uregs[R_R13] == 0 && self->pn_info != 0 && '
             'self->pn_system != 0 && self->pn_buttons != 0')
    def success(expression):
        return f'({valid}) ? ({expression}) : 0'
    d += emit('managed-result', 'self->pn_index >= 0 && self->pn_index < 24 ? self->pn_index : -1', [
        ('status', '(int)uregs[R_R13]'), ('valid', valid),
        ('connected', success(u8('self->pn_info + 16'))),
        ('type', success(u32('self->pn_info + 12'))),
        ('remote', success(u8('self->pn_info + 17'))),
        ('connection_type', success(u32('self->pn_info + 20'))),
        ('user_unassigned', success(u32('self->pn_info + 8') + ' == 0xffffffff')),
        ('system_word', success(u32('self->pn_system'))),
        ('buttons', success(u32('self->pn_buttons')))], guard='self->pn_managed_active')
    d += f'''{probe('managed-result')} /{scope}/ {{
 self->pn_info = 0; self->pn_system = 0; self->pn_buttons = 0; self->pn_index = -1;
 self->pn_managed_active = 0;
}}
'''
    d += emit('page-check', '(int)uregs[R_RBX]', [
        ('connected', u8('uregs[R_RBP] - 0x40')),
        ('type', u32('uregs[R_RBP] - 0x44')),
        ('ps', u8('uregs[R_RBP] - 0x34')),
        ('first_check', u8('uregs[R_R14] + 0x6c')),
        ('latch_known', 'this->pn_array != 0 && (uint32_t)uregs[R_RBX] < this->pn_length'),
        ('latch', '(this->pn_array != 0 && (uint32_t)uregs[R_RBX] < this->pn_length) ? (' +
         u8('this->pn_array + 0x20 + (uint32_t)uregs[R_RBX]') + ') : 0')],
        pre=' this->pn_array = ' + u64('uregs[R_R14] + 0x50') + ';\n' +
            ' this->pn_length = this->pn_array != 0 ? (' + u32('this->pn_array + 0x18') + ') : 0;')
    d += emit('page-type', '(int)uregs[R_RBX]', [('accepted', '(uint8_t)uregs[R_RAX]')])
    d += emit('page-accept', '(int)uregs[R_RBX]', [('accepted', '1')], always=True)
    d += '''END {
 printa("pad-native-count stage %s hits %@d\\n", @pn_hits);
 printa("pad-native-budget stage %s changes %@d\\n", @pn_changes);
 printa("pad-native-budget stage %s admitted %@d\\n", @pn_records);
 printf("pad-native-end\\n");
}
'''
    # Scratch values must survive successive clauses of the same probe. D's
    # this-> variables are clause-local, so use per-thread self-> storage.
    return d.replace('this->pn_', 'self->pn_')


def manifest():
    return (''.join(f'{stage} {module} {offset:#x} code\n'
                    for stage, (module, offset) in POINTS.items()) +
            ''.join(f'{name} {module} {offset:#x} data\n'
                    for name, (module, offset) in DATA.items()))


def resolver():
    """Read exact-jail eboot PIDs then the kernel's seven-column module list.

    Busy loader tables may be absent: the worker retries, never guesses.
    All three images must belong to a single unambiguous target process.
    """
    return r'''
NR == FNR { if ($1 ~ /^[0-9]+$/) eligible[$1]=1; next }
NF == 7 && ($1 in eligible) {
 name=$7; sub(/^.*\//,"",name)
 kind=""
 if(name=="libScePad.sprx") kind="pad"
 else if(name=="libScePsm.sprx") kind="psm"
 else if(name=="app.exe.sprx") kind="app"
 if (kind=="") next
 for(i=3;i<=6;i++) if ($i !~ /^(0|0x[0-9a-fA-F]+)$/) { bad[$1]=1; next }
 row=$3 " " $4 " " $5 " " $6
 key=$1 SUBSEP kind
 if ((key in maps) && maps[key]!=row) bad[$1]=1
 maps[key]=row
 if(kind=="app") candidate[$1]=1
}
END {
 n=0
 for(p in candidate) { target=p; n++ }
 if(n!=1) exit 1
 if(bad[target] || !((target SUBSEP "pad") in maps) ||
      !((target SUBSEP "psm") in maps)) exit 1
 print target
 print "pad",maps[target SUBSEP "pad"]
 print "psm",maps[target SUBSEP "psm"]
 print "app",maps[target SUBSEP "app"]
}
'''


def write(directory, firmware):
    verify(firmware)
    (directory / 'pad-native-template.d').write_text(template())
    (directory / 'pad-native-offsets.txt').write_text(manifest())
    (directory / 'pad-native-resolve.awk').write_text(resolver())
    (directory / 'pad-native-fingerprints.txt').write_text(''.join(
        f'{digest} /{path}\n' for path, digest in IMAGES.values()))


def summarize(text, kernel_trace=''):
    text = text.replace('\r', '')
    counts, changes, admitted, issues = Counter(), Counter(), Counter(), Counter()
    events = []
    worker_status = None
    worker_failures = []
    registered = None
    origin = re.search(r'S24-PAD-CLOCK uptime_ms (\d+)', kernel_trace)
    origin = int(origin[1]) if origin else None
    ready = ended = worker_complete = False
    armed_ms = None
    target = re.search(r'^pad-native-target pid (\d+)$', text, re.M)
    target = target[1] if target else None
    privileges = []
    privilege_budget = {}
    fields = {}
    for line in template().splitlines():
        m = re.search(r'printf\("pad-native-event.* stage ([a-z-]+) slot ', line)
        if m:
            fields[m[1]] = set(re.findall(r'\b([a-z_]+) %d', line))
    for line in text.replace('\r', '').splitlines():
        if line.startswith('pad-native-ready '):
            ready = True
            stamp = re.fullmatch(r'pad-native-ready version 1 uptime_ms (\d+)', line)
            if stamp and origin is not None: armed_ms = int(stamp[1])-origin
        if line == 'pad-native-end': ended = True
        status = re.fullmatch(r'pad-native-worker-status (\d+)(?: phase ([a-z-]+))?', line)
        if status:
            worker_status = dict(status=int(status[1]), phase=status[2])
            worker_complete = int(status[1]) == 0
            if not worker_complete: issues['worker_failed'] += 1
        failure = re.fullmatch(r'pad-native-unavailable ([a-z0-9.-]+)', line)
        if failure:
            issues['worker_unavailable'] += 1
            worker_failures.append(failure[1])
        registration = re.fullmatch(r'pad-native-registered count (\d+)', line)
        if registration: registered = int(registration[1])
        privilege = re.fullmatch(r'\s*(\d+) (\d+) \S+ pad-native-privilege selector (\d+) '
                                 r'level (\d+) result (-?\d+) errno (\d+)', line)
        if privilege and privilege[2] == target:
            ms, _, selector, level, result, error = map(int, privilege.groups())
            privileges.append(dict(trace_ms=ms, selector=selector, level=level,
                                   result=result, errno=error))
        privilege_count = re.fullmatch(r'pad-native-privilege-budget pid (\d+) (seen|admitted) (\d+)', line)
        if privilege_count and privilege_count[1] == target:
            privilege_budget[privilege_count[2]] = int(privilege_count[3])
        if re.search(r'^dtrace:.*\b(error|drop|drops|fault|aborted|failed)\b', line, re.I):
            issues['dtrace_diagnostics'] += 1
        count = re.fullmatch(r'pad-native-(count|budget) stage ([a-z-]+) (hits|changes|admitted) (\d+)', line)
        if count:
            _, stage, kind, number = count.groups()
            if stage not in POINTS:
                issues['malformed_records'] += 1
            else:
                {'hits': counts, 'changes': changes, 'admitted': admitted}[kind][stage] += int(number)
        if not line.startswith('pad-native-event '): continue
        try:
            words = line.split()[1:]
            f = dict(zip(words[::2], words[1::2]))
            stage = f.pop('stage')
            if stage not in POINTS or len(words) != 2*(len(f)+1): raise ValueError()
            # Only generator-defined scalar names leave private artifacts.
            if set(f) != fields.get(stage): raise ValueError()
            values = {name: int(value) for name, value in f.items()}
            uptime = values.pop('uptime_ms')
            values['uptime_ms'] = uptime
            values['trace_ms'] = uptime-origin if origin is not None else None
            # Explicit int32 status; D scalar storage/printf can be unsigned.
            if 'status' in values:
                status = values['status'] & 0xffffffff
                values['status'] = status-(1 << 32) if status & (1 << 31) else status
            if 'buttons' in values:
                valid = values.get('valid', 1) and values.get('status', 0) == 0
                if stage in ('public-result', 'input-gates'):
                    values['ps_bit'] = bool(values['buttons'] & 0x10000) if valid else None
                values['intercepted'] = bool(values['buttons'] & 0x80000000) if valid else None
            if 'system_word' in values:
                values['ps'] = values['system_word'] & 0xff if values['valid'] else None
            if 'callback_offset' in values and not values['callback_in_psm']:
                values['callback_offset'] = None
            events.append(dict(stage=stage, **values))
        except (KeyError, ValueError, StopIteration):
            issues['malformed_records'] += 1
    if not ready: issues['missing_ready'] += 1
    if not ended: issues['missing_end'] += 1
    return dict(evidence='VM userspace pid probes; not retail evidence', ready=ready,
                ended=ended, worker_complete=worker_complete, armed_trace_ms=armed_ms,
                worker_status=worker_status, worker_failures=worker_failures, registered=registered,
                clock_origin_available=origin is not None,
                events=sorted(events, key=lambda r: r['trace_ms'] if r['trace_ms'] is not None else 0),
                privilege_updates=privileges, privilege_budget=privilege_budget,
                counts=dict(counts), changes=dict(changes),
                admitted=dict(admitted), per_stage_per_cpu_limit=LIMIT, diagnostics=dict(issues),
                saturated=sorted(stage for stage, n in changes.items() if n > admitted[stage]),
                absence_claims_supported=False)
