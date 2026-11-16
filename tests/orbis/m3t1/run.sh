# SPDX-License-Identifier: BSD-2-Clause
# Sourced by m3_command in prison0. H's base tracer owns syscall/census data;
# one per-leg tracer owns ALL m3 rows and their per-thread observer ordinals.
xl_run() {
    xl_fixture=$1; xl_mode=$2
    xl_destination=translated
    case "$xl_mode" in native1|native2) xl_destination=native-oracle ;; esac
    xl_row=$(printf '%s\t/jails/sony/root/orbis/%s' "$xl_destination" "$xl_fixture") || exit 1
    sysctl "debug.sce_xlate.exec_manifest=$xl_row" >/dev/null || exit 1
    xl_pid=; xl_state=
    : > /tmp/xl-run
    xl_timeout=60
    case "$xl_fixture" in *_public) xl_timeout=300 ;; esac
    ( timeout -k 2 "$xl_timeout" sh -c '
        printf "XL-PID %s %s %s\n" "$1" "$2" "$$"
        case "$2" in native*) kill -STOP $$ ;; esac
        exec proccontrol -m aslr -s disable jexec -d "$PWD" sony "./$1"
      ' sh "$xl_fixture" "$xl_mode" ) <&0 > /tmp/xl-run &
    xl_runner=$!
    xl_sampler=
    xl_i=0; xl_pid=
    # Native legs stop in the launcher before exec. Translated legs stop in
    # our initialized runtime before dispatch. Kernel probes need no libproc grab.
    until [ "$xl_i" -ge 100 ]; do
        xl_pid=$(awk 'NR == 1 {print $4}' /tmp/xl-run)
        if [ -n "$xl_pid" ]; then
            xl_state=$(ps -o state= -p "$xl_pid") || xl_state=
            case "$xl_state" in *T*) break ;; esac
        fi
        kill -0 "$xl_runner" 2>/dev/null || break
        sleep 0.1; xl_i=$((xl_i+1))
    done
    case "${xl_state:-}" in *T*) : ;; *) echo 'XL-ERROR: M3 rendezvous missing'; exit 1 ;; esac
    xl_tier=$(printf '%s' "$xl_mode" | tr _ -)
    set -- -D M3_OBSERVER -D "M3_PROFILE=\"$xl_tier\""
    case "$xl_mode" in native*) ;; *) set -- "$@" -D M3_RUNTIME ;; esac
    case "$xl_fixture" in signal_frame*) set -- "$@" -D M3_S28 ;; esac
    # -Z is needed for mutually exclusive native/runtime probes; missing rows
    # remain a red verdict. The readiness wait is bounded and not a witness.
    # Default temporal=yes merges CPU buffers by timestamp, which can reorder
    # a migrating thread's rows. The oracle reconstructs m3 order by ordinal.
    # A previous leg's readiness line must never satisfy this attachment.
    rm -f /tmp/m3-leg.dt /tmp/m3-leg.err
    dtrace -C -Z -q "$@" -D "M3_TARGET=$xl_pid" -s /root/orbis/m3t1-observer.d \
        -o /tmp/m3-leg.dt 2>/tmp/m3-leg.err & xl_observer=$!
    xl_i=0
    until grep -q '^M3-READY$' /tmp/m3-leg.dt 2>/dev/null || [ "$xl_i" -ge 100 ]; do
        kill -0 "$xl_observer" 2>/dev/null || break
        sleep 0.1; xl_i=$((xl_i+1))
    done
    if ! grep -q '^M3-READY$' /tmp/m3-leg.dt 2>/dev/null; then
        # This function exits before normal collection. Retain the compiler/
        # probe diagnostic in the private capture, including a missing file.
        echo 'XL-ERROR: M3 observer attach failed'
        cat /tmp/m3-leg.err
        exit 1
    fi
    # No -p: libproc refuses Orbis SELF executables. Resume only after BEGIN.
    kill -CONT "$xl_pid" 2>/dev/null || :
    if wait "$xl_runner"; then xl_status=0; else xl_status=$?; fi
    xl_runner=
    # The kernel-only tracer stays alive; TERM flushes the completed leg.
    xl_bounded_stop "$xl_observer"
    echo xl-m3-observer-rc=$?
    xl_observer=
    sed '/^M3-READY$/d' /tmp/m3-leg.dt >> /tmp/m3-all.dt
    cat /tmp/m3-leg.err >> /tmp/m3-all.err
    rm -f /tmp/m3-leg.dt /tmp/m3-leg.err
    head -n 1 /tmp/xl-run
    echo XL-OUT-BEGIN "$xl_fixture" "$xl_mode"
    tail -n +2 /tmp/xl-run | od -An -tx1 -v
    echo XL-OUT-END "$xl_fixture" "$xl_mode"
    echo XL-STATUS "$xl_fixture" "$xl_mode" "$xl_status"
    sysctl "debug.sce_xlate.exec_manifest=$xl_manifest" >/dev/null || exit 1
}
