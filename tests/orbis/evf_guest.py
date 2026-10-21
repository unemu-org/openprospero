"""EVF guest orchestration. The public-name sharing condition remains unknown.
Two independent Sony processes check the measured ESRCH, without inventing an
attribute that publishes names. Worker controls use FIFOs and a kernel wchan.
"""
import re
import shlex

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
            'evf second Sony process named open returns measured ESRCH',
            'evf owner deletes private named object'} <= got)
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


def check_evf(r, rc_of, jail):
    source = 'tests/orbis/images/evf.c'
    # vmstat omits never-used malloc types. Prime it using the existing owner
    # scenario; the baseline must then contain only the persistent jail domain.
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
                    'evf cancel wakes ', 'evf owner deletes ', 'evf second Sony '))}
    local = checks - worker_checks
    got = {line[5:] for line in out.splitlines() if line.startswith('ok   ')}
    r.image(source, out)
    r.check('EVF scalar operations and predicates', rc_of(out).get('evf-rc') == 0
            and 'FAIL' not in out and local <= got, out)
    for mode in ('set', 'cancel', 'delete', 'close', 'signal'):
        out = r.sh(jail + ' timeout -k 2 10 sh -c ' + shlex.quote(command(mode)), timeout=20)
        r.image(source, out)
        r.check('EVF guest ' + mode, ok(out, mode, rc_of), out)
    after = r.sh(MALLOC_COUNTS)
    # One OSD domain persists with the jail. Every image owner/object must be gone.
    counts = [live_count(x, rc_of) for x in (before, after)]
    r.check('EVF process exit releases all objects and owners', counts == [1, 1],
            'before:\n' + before + '\nafter:\n' + after)
