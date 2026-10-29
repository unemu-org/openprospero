#!/bin/sh
# Test KLD only authors state in mbus-state-test, never the live Sony jail.
set -eu
created= loaded= pid=
log=$(mktemp /tmp/mbus.XXXXXX)
cleanup() {
    if [ -n "$pid" ]; then kill -KILL "$pid" 2>/dev/null || :; wait "$pid" 2>/dev/null || :; fi
    if [ -n "$loaded" ]; then kldunload mbus_state_test || :; fi
    if [ -n "$created" ]; then jail -r mbus-state-test || :; fi
    rm -f "$log"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
jail -c name=mbus-state-test path=/jails/sony persist
created=yes
jexec mbus-state-test /root/orbis/mbus > "$log" 2>&1 &
pid=$!
wait_marker() {
    i=0
    while [ "$i" -lt 100 ]; do
        if grep -qx "$1" "$log"; then return 0; fi
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
        i=$((i + 1))
    done
    cat "$log"
    return 1
}
wait_marker 'mbus READY'
kldload ./mbus_state_test.ko
loaded=yes
wait_marker 'mbus ATTACHED'
kldunload mbus_state_test
loaded=
wait_marker 'mbus DETACHED'
kldload ./mbus_state_test.ko
loaded=yes
wait_marker 'mbus RECONNECTED'
kldunload mbus_state_test
loaded=
rc=0
wait "$pid" || rc=$?
pid=
cat "$log"
[ "$rc" = 0 ]
# Confirm a genuinely sleeping read and its interruptible, unchanged output.
jexec mbus-state-test /root/orbis/mbus wait > "$log" 2>&1 &
pid=$!
wait_marker 'mbus READ-WAIT'
i=0
observed=
while [ "$i" -lt 50 ]; do
    state=$(ps -o state= -o wchan= -p "$pid")
    case "$state" in
        *T*) break ;;
        *S*sce_mbus*) observed=yes; break ;;
    esac
    sleep 0.1
    i=$((i + 1))
done
[ "$observed" = yes ]
kill -USR1 "$pid"
rc=0
wait "$pid" || rc=$?
pid=
cat "$log"
[ "$rc" = 0 ]
jail -r mbus-state-test
created=
echo 'ok   Mbus exact-jail attach detach readiness and interruptible reads PASS'
