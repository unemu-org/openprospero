"""Guest orchestration and strict result oracles; imported by run.py.
The native shell execs two independent Orbis images. It never uses Orbis fork.
"""


def markers(out):
    return [line[5:] for line in out.splitlines() if line.startswith('ok   ')]


def pair_ok(out, mode, rc_of):
    codes = rc_of(out)
    if 'FAIL' in out or codes.get('client-rc') != 0 or codes.get('server-rc') != 0:
        return False
    got = markers(out)
    if mode.startswith('flag-'):
        required = {'ipmi handshake has separate result', 'ipmi flag lifecycle message queued'}
        if mode == 'flag-serverdeath':
            required |= {'ipmi flag wait interrupted preserves canaries',
                         'ipmi queued message after signal or peer exit',
                         'ipmi flag lifecycle destroy client'}
            return required <= set(got) and codes.get('killed-server-rc') == 137
        required |= {'ipmi exited flag client retains flag set', 'ipmi exited flag client rejects send',
                     'ipmi destroy session', 'ipmi 202 B0 record stops dispatcher', 'ipmi destroy server'}
        if mode == 'flag-clientdeath':
            return required <= set(got) and codes.get('killed-client-rc') == 137
        required |= {'ipmi EINTR in signal mcontext', 'ipmi flag wait interrupted preserves canaries',
                     'ipmi flag usable after signal', 'ipmi queued message after signal or peer exit',
                     'ipmi flag lifecycle set after signal', 'ipmi flag lifecycle destroy client'}
        return required <= set(got)
    if mode == 'reject':
        return (got.count('ipmi handshake has separate result') == 1
                and got.count('ipmi 201 record and untouched tails') == 1
                and got.count('ipmi rejected client destroyed') == 1
                and 'ipmi 202 B0 record stops dispatcher' in got
                and 'ipmi destroy server' in got)
    common = {'ipmi handshake has separate result', 'ipmi destroy session',
              'ipmi 202 B0 record stops dispatcher', 'ipmi destroy server'}
    if not common <= set(got):
        return False
    if mode == 'clientdeath':
        return 'ipmi client death rejects delivered reply' in got
    if mode == 'signal-invoke' and not {
            'ipmi EINTR in signal mcontext', 'ipmi delivered invoke interrupted',
            'ipmi interrupted invoke retry consumes reply',
            'ipmi session usable after signal'} <= set(got):
        return False
    required = {'ipmi live connection keeps server EBUSY', 'ipmi 0x30013 opaque 12-byte response',
                'ipmi disconnect 310/222', 'ipmi destroy client',
                'ipmi stale KID returns ENOENT', 'ipmi missing name timeout EAGAIN'}
    if mode == 'normal' and 'ipmi 0x10 diagnostic event' not in got:
        return False
    if mode == 'normal':
        for name in ('ipmi S22 create size 24',
                     'ipmi S22 raw getter userData', 'ipmi S22 destroy size 24 client',
                     'ipmi S22 create size 23', 'ipmi S22 destroy size 23 client'):
            if got.count(name) != 1:
                return False
    if mode.startswith('step2-'):
        if out.splitlines().count('IPMI-CONNECT-RETURNED') != 1:
            return False
        required |= {'ipmi connect session config slot is zero',
                     'ipmi server-local callbacks connect sync disconnect',
                     'ipmi zero discovery ESRCH and result channels',
                     'ipmi failed discovery releases client busy state'}
        if mode == 'step2-null':
            required.add('ipmi pending discovery destroy EBUSY without cancellation')
    return (required <= set(got) and got.count('ipmi two-process sync') == 10
            and got.count('ipmi 201 record and untouched tails') == (14 if mode == 'terminate' else 13)
            and (mode != 'terminate' or {'ipmi terminateConnection',
                                       'ipmi A0 does not complete disconnect'} <= set(got)))


