"""Semaphore guest orchestration (t2-sema.md). Two independent Sony processes
share an attr 0x101 semaphore by name (READ-inferred publication, provisional)
and see the measured ESRCH for a private one. Worker controls use FIFOs and a
kernel wchan.
"""
import re
import shlex

# -H disables libxo humanization even on a terminal. Keep the command status
# separate from the raw table: a failed vmstat or an absent type is not zero.
MALLOC_COUNTS = 'LC_ALL=C vmstat -H -m; echo sema-vmstat-rc=$?'
SOURCE = 'tests/orbis/images/sema.c'


def live_count(out, rc_of):
    if rc_of(out).get('sema-vmstat-rc') != 0:
        return None
    rows = [line.split() for line in out.splitlines()
            if line.split()[:1] == ['sce_sema']]
    if len(rows) != 1 or len(rows[0]) < 4:
        return None
    # All three counters (Use, Memory, Req) must be raw unsigned integers.
    if not all(re.fullmatch(r'[0-9]+', value) for value in rows[0][1:4]):
        return None
    return int(rows[0][1])

PRELUDE = r'''
(
set -u
p=/tmp/op-sema-$$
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
    until grep -q SEMA-READY "$p.log" 2>/dev/null; do
        i=$((i+1)); [ "$i" -lt 100 ] || { echo FAIL-sema-ready; exit 1; }
        sleep .01
    done
}
'''

COMMON = {'sema create returns a signed positive KID'}
WORKER = COMMON | {'sema waiter exits with output guards intact'}
REQUIRED = {
    'owner': COMMON | {'sema second Sony process private open returns ESRCH',
                       'sema second Sony process opens and posts a shared semaphore (provisional)',
                       'sema owner sees the peer post and deletes (provisional)'},
    'post': WORKER | {'sema post wakes blocked waiter (provisional)'},
    'cancel': WORKER | {'sema cancel reports one queued waiter (provisional)',
                        'sema cancel wakes waiter with ECANCELED (provisional)'},
    'delete': WORKER | {'sema deleted waiter returns EACCES (provisional)'},
    'close': WORKER | {'sema deleted waiter returns EACCES (provisional)'},
    'signal': WORKER | {'sema EINTR preserves remaining time'},
}
MODES = ('post', 'cancel', 'delete', 'close', 'signal')


def command(mode):
    cmd = PRELUDE + f'\n./sema {mode} <&3 3<&- >"$p.log" 2>&1 & s=$!\nwaitline\n'
    if mode == 'owner':
        cmd += './sema peer; echo peer-rc=$?\n'
    else:
        cmd += r'''
i=0
until ps -H -o wchan= -p "$s" | grep -q '^ *scesem *$'; do
    i=$((i+1)); [ "$i" -lt 100 ] || { echo FAIL-sema-block; exit 1; }
    sleep .01
done
'''
    return cmd + 'printf G >&3\nwait "$s"; echo sema-rc=$?; s=\ncat "$p.log"\n)'


def ok(out, mode, rc_of):
    if 'FAIL' in out or rc_of(out).get('sema-rc') != 0:
        return False
    if mode == 'owner' and rc_of(out).get('peer-rc') != 0:
        return False
    got = {line[5:] for line in out.splitlines() if line.startswith('ok   ')}
    return REQUIRED[mode] <= got


def check_sema(r, rc_of, jail):
    # vmstat omits never-used malloc types. Prime it using the owner/peer
    # scenario; the baseline must then contain only the persistent jail domain.
    out = r.sh(jail + ' timeout -k 2 10 sh -c ' + shlex.quote(command('owner')), timeout=20)
    r.image(SOURCE, out)
    r.check('sema guest owner and peer', ok(out, 'owner', rc_of), out)
    before = r.sh(MALLOC_COUNTS)
    out = r.sh(f'{jail} ./sema local; echo sema-rc=$?')
    # The local run owns every scalar contract anchor. Other invocations must
    # not masquerade as the local run merely by returning zero.
    from pathlib import Path
    import contracts
    checks = contracts.check_names(SOURCE, Path(__file__).with_name('images').joinpath('sema.c').read_text())
    local = checks - set().union(*REQUIRED.values()) | COMMON
    got = {line[5:] for line in out.splitlines() if line.startswith('ok   ')}
    r.image(SOURCE, out)
    r.check('sema scalar operations, sharing in one image and attrs', rc_of(out).get('sema-rc') == 0
            and 'FAIL' not in out and local <= got, out)
    for mode in MODES:
        out = r.sh(jail + ' timeout -k 2 10 sh -c ' + shlex.quote(command(mode)), timeout=20)
        r.image(SOURCE, out)
        r.check('sema guest ' + mode, ok(out, mode, rc_of), out)
    after = r.sh(MALLOC_COUNTS)
    # One OSD domain persists with the jail. Every handle/object/owner must be gone.
    counts = [live_count(x, rc_of) for x in (before, after)]
    r.check('sema process exit releases all handles, objects and owners', counts == [1, 1],
            'before:\n' + before + '\nafter:\n' + after)
