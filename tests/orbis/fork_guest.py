"""ADR-013 guest checks. Require actual check lines, raw allocator counters and
observed interruptible gate sleeps; a timed-out or empty run cannot pass.
"""
from pathlib import Path
import re
import shlex

SOURCE = 'tests/orbis/images/fork_orbis.c'
STRESS = 'copying fork during module mutation inherits symbols with matching VM mappings'
GROUP_SIGNAL = 'fork sibling stress completes during process group signals'
MALLOC_COUNTS = 'LC_ALL=C vmstat -H -m; echo fork-vmstat-rc=$?'


def live_count(out, rc_of):
    if rc_of(out).get('fork-vmstat-rc') != 0:
        return None
    rows = [line.split() for line in out.splitlines() if line.split()[:1] == ['sce_dynlib']]
    if len(rows) != 1 or len(rows[0]) < 4 or not all(re.fullmatch(r'[0-9]+', x) for x in rows[0][1:4]):
        return None
    return int(rows[0][1])


def required():
    import contracts
    source = Path(__file__).with_name('images') / 'fork_orbis.c'
    return contracts.check_names(SOURCE, source.read_text()) - {STRESS}


def scalar_ok(out, rc_of):
    got = {line[5:] for line in out.splitlines() if line.startswith('ok   ')}
    return rc_of(out).get('fork-rc') == 0 and 'FAIL' not in out and required() <= got


def stress_command(jail):
    # fbt is loaded in prison0; only the driver/fixture run inside sony.
    # The subshell has no job control, so its background dtrace ignores SIGINT
    # (POSIX); dtrace exits cleanly on SIGTERM instead.
    # No destructive DTrace actions, scheduling delays or production test hooks.
    script = '''BEGIN { printf("FORK-TRACE-READY\\n"); }
fbt:kernel:_sleep:entry
/execname == "fork_orbis" && stringof(arg3) == "scefork"/
{ printf("FORK-GATE-WAIT %d\\n", (int)(arg2 & 0x100)); }
fbt:kernel:thread_single:entry
/execname == "fork_orbis"/
{ printf("FORK-SINGLE %d\\n", (int)arg1); }
'''
    return '''(
p=/tmp/op-fork-$$
d=
s=
cleanup() {
    [ -z "$s" ] || { kill -TERM "$s" 2>/dev/null || :; wait "$s" 2>/dev/null || :; }
    [ -z "$d" ] || { kill -TERM "$d" 2>/dev/null || :; wait "$d" 2>/dev/null || :; }
    rm -f "$p.out" "$p.err" "$p.drv" "$p.stop"
}
trap cleanup EXIT HUP INT TERM
rm -f "$p.stop"
kldload -n fbt; echo fork-fbt-rc=$?
''' + 'dtrace -q -x switchrate=10hz -o "$p.out" -n ' + shlex.quote(script) + ''' 2>"$p.err" & d=$!
i=0
until grep -q FORK-TRACE-READY "$p.out" 2>/dev/null; do
    i=$((i+1)); [ "$i" -lt 200 ] || { echo FAIL-fork-trace-ready; exit 1; }
    kill -0 "$d" 2>/dev/null || { cat "$p.err"; echo FAIL-fork-trace-exited; exit 1; }
    sleep .1
done
''' + f'{jail} timeout -k 2 90 ./fork_driver "$p.stop" >"$p.drv" 2>&1 & s=$!\n' + '''# Both events depend on timing. Rounds go on until DTrace has shown both;
# then the stop file ends them. The fixture stops by itself after its bound.
until grep -q '^FORK-GATE-WAIT 256$' "$p.out" && grep -q '^FORK-SINGLE 2$' "$p.out"; do
    kill -0 "$s" 2>/dev/null || break
    sleep .2
done
: >"$p.stop"
wait "$s"; echo fork-stress-rc=$?; s=
cat "$p.drv"
kill -TERM "$d"; wait "$d"; echo fork-trace-rc=$?; d=
gw=$(grep -c '^FORK-GATE-WAIT 256$' "$p.out"); sb=$(grep -c '^FORK-SINGLE 2$' "$p.out")
echo fork-gate-waits=$gw
echo fork-single-boundary=$sb
[ "$gw" -gt 0 ] || echo "FAIL fork stress: no PCATCH scefork gate sleep (FORK-GATE-WAIT 256) within the bound"
[ "$sb" -gt 0 ] || echo "FAIL fork stress: no fork1 SINGLE_BOUNDARY thread_single (FORK-SINGLE 2) within the bound"
cat "$p.err"
)
'''.rstrip()


def stress_ok(out, rc_of):
    rc = rc_of(out)
    return (all(rc.get(k) == 0 for k in ('fork-fbt-rc', 'fork-stress-rc', 'fork-trace-rc'))
            and rc.get('fork-gate-waits', 0) > 0 and rc.get('fork-single-boundary', 0) > 0
            and 'FAIL' not in out and 'ok   ' + STRESS in out
            and 'ok   ' + GROUP_SIGNAL in out
            and not re.search(r'dtrace:.*(?:error|failed|drop)|ERROR', out, re.I))


def check_fork(r, rc_of, jail):
    # Prime all lifetime paths, then compare complete runs with that baseline.
    out = r.sh(f'{jail} timeout -k 2 30 ./fork_orbis; echo fork-rc=$?', timeout=45)
    r.image(SOURCE, out)
    r.check('fork fixtures: inheritance, native exec, wait statuses, proc events and named errors',
            scalar_ok(out, rc_of), out)
    before = r.sh(MALLOC_COUNTS)
    good = True
    for _ in range(3):
        out = r.sh(f'{jail} timeout -k 2 30 ./fork_orbis; echo fork-rc=$?', timeout=45)
        good = scalar_ok(out, rc_of) and good
    r.check('P5 repeated copy, share, exec, exit and Sony signal death', good, out)
    out = r.sh(stress_command(jail), timeout=120)
    r.image(SOURCE, out)
    r.image('tests/orbis/images/fork_driver.c', out)
    r.check('fork gate: observed blocked sibling and SINGLE_BOUNDARY during group signals',
            stress_ok(out, rc_of), out)
    after = r.sh(MALLOC_COUNTS)
    counts = [live_count(x, rc_of) for x in (before, after)]
    r.check('P5 sce_dynlib allocation use returns to baseline after fork scenarios',
            counts[0] is not None and counts[0] == counts[1],
            'before:\n' + before + '\nafter:\n' + after)