# Every wait is bounded. A failed prerequisite exits the subshell through the
# trap, which kills and reaps both exec'd images and closes control FIFOs.
PRELUDE = r'''
(
set -u
p=/tmp/op-ipmi-$$
s= c=
cleanup() {
    [ -z "$s" ] || { kill -KILL "$s" 2>/dev/null || :; wait "$s" 2>/dev/null || :; }
    [ -z "$c" ] || { kill -KILL "$c" 2>/dev/null || :; wait "$c" 2>/dev/null || :; }
    if [ -n "$s$c" ]; then
        echo FAIL-ipmi-incomplete
        cat "$p.s" "$p.c" 2>/dev/null || :
    fi
    rm -f "$p.s" "$p.c" "$p.go" "$p.client"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
waitline() {
    i=0
    until grep -q "$1" "$2" 2>/dev/null; do
        i=$((i+1)); [ "$i" -lt 100 ] || { echo FAIL-ipmi-wait; exit 1; }
        sleep .05
    done
}
waitblocked() {
    i=0
    until ps -H -o wchan= -p "$1" | grep -q '^ *ipmi *$'; do
        i=$((i+1)); [ "$i" -lt 100 ] || { echo FAIL-ipmi-block; exit 1; }
        sleep .05
    done
}
'''


def pair_command(mode):
    # FIFO RDWR opens never wait for a counterpart. Child processes inherit
    # only their intended read side; parent holds the write descriptors.
    cmd = PRELUDE + '\n'
    if mode in ('reject', 'clientdeath', 'signal-invoke', 'serverdeath') or mode.startswith(('step2-', 'flag-')):
        cmd += 'mkfifo "$p.go"; exec 3<>"$p.go"\n'
        server_in = '<&3 3<&-'
    else:
        server_in = '</dev/null'
    if mode in ('terminate', 'step2-null'):
        cmd += 'mkfifo "$p.client"; exec 4<>"$p.client"\n'
        client_in = '<&4 4<&-'
    else:
        client_in = '</dev/null'
    cmd += f'./ipmi_server {mode} {server_in} >"$p.s" 2>&1 & s=$!\n'
    cmd += ('waitline IPMI-PUBLISH-GATED "$p.s"\n' if mode == 'step2-null'
            else 'waitline IPMI-READY "$p.s"\n')
    cmd += f'./ipmi_client {mode} {client_in} >"$p.c" 2>&1 & c=$!\n'
    if mode == 'reject':
        # Successful exit includes the checked op 3 removal. Never release the
        # server on a failed client; cleanup kills/reaps it instead.
        cmd += ('wait "$c"; rc=$?; echo client-rc=$rc; c=\n'
                '[ "$rc" -eq 0 ] || exit 1\nprintf G >&3\n')
    elif mode.startswith('flag-'):
        cmd += 'waitline IPMI-FLAG-QUEUED "$p.s"\nwaitline IPMI-FLAG-WAITING "$p.c"\nwaitblocked "$c"\n'
        if mode == 'flag-serverdeath':
            cmd += 'kill -KILL "$s"; wait "$s"; echo killed-server-rc=$?; s=\necho server-rc=0\n'
        elif mode == 'flag-clientdeath':
            cmd += 'kill -KILL "$c"; wait "$c"; echo killed-client-rc=$?; c=\necho client-rc=0\nprintf G >&3\n'
        else:
            cmd += 'kill -USR1 "$c"\nwaitline IPMI-FLAG-INTERRUPTED "$p.c"\nprintf G >&3\n'
            cmd += 'wait "$c"; echo client-rc=$?; c=\nprintf G >&3\n'
    elif mode.startswith('step2-'):
        cmd += 'waitline IPMI-CONNECTING "$p.c"\nwaitblocked "$c"\nsleep .12\n'
        if mode == 'step2-null':
            cmd += 'printf G >&4\nwaitline IPMI-DESTROY-CHECKED "$p.c"\n'
        cmd += ('printf G >&3\nwaitline IPMI-CONNECT-DELIVERED "$p.s"\n'
                'waitblocked "$c"\nsleep .12\n'
                'if grep -q IPMI-CONNECT-RETURNED "$p.c"; then\n'
                '    echo FAIL-ipmi-connect-returned-before-accept; exit 1\n'
                'fi\nprintf G >&3\n')
    elif mode in ('clientdeath', 'signal-invoke', 'serverdeath'):
        cmd += 'waitline IPMI-DELIVERED "$p.s"\n'
        if mode == 'serverdeath':
            cmd += 'kill -KILL "$s"; wait "$s"; echo killed-server-rc=$?; s=\n'
        elif mode == 'clientdeath':
            cmd += 'kill -KILL "$c"; wait "$c"; echo killed-client-rc=$?; c=\n'
            cmd += 'echo client-rc=0\nprintf G >&3\n'
        else:
            cmd += 'waitblocked "$c"\nkill -USR1 "$c"\nwaitline IPMI-INTERRUPTED "$p.c"\nprintf G >&3\n'
    elif mode == 'terminate':
        cmd += 'waitline IPMI-A0 "$p.s"\nprintf G >&4\n'
    cmd += '[ -z "$c" ] || { wait "$c"; echo client-rc=$?; c=; }\n'
    if mode == 'serverdeath':
        cmd += 'echo server-rc=0\n'
    else:
        cmd += '[ -z "$s" ] || { wait "$s"; echo server-rc=$?; s=; }\n'
    cmd += 'cat "$p.s" "$p.c"\n)'
    return cmd


