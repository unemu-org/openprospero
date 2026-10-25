"""EVF guest orchestration: measured named rules in two Orbis processes.
Worker controls use FIFOs and an observed kernel wchan, without Orbis fork.
"""
import re
import shlex
import evf_trace

# -H disables libxo humanization even on a terminal. Keep the command status
# separate from the raw table: a failed vmstat or an absent type is not zero.
MALLOC_COUNTS = 'LC_ALL=C vmstat -H -m; echo evf-vmstat-rc=$?'


def live_count(out, rc_of):
    if rc_of(out).get('evf-vmstat-rc') != 0:
        return None
    rows = [line.split() for line in out.splitlines()
            if line.split()[:1] == ['sce_evf']]
    if len(rows) != 1 or len(rows[0]) < 4:
        return None
    # All three counters (Use, Memory, Req) must be raw unsigned integers.
    if not all(re.fullmatch(r'[0-9]+', value) for value in rows[0][1:4]):
        return None
    return int(rows[0][1])

PRELUDE = r'''
(
set -u
p=/tmp/op-evf-$$
s=
cleanup() {
    [ -z "$s" ] || { kill -KILL "$s" 2>/dev/null || :; wait "$s" 2>/dev/null || :; }
    rm -f "$p.go" "$p.log"
}
trap cleanup EXIT HUP INT TERM
mkfifo "$p.go"
exec 3<>"$p.go"
waitline() {
    i=0
    until grep -q EVF-READY "$p.log" 2>/dev/null; do
        i=$((i+1)); [ "$i" -lt 100 ] || { echo FAIL-evf-ready; exit 1; }
        sleep .01
    done
}
'''


def command(mode):
    cmd = PRELUDE + f'\n./evf {mode} <&3 3<&- >"$p.log" 2>&1 & s=$!\nwaitline\n'
    if mode == 'owner':
        cmd += './evf peer; echo peer-rc=$?\n'
    else:
        cmd += r'''
i=0
until ps -H -o wchan= -p "$s" | grep -q '^ *sceevf *$'; do
    i=$((i+1)); [ "$i" -lt 100 ] || { echo FAIL-evf-block; exit 1; }
    sleep .01
done
'''
    return cmd + 'printf G >&3\nwait "$s"; echo evf-rc=$?; s=\ncat "$p.log"\n)'


def ok(out, mode, rc_of):
    if 'FAIL' in out or rc_of(out).get('evf-rc') != 0:
        return False
    got = {line[5:] for line in out.splitlines() if line.startswith('ok   ')}
    if 'evf create returns a signed positive KID' not in got:
        return False
    if mode == 'owner':
        return (rc_of(out).get('peer-rc') == 0 and {
            'evf second Sony process opens distinct shared handles',
            'evf peer reads creator bits and sets shared bits',
            'evf peer delete returns measured EPERM',
            'evf peer close preserves other handles and shared object',
            'evf peer leaves a distinct opener for exit cleanup',
            'evf owner observes peer bits after peer exit',
            'evf owner deletes shared named object'} <= got)
    required = {'evf waiter exits with output guards intact'}
    if mode == 'signal':
        required.add('evf EINTR preserves result and remaining time')
    elif mode == 'cancel':
        required.update(('evf cancel reports one queued waiter (provisional)',
                         'evf cancel wakes waiter with ECANCELED (provisional)'))
    elif mode in ('delete', 'close'):
        required.add('evf deleted waiter returns EIDRM (provisional)')
    else:
        required.add('evf set wakes blocked waiter (provisional)')
    return required <= got


def trace_command(jail):
    script = 'BEGIN { t0 = timestamp; printf("EVF-TRACE-READY\\n"); }\n'
    script += evf_trace.script(('OpGuestEvf',))
    return r'''(
p=/tmp/op-evf-trace-$$
d=
cleanup() {
    [ -z "$d" ] || { kill -TERM "$d" 2>/dev/null || :; wait "$d" 2>/dev/null || :; }
    rm -f "$p.out" "$p.err"
}
trap cleanup EXIT HUP INT TERM
kldload -n sdt dtraceall; echo evf-trace-load-rc=$?
''' + 'dtrace -q -x switchrate=20hz -o "$p.out" -n ' + shlex.quote(script) + r''' 2>"$p.err" & d=$!
i=0
until grep -q EVF-TRACE-READY "$p.out" 2>/dev/null; do
    i=$((i+1)); [ "$i" -lt 100 ] || { cat "$p.err"; echo FAIL-evf-trace-ready; exit 1; }
    kill -0 "$d" 2>/dev/null || { cat "$p.err"; echo FAIL-evf-trace-exited; exit 1; }
    sleep .1
done
''' + f'{jail} timeout -k 2 10 ./evf local; echo evf-trace-local-rc=$?\n' + (
        jail + ' timeout -k 2 10 sh -c ' + shlex.quote(command('set')) +
        '; echo evf-trace-worker-rc=$?\n') + r'''
kill -TERM "$d"; wait "$d"; echo evf-trace-rc=$?; d=
cat "$p.out" "$p.err"
)
'''.rstrip()


