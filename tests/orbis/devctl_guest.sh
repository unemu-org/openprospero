#!/bin/sh
# Run in prison0 in the disposable VM. One devctl reader at a time.
set -eu
work=$(mktemp -d /tmp/orbis-devctl.XXXXXX)
pid= md=
cleanup() {
    if [ -n "$pid" ]; then
        kill -KILL "$pid" 2>/dev/null || :
        wait "$pid" 2>/dev/null || :
    fi
    if [ -n "$md" ]; then mdconfig -d -u "$md" || :; fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
no_holders() {
    test "$(sysrc -n devd_enable)" = NO
    test "$(sysrc -f /etc/rc.conf.d/devd -n devd_offcmd)" = :
    # Disabled devd normally destroys the queue. Refuse to read a disabled
    # queue: the pinned native driver can still retain stale boot records.
    test "$(sysctl -n hw.bus.devctl_queue)" -gt 0
    if pgrep -x devd; then echo 'FAIL host devd owns the single reader'; exit 1; fi
    fstat /dev/devctl > "$work/holders"
    test "$(wc -l < "$work/holders")" -eq 1 || { cat "$work/holders"; exit 1; }
}
await_line() {
    i=0
    until grep -qx "$1" "$work/log"; do
        if ! kill -0 "$pid" 2>/dev/null || [ "$i" -ge 100 ]; then
            cat "$work/log"; echo 'FAIL devctl reader did not become ready'; exit 1
        fi
        sleep 0.1; i=$((i + 1))
    done
}
event() {
    : > "$work/log"
    if [ "$1" = sony ]; then
        jexec -d "$PWD" sony ./devctl event > "$work/log" 2>&1 &
    else
        ./devctl_native event > "$work/log" 2>&1 &
    fi
    pid=$!
    await_line 'devctl EVENT_READY'
    # Same native exclusivity in either direction, across the jail boundary.
    if [ "$1" = sony ]; then ./devctl_native busy
    else jexec -d "$PWD" sony ./devctl busy; fi
    # A 1 MiB malloc-backed disk: no physical disk, mount or filesystem write.
    md=$(mdconfig -a -t malloc -s 1m)
    case "$md" in md[0-9]*) ;; *) echo 'FAIL unexpected md unit'; exit 1 ;; esac
    status=0
    wait "$pid" || status=$?
    pid=
    cat "$work/log"
    test "$status" -eq 0
    grep -F "cdev=$md" "$work/log"
    # Device events are visible, but the disk itself remains hidden.
    jexec sony test ! -e "/dev/$md"
    mdconfig -d -u "$md"
    md=
    echo "ok   devctl $1 reader received a host md event; disk stays hidden"
}
no_holders
test ! -L /jails/sony/dev/devctl
jexec sony test -c /dev/devctl
jexec sony test ! -e /dev/devctl2
event sony
event native
# Compare a fresh native open with the Sony open after all queued changes
# have been drained. No FIONBIO is issued by either raw-mode invocation.
raw_result=
for kind in sony native; do
    ./devctl_native drain
    : > "$work/log"
    if [ "$kind" = sony ]; then
        jexec -d "$PWD" sony ./devctl raw > "$work/log" 2>&1 &
    else
        ./devctl_native raw > "$work/log" 2>&1 &
    fi
    pid=$!
    await_line 'devctl RAW_READY'
    i=0
    while kill -0 "$pid" 2>/dev/null && [ "$i" -lt 100 ]; do
        # An immediate EAGAIN can exit between kill -0 and ps.
        state=$(ps -o state= -o wchan= -p "$pid") || break
        case "$state" in
            *T*) echo 'FAIL raw devctl reader stopped'; exit 1 ;;
            *S*"dev cv"*)
                echo "ok   devctl $kind raw flags-4 read blocks without FIONBIO"
                kill -USR1 "$pid"
                break ;;
        esac
        sleep 0.1; i=$((i + 1))
    done
    if [ "$i" -ge 100 ]; then
        cat "$work/log"
        echo "FAIL devctl raw wait was not observed: $state"
        exit 1
    fi
    status=0
    wait "$pid" || status=$?
    pid=
    cat "$work/log"
    test "$status" -eq 0
    if grep -qx 'devctl RAW_EAGAIN' "$work/log"; then observed=EAGAIN
    else grep -qx 'devctl RAW_BLOCKED' "$work/log"; observed=blocked; fi
    if [ -n "$raw_result" ]; then test "$raw_result" = "$observed"; fi
    raw_result=$observed
    echo "ok   devctl $kind raw flags-4 quiet result is $observed"
done
# Last close releases the native exclusive reader, and the rule survives applyset.
devfs -m /jails/sony/dev rule applyset
jexec -d "$PWD" sony ./devctl drain
./devctl_native drain
no_holders
echo 'ok   devctl host and Sony share native semantics; no reader left open'