def signal_command(image, mode):
    return (PRELUDE + f'\n./{image} {mode} >"$p.s" 2>&1 & s=$!\n'
            + ('waitline IPMI-READY "$p.s"\n' if image == 'ipmi_server'
               else 'waitline IPMI-WAITING "$p.s"\n')
            + 'waitblocked "$s"\nkill -USR1 "$s"\nwait "$s"; echo signal-rc=$?; s=\ncat "$p.s"\n)')


def check_ipmi(r, rc_of, jail=''):
    """jail: the command prefix that runs the two-image shells in the Sony jail (run.py J,
    op-gf6.24); ipmi_native stays in prison0."""
    pre = jail + ' ' if jail else ''
    for mode in ('normal', 'reject', 'terminate', 'serverdeath', 'clientdeath', 'signal-invoke',
                 'step2-zero', 'step2-null', 'step2-finite'):
        out = r.sh(pre + 'timeout -k 2 20 sh -c ' + shell_quote(pair_command(mode)), timeout=40)
        r.image('tests/orbis/images/ipmi_client.c', out)
        r.image('tests/orbis/images/ipmi_server.c', out)
        if mode == 'serverdeath':
            good = (rc_of(out).get('killed-server-rc') == 137 and rc_of(out).get('client-rc') == 0
                    and 'ipmi server death wakes sync client' in markers(out) and 'FAIL' not in out)
        else:
            good = pair_ok(out, mode, rc_of)
            if mode == 'clientdeath':
                good = good and rc_of(out).get('killed-client-rc') == 137
        r.check('IPMI two Orbis processes: ' + mode, good, out)
    for image, mode in (('ipmi_server', 'signal-receive'), ('ipmi_client', 'signal-connect')):
        out = r.sh(pre + 'timeout -k 2 20 sh -c ' + shell_quote(signal_command(image, mode)),
                   timeout=40)
        r.check('IPMI EINTR: ' + mode, rc_of(out).get('signal-rc') == 0
                and 'ipmi EINTR in signal mcontext' in markers(out) and 'FAIL' not in out, out)
    out = r.sh('./ipmi_native; echo native-ipmi-rc=$?')
    r.image('tests/orbis/images/ipmi_native.c', out)
    r.check('IPMI native ABI rejection', rc_of(out).get('native-ipmi-rc') == 0
            and 'ipmi native process rejected' in markers(out) and 'FAIL' not in out, out)
    # Measure live malloc allocations in prison0, after the domain is warmed.
    # The Sony jail shell cannot inspect the host allocator. Require an actual
    # sce_ipmi row so a missing counter cannot masquerade as zero usage.
    counter = "vmstat -m | awk '$1 == \"sce_ipmi\" { print \"ipmi-inuse=\" $2 }'"
    before = rc_of(r.sh(counter)).get('ipmi-inuse')
    for mode in ('flag-signal', 'flag-clientdeath', 'flag-serverdeath'):
        out = r.sh(pre + 'timeout -k 2 20 sh -c ' + shell_quote(pair_command(mode)), timeout=40)
        r.image('tests/orbis/images/ipmi_client.c', out)
        r.image('tests/orbis/images/ipmi_server.c', out)
        after = rc_of(r.sh(counter)).get('ipmi-inuse')
        r.check('IPMI flags signal/exit with queued message: ' + mode,
                pair_ok(out, mode, rc_of) and before is not None and after == before, out)


