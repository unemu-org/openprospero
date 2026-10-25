#!/bin/sh
# The gate wraps this in timeout. Observe a real sleeping wait, never infer
# blocking from kill -0 or elapsed time (a SIGSTOPped child also stays alive).
set -u
log=$(mktemp /tmp/av_devices.XXXXXX) || exit 1
pid=
cleanup() {
    if [ -n "$pid" ]; then
        kill -KILL "$pid" 2>/dev/null || :
        wait "$pid" 2>/dev/null || :
    fi
    rm -f "$log"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
for mode in interrupt exit; do
    ./av_devices > "$log" 2>&1 &
    pid=$!
    i=0
    observed=0
    while [ "$i" -lt 50 ]; do
        state=$(ps -o state= -o wchan= -p "$pid")
        case "$state" in
            *T*) break ;;  # stopped is not blocked in read
            *S*sce_av*)
                if grep -qx 'av_devices READY' "$log"; then observed=1; break; fi ;;
        esac
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
        i=$((i + 1))
    done
    if [ "$observed" != 1 ]; then
        cat "$log"
        if ! kill -0 "$pid" 2>/dev/null; then
            wait "$pid"
            rc=$?
            pid=
            echo "FAIL av_devices exited before read readiness (status $rc)"
        else
            echo 'FAIL av_devices read did not enter an interruptible sleep'
        fi
        exit 1
    fi
    echo 'ok   av_devices read sleeps in sce_av wait channel and is not stopped'
    if [ "$mode" = interrupt ]; then
        kill -USR1 "$pid" || exit 1
        wait "$pid"
        rc=$?
        pid=
        cat "$log"
        [ "$rc" = 0 ] || exit 1
    else
        kill -KILL "$pid" || exit 1
        wait "$pid" 2>/dev/null
        rc=$?
        pid=
        [ "$rc" = 137 ] || exit 1
        echo 'ok   av_devices killed sleeping reader exits and is reaped'
    fi
done