def trace_ok(out, rc_of):
    rc = rc_of(out)
    if (any(rc.get(k) != 0 for k in ('evf-trace-load-rc', 'evf-trace-local-rc',
                                    'evf-trace-worker-rc', 'evf-trace-rc', 'evf-rc'))
            or 'FAIL' in out or re.search(r'dtrace:.*(?:error|failed|drop)|ERROR', out, re.I)):
        return False
    rows = evf_trace.records(out)
    # One handle must show the actual local set -> KEEP clear -> consuming
    # waits -> failed poll and timed-out wait. Never infer zero from no output.
    start = next((r for r in rows if r['op'] == 544 and r['pattern'] == 0x800000000000000d), None)
    if start is None:
        return False
    local = [r for r in rows if (r['pid'], r['id']) == (start['pid'], start['id'])]
    expected = [
        ('change', 544, 0x800000000000000d, 0, 0, 0, 0x800000000000000d, 0, 0, 0),
        ('change', 545, 5, 0, 0, 0x800000000000000d, 5, 0, 0, 0),
        ('enter', 542, 1, 0x21, 1, 5, 5, 0, 0, 0),
        ('return', 542, 1, 0x21, 1, 5, 4, 5, 0, 1),
        ('return', 542, 4, 0x12, 1, 4, 0, 4, 0, 1),
        ('return', 543, 4, 2, 0, 0, 0, 0, 16, 1),
        ('return', 542, 0x100, 2, 1, 0x15, 0x15, 0x15, 60, 1),
    ]
    keys = ('phase', 'op', 'pattern', 'mode', 'timeout', 'before', 'after',
            'result', 'errno', 'result_valid')
    actual = [tuple(r[k] for k in keys) for r in local if r['state_valid'] and r['name'] == 'OpGuestEvf']
    if not all(row in actual for row in expected):
        return False
    # Also require a truly blocked worker: its entry is empty, then the
    # setter's transition, then its return with the delivered bits.
    for entry in rows:
        if entry['phase'] != 'enter' or entry['op'] != 542 or entry['pattern'] != 8 or entry['before'] != 0:
            continue
        same = [r for r in rows if (r['pid'], r['id']) == (entry['pid'], entry['id'])]
        if (any(r['phase'] == 'change' and r['op'] == 544 and r['before'] == 0 and r['after'] == 8 for r in same)
                and any(r['phase'] == 'return' and r['tid'] == entry['tid'] and r['op'] == 542
                        and r['pattern'] == 8 and r['mode'] == 2 and r['timeout'] == 1
                        and r['before'] == r['after'] == r['result'] == 8 and r['errno'] == 0
                        and r['state_valid'] == r['result_valid'] == 1 for r in same)):
            return True
    return False


def check_evf(r, rc_of, jail):
    source = 'tests/orbis/images/evf.c'
    # vmstat omits never-used malloc types. Prime it using the existing owner
    # scenario; the baseline must contain just the domain and its boot object.
    out = r.sh(jail + ' timeout -k 2 10 sh -c ' + shlex.quote(command('owner')), timeout=20)
    r.image(source, out)
    r.check('EVF guest owner', ok(out, 'owner', rc_of), out)
    before = r.sh(MALLOC_COUNTS)
    out = r.sh(f'{jail} ./evf local; echo evf-rc=$?')
    # Local run owns every scalar contract anchor. Other invocations must not
    # masquerade as the local run merely by returning zero.
    from pathlib import Path
    import contracts
    checks = contracts.check_names(source, Path(__file__).with_name('images').joinpath('evf.c').read_text())
    worker_checks = {name for name in checks if name.startswith(('evf waiter ', 'evf EINTR ',
                    'evf deleted waiter ', 'evf set wakes ', 'evf cancel reports one ',
                    'evf cancel wakes ', 'evf owner ', 'evf peer ', 'evf second Sony '))}
    local = checks - worker_checks
    got = {line[5:] for line in out.splitlines() if line.startswith('ok   ')}
    r.image(source, out)
    r.check('EVF scalar operations and predicates', rc_of(out).get('evf-rc') == 0
            and 'FAIL' not in out and local <= got, out)
    for mode in ('set', 'cancel', 'delete', 'close', 'signal'):
        out = r.sh(jail + ' timeout -k 2 10 sh -c ' + shlex.quote(command(mode)), timeout=20)
        r.image(source, out)
        r.check('EVF guest ' + mode, ok(out, mode, rc_of), out)
    native_source = 'tests/orbis/images/evf_native.c'
    native_checks = contracts.check_names(native_source,
        Path(__file__).with_name('images').joinpath('evf_native.c').read_text())
    for where in ('', jail + ' '):
        out = r.sh(where + './evf_native; echo native-evf-rc=$?')
        r.image(native_source, out)
        got = {line[5:] for line in out.splitlines() if line.startswith('ok   ')}
        r.check('EVF native syscall isolation ' + ('jail' if where else 'host'),
                rc_of(out).get('native-evf-rc') == 0 and 'FAIL' not in out
                and native_checks <= got, out)
    after = r.sh(MALLOC_COUNTS)
    # The OSD domain and boot object persist. Image owners/objects must be gone.
    counts = [live_count(x, rc_of) for x in (before, after)]
    r.check('EVF process exit releases all objects and owners', counts == [2, 2],
            'before:\n' + before + '\nafter:\n' + after)
    out = r.sh(trace_command(jail), timeout=45)
    r.check('EVF trace records locked set/clear, poll, timeout and blocked wait completion',
            trace_ok(out, rc_of), out)