def shell_quote(text):
    import shlex
    return shlex.quote(text)


def step3_command(public=False):
    kind = 'public' if public else 'raw'
    binary = 'ipmi_step3_public' if public else 'ipmi_step3'
    return (PRELUDE + f'\n./{binary} server {kind} >"$p.s" 2>&1 & s=$!\n'
            'waitline IPMI-READY "$p.s"\n'
            f'./{binary} client {kind} >"$p.c" 2>&1 & c=$!\n'
            'wait "$c"; echo client-rc=$?; c=\n'
            'wait "$s"; echo server-rc=$?; s=\ncat "$p.s" "$p.c"\n)')


def step3_ok(out, rc_of, public=False):
    got = markers(out)
    return ('FAIL' not in out and rc_of(out).get('client-rc') == 0
            and rc_of(out).get('server-rc') == 0
            and got.count('ipmi step3 mixed mode matrix') == 20
            and got.count('ipmi step3 own computed status') == 2
            and got.count('ipmi step3 client EFAULT retains result') == 2
            and got.count('ipmi step3 retry consumes retained result') == 2
            and got.count('ipmi step3 session usable after fault') == 2
            and got.count('ipmi step3 excess response retained') == 2
            and got.count('ipmi step3 faulting reply retained') == 2
            and got.count('ipmi step3 r41 shape gets own reply') == 1
            and got.count('ipmi step46 raw unresolved preserves outputs') == 4
            and {'ipmi step3 exactly once callbacks', 'ipmi step3 disconnect',
                 'ipmi step3 destroy client', 'ipmi step3 destroy session',
                 'ipmi step3 destroy server'} <= set(got)
            and (not public or {'ipmi step3 original dispatcher',
                 'ipmi step3 dispatcher shutdown', 'ipmi step3 session identity'} <= set(got)))


def staged_system(body):
    # Same firmware staging as title_guest, restored even on watchdog failure.
    # This native shell swaps /system in prison0, before starting the Sony pair.
    return ('''(
set -eu
test -d /root/title/system && test ! -e /root/title/ipmi-test-system
mv -f /system /root/title/ipmi-test-system
restore() {
    [ ! -e /system ] || mv -f /system /root/title/system
    mv -f /root/title/ipmi-test-system /system
}
trap restore EXIT
mv -f /root/title/system /system
''' + body + '\n)')


def public_command(jail, command, timeout=30):
    return staged_system(jail + f' timeout -k 2 {timeout} sh -c ' + shell_quote(command))


def public_step3_command(jail):
    return public_command(jail, step3_command(True))


def check_step3(r, rc_of, jail='', title=None):
    pre = jail + ' ' if jail else ''
    out = r.sh(pre + 'timeout -k 2 20 sh -c ' + shell_quote(step3_command()), timeout=40)
    r.image('tests/orbis/images/ipmi_step3.c', out)
    r.check('IPMI step3: mixed raw modes, faults and own callback', step3_ok(out, rc_of), out)
    name = 'IPMI step3: original public overloads and dispatcher'
    # Plan records the check even without firmware. A runtime SKIP is explicit.
    if not title or not title.get('staged'):
        r.skip(name, 'Sony firmware/title inputs absent; set OP_PS4_FW and ORBIS_KIT_DIR')
        return
    out = r.sh(public_step3_command(jail), timeout=50)
    r.image('tests/orbis/images/ipmi_step3.c', out)
    r.check(name, step3_ok(out, rc_of, public=True), out)


def step46_command(public=False):
    image = './ipmi_step46_public' if public else './ipmi_step46'
    suffix = ' public' if public else ''
    return (PRELUDE + '\nmkfifo "$p.go" "$p.client"; exec 3<>"$p.go"; exec 4<>"$p.client"\n'
            + f'{image} server{suffix} >"$p.s" 2>&1 & s=$!\n'
            + 'waitline IPMI-C46-READY "$p.s"\n'
            + f'{image} client{suffix} >"$p.c" 2>&1 & c=$!\n'
            + 'wait "$c"; echo client-rc=$?; c=\nwait "$s"; echo server-rc=$?; s=\n'
            + 'cat "$p.s" "$p.c"\n)')


def step46_ok(out, rc_of):
    got = markers(out)
    expected = {f'ipmi c46 seq {i}' for i in range(1, 88)}
    seqs = [m for m in got if m.startswith('ipmi c46 seq ')]
    return ('FAIL' not in out and rc_of(out).get('client-rc') == 0
            and rc_of(out).get('server-rc') == 0 and len(seqs) == 87
            and set(seqs) == expected
            and got.count('ipmi c46 client teardown') == 1
            and got.count('ipmi c46 server teardown') == 1
            and got.count('ipmi c46 zero wait poll preserves canaries') == 8
            and got.count('ipmi c46 zero set preserves canaries') == 1
            and got.count('ipmi c46 zero masks preserve state') == 1)


def public_step46_command(jail):
    return public_command(jail, step46_command(True))


def check_step46(r, rc_of, jail='', title=None):
    pre = jail + ' ' if jail else ''
    out = r.sh(pre + 'timeout -k 2 20 sh -c ' + shell_quote(step46_command()), timeout=40)
    r.image('tests/orbis/images/ipmi_step46.c', out)
    r.check('IPMI C46: retail seq 1–87 raw replay', step46_ok(out, rc_of), out)
    name = 'IPMI C46: retail seq 1–87 original public replay'
    if not title or not title.get('staged'):
        r.skip(name, 'Sony firmware/title inputs absent; set OP_PS4_FW and ORBIS_KIT_DIR')
        return
    out = r.sh(public_step46_command(jail), timeout=50)
    r.image('tests/orbis/images/ipmi_step46.c', out)
    r.check(name, step46_ok(out, rc_of), out)


def step57_command(scenario='normal', public=False):
    image = './ipmi_step57_public' if public else './ipmi_step57'
    suffix = ' public' if public else ''
    cmd = (PRELUDE + '\nmkfifo "$p.go" "$p.client"; exec 3<>"$p.go"; exec 4<>"$p.client"\n'
           + f'{image} server {scenario}{suffix} >"$p.s" 2>&1 & s=$!\n'
           + 'waitline IPMI-57-READY "$p.s"\n'
           + f'{image} client {scenario}{suffix} >"$p.c" 2>&1 & c=$!\n')
    if scenario != 'normal':
        cmd += 'waitline IPMI-57-DELIVERED "$p.s"\nwaitline IPMI-57-WAITING "$p.c"\nwaitblocked "$c"\n'
        if scenario.endswith('serverdeath'):
            cmd += 'kill -KILL "$s"; wait "$s"; echo killed-server-rc=$?; s=\necho server-rc=0\n'
        elif scenario.endswith('clientdeath'):
            cmd += ('kill -KILL "$c"; wait "$c"; echo killed-client-rc=$?; c=\necho client-rc=0\n'
                    "printf '\\001\\000\\000\\000' >&3\n")
        else:
            cmd += ('kill -USR1 "$c"\nwaitline IPMI-57-INTERRUPTED "$p.c"\n'
                    'wait "$c"; echo client-rc=$?; c=\n'
                    "printf '\\001\\000\\000\\000' >&3\n")
    return (cmd + '[ -z "$c" ] || { wait "$c"; echo client-rc=$?; c=; }\n'
            '[ -z "$s" ] || { wait "$s"; echo server-rc=$?; s=; }\ncat "$p.s" "$p.c"\n)')


def step57_ok(out, rc_of, scenario='normal', public=False):
    got = markers(out)
    if ('FAIL' in out or rc_of(out).get('client-rc') != 0
            or rc_of(out).get('server-rc') != 0):
        return False
    if scenario == 'normal':
        counts = {'ipmi step57 async framing': 2 if public else 4,
                  'ipmi step57 async fault retained': 1 if public else 2,
                  'ipmi step57 async computed result': 2 if public else 4}
        required = {'ipmi step57 mode12 null wait', 'ipmi step57 mode12 clears word',
                    'ipmi step57 queue timeout', 'ipmi step57 blocking queue wake',
                    'ipmi step57 short queue retains head', 'ipmi step57 queue fault retains head',
                    'ipmi step57 128 delete before reply', 'ipmi step57 128 disconnects complete',
                    'ipmi step57 destroy client', 'ipmi step57 destroy server'}
        return required <= set(got) and all(got.count(k) == n for k, n in counts.items())
    if scenario.endswith('serverdeath'):
        return (rc_of(out).get('killed-server-rc') == 137
                and {'ipmi step57 queue death wakes', 'ipmi step57 destroy client'} <= set(got))
    required = {'ipmi step57 peer death reclaimed session', 'ipmi step57 destroy server'}
    if scenario.endswith('clientdeath'):
        return rc_of(out).get('killed-client-rc') == 137 and required <= set(got)
    required |= {'ipmi EINTR in signal mcontext', 'ipmi step57 queue signal preserves outputs',
                 'ipmi step57 destroy client'}
    return required <= set(got)


def check_step57(r, rc_of, jail='', title=None):
    pre = jail + ' ' if jail else ''
    counter = "vmstat -m | awk '$1 == \"sce_ipmi\" { print \"ipmi-inuse=\" $2 }'"
    for scenario in ('normal', 'queue-signal', 'queue-clientdeath', 'queue-serverdeath',
                     'flag-clientdeath', 'flag-serverdeath'):
        before = rc_of(r.sh(counter)).get('ipmi-inuse')
        out = r.sh(pre + 'timeout -k 2 40 sh -c ' + shell_quote(step57_command(scenario)), timeout=55)
        after = rc_of(r.sh(counter)).get('ipmi-inuse')
        r.image('tests/orbis/images/ipmi_step57.c', out)
        r.check('IPMI step57: ' + scenario, step57_ok(out, rc_of, scenario)
                and before is not None and after == before, out)
    name = 'IPMI step57: original async, flag and blocking get wrappers'
    if not title or not title.get('staged'):
        r.skip(name, 'Sony firmware/title inputs absent; set OP_PS4_FW and ORBIS_KIT_DIR')
        return
    before = rc_of(r.sh(counter)).get('ipmi-inuse')
    out = r.sh(public_command(jail, step57_command(public=True)), timeout=50)
    after = rc_of(r.sh(counter)).get('ipmi-inuse')
    r.check(name, step57_ok(out, rc_of, public=True)
            and before is not None and after == before, out)


def step78_command(case):
    cmd = (PRELUDE + '\nmkfifo "$p.go" "$p.client"; exec 3<>"$p.go"; exec 4<>"$p.client"\n'
           + f'./ipmi_step78 server {case} <&3 3<&- 4<&- >"$p.s" 2>&1 & s=$!\n'
           + 'waitline IPMI78-READY "$p.s"\n'
           + f'./ipmi_step78 client {case} <&4 3<&- 4<&- >"$p.c" 2>&1 & c=$!\n')
    if case <= 7:
        marker = 'CONNECT' if case == 1 else 'DELIVERED' if case in (3, 5) else 'GATED'
        cmd += f'waitline IPMI78-{marker} "$p.s"\nwaitline IPMI78-WAITING "$p.c"\n'
        if case not in (4, 5):
            cmd += 'waitblocked "$c"\n'
        cmd += 'printf G >&3\nwait "$s"; echo server-rc=$?; s=\n'
        if case in (4, 5):
            cmd += 'printf G >&4\n'
    elif case <= 14:
        marker = 'CONNECT' if case == 8 else 'DELIVERED' if case in (10, 12) else 'GATED'
        cmd += f'waitline IPMI78-{marker} "$p.s"\n'
        if case != 8:
            cmd += 'waitline IPMI78-WAITING "$p.c"\n'
        if case not in (11, 12):
            cmd += 'waitblocked "$c"\n'
        cmd += ('kill -KILL "$c"; wait "$c"; echo killed-client-rc=$?; c=\n'
                'printf G >&3\n')
    elif case == 15:
        cmd += ('waitline IPMI78-DELIVERED "$p.s"\nwaitblocked "$c"\nkill -USR1 "$c"\n'
                'waitline IPMI78-INTERRUPTED "$p.c"\nprintf G >&3\n'
                'waitline IPMI78-REPLIED "$p.s"\nprintf G >&4\n'
                'wait "$c"; echo client-rc=$?; c=\nprintf G >&3\n')
    elif case == 16:
        cmd += ('waitline IPMI78-DELIVERED "$p.s"\nwaitblocked "$c"\nprintf G >&4\n'
                'waitline IPMI78-BUSY "$p.c"\nprintf G >&3\n'
                'wait "$s"; echo server-rc=$?; s=\n')
    else:
        cmd += ('waitline IPMI78-DELIVERED "$p.s"\nprintf G >&3\n'
                'wait "$s"; echo old-server-rc=$?; s=\nprintf G >&4\n'
                'waitline IPMI78-OLD-DEAD "$p.c"\ncat "$p.s"; : >"$p.s"\n'
                './ipmi_step78 server 17 restarted <&3 3<&- 4<&- >"$p.s" 2>&1 & s=$!\n'
                'waitline IPMI78-READY "$p.s"\nprintf G >&4\n'
                'waitline IPMI78-DELIVERED "$p.s"\nprintf G >&3\n')
    return (cmd + '[ -z "$c" ] || { wait "$c"; echo client-rc=$?; c=; }\n'
            '[ -z "$s" ] || { wait "$s"; echo server-rc=$?; s=; }\ncat "$p.s" "$p.c"\n)')


def step78_ok(out, rc_of, case):
    codes, got = rc_of(out), markers(out)
    if 'FAIL' in out or codes.get('server-rc') != (134 if case in (12, 16) else 0):
        return False
    if 8 <= case <= 14:
        if codes.get('killed-client-rc') != 137 or 'client-rc' in codes:
            return False
    elif codes.get('client-rc') != 0:
        return False
    required = set()
    if case not in (12, 16) and case >= 8:
        required.add('ipmi78 server cleanup')
    if case <= 7 or case in (16, 17):
        required.add('ipmi78 client cleanup')
    if case in (3, 5, 10, 12, 15, 16, 17):
        required.add('ipmi78 validated delivery')
    if case == 1:
        required.add('ipmi78 connect death writeback')
    if case in (2, 3, 16):
        required.add('ipmi78 sync error preserves outputs')
    if case in (4, 5, 11, 12, 17):
        if got.count('ipmi78 async error preserves outputs') != (3 if case == 17 else 1 if case in (11, 12) else 2):
            return False
    if case in (6, 7):
        required.add('ipmi78 wait death writeback')
    if case in (9, 10, 11, 13, 14):
        required.add('ipmi78 A0 and B0 drain')
    if case == 12 and out.splitlines().count('IPMI78-REPLIED') != 1:
        return False
    if case == 16 and out.splitlines().count('IPMI78-WOKE') != 1:
        return False
    if case in (15, 16):
        required.add('ipmi78 disconnect EBUSY unchanged')
    if case == 15:
        required |= {'ipmi EINTR in signal mcontext', 'ipmi78 late reply never writes old outputs'}
    if case == 17:
        if codes.get('old-server-rc') != 0 or got.count('ipmi78 validated delivery') != 2:
            return False
        required |= {'ipmi78 real new generation reply', 'ipmi78 clean disconnect',
                     'ipmi78 real disconnect reply'}
    return required <= set(got)


def check_step78(r, rc_of, jail=''):
    pre = jail + ' ' if jail else ''
    counter = "vmstat -m | awk '$1 == \"sce_ipmi\" { print \"ipmi-inuse=\" $2 }'"
    for case in range(1, 18):
        before = rc_of(r.sh(counter)).get('ipmi-inuse')
        out = r.sh(pre + 'timeout -k 2 20 sh -c ' + shell_quote(step78_command(case)), timeout=35)
        after = rc_of(r.sh(counter)).get('ipmi-inuse')
        r.image('tests/orbis/images/ipmi_step78.c', out)
        fatal_ok = True
        if case in (12, 16):
            diagnostic = r.sh("dmesg | sed -n '/^_ipmimgrRaiseException()/p' | tail -1")
            option = '04440000' if case == 12 else '02010006'
            fatal_ok = (f'_ipmimgrRaiseException(), signo=0xa0020320, opt32=0x{option}'
                        in diagnostic.splitlines())
            out += diagnostic
        r.check(f'IPMI C7 lifecycle case {case}', step78_ok(out, rc_of, case)
                and fatal_ok and before is not None and after == before, out)


def step8_command():
    return (PRELUDE + '\nmkfifo "$p.go" "$p.client"; exec 3<>"$p.go"; exec 4<>"$p.client"\n'
            './ipmi_step8 server <&3 3<&- 4<&- >"$p.s" 2>&1 & s=$!\n'
            'waitline IPMI8-READY "$p.s"\n'
            './ipmi_step8 client <&4 3<&- 4<&- >"$p.c" 2>&1 & c=$!\n'
            'waitline IPMI8-COLLECTED "$p.s"\nwaitline IPMI8-WAITING "$p.c"\nprintf G >&3\n'
            'waitline IPMI8-REPLIED "$p.s"\nprintf G >&4\n'
            'waitline IPMI8-RESUBMITTED "$p.c"\nprintf G >&3\n'
            'waitline IPMI8-RECOVERED "$p.s"\nprintf G >&4\n'
            'wait "$c"; echo client-rc=$?; c=\nprintf G >&3\n'
            'wait "$s"; echo server-rc=$?; s=\ncat "$p.s" "$p.c"\n)')


def step8_ok(out, rc_of):
    required = {'ipmi8 eight sessions four dispatchers', 'ipmi8 reversed sync replies',
                'ipmi8 nonnegative handshake results',
                'ipmi8 reversed async and isolated flags queues', 'ipmi8 teardown under load',
                'ipmi8 sync session isolation', 'ipmi8 exhaustion preserves outputs',
                'ipmi8 recovery and traffic isolation'}
    return ('FAIL' not in out and rc_of(out).get('client-rc') == 0
            and rc_of(out).get('server-rc') == 0
            and all(markers(out).count(marker) == 1 for marker in required))


def check_step8(r, rc_of, jail=''):
    pre = jail + ' ' if jail else ''
    counter = "vmstat -m | awk '$1 == \"sce_ipmi\" { print \"ipmi-inuse=\" $2 }'"
    before = rc_of(r.sh(counter)).get('ipmi-inuse')
    out = r.sh(pre + 'timeout -k 2 30 sh -c ' + shell_quote(step8_command()), timeout=45)
    after = rc_of(r.sh(counter)).get('ipmi-inuse')
    r.image('tests/orbis/images/ipmi_step8.c', out)
    r.check('IPMI step8: eight sessions, four dispatchers, reversal, exhaustion, recovery',
            step8_ok(out, rc_of) and before is not None and after == before, out)
