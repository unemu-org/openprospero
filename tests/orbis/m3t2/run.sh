# SPDX-License-Identifier: BSD-2-Clause
# Sourced in prison0 by m3t2_observer.command. Each invocation owns one leg.
m2_stop() {
    kill -TERM "$1" 2>/dev/null || :
    ( m2_timer=
      trap 'if [ -n "$m2_timer" ]; then kill -TERM "$m2_timer" 2>/dev/null || :; wait "$m2_timer" 2>/dev/null || :; fi; exit 0' HUP INT TERM
      sleep "${2:-2}" & m2_timer=$!
      wait "$m2_timer"; m2_timer=
      if kill -0 "$1" 2>/dev/null; then
        [ -z "${3:-}" ] || : > "$3"
        kill -KILL "$1" 2>/dev/null || :
      fi ) & m2_watchdog=$!
    wait "$1" 2>/dev/null; m2_stop_rc=$?
    kill -TERM "$m2_watchdog" 2>/dev/null || :
    wait "$m2_watchdog" 2>/dev/null || :
    return "$m2_stop_rc"
}
# Private numeric measurements, once per second on the large original leg.
# RSS is sampled, not a claim about exact peak allocation or an OOM diagnosis.
m2_sample() {
    m2_samples=0; m2_guest_rss=0; m2_trace_rss=0; m2_free_min=0
    m2_sample_sleep=
    trap 'if [ -n "$m2_sample_sleep" ]; then kill -TERM "$m2_sample_sleep" 2>/dev/null || :; wait "$m2_sample_sleep" 2>/dev/null || :; fi; exit 0' HUP INT TERM
    m2_page_bytes=$(sysctl -n hw.pagesize) || return 1
    while kill -0 "$m2_runner" 2>/dev/null; do
        m2_g=$(ps -o rss= -p "$m2_pid") || return 1
        m2_t=$(ps -o rss= -p "$m2_observer") || return 1
        m2_f=$(sysctl -n vm.stats.vm.v_free_count) || return 1
        [ "$m2_g" -le "$m2_guest_rss" ] || m2_guest_rss=$m2_g
        [ "$m2_t" -le "$m2_trace_rss" ] || m2_trace_rss=$m2_t
        if [ "$m2_samples" -eq 0 ] || [ "$m2_f" -lt "$m2_free_min" ]; then m2_free_min=$m2_f; fi
        m2_samples=$((m2_samples+1))
        printf 'M3T2-RESOURCES 1 %s %s %s %s %s ' "$m2_samples" "$m2_guest_rss" \
            "$m2_trace_rss" "$m2_free_min" "$m2_page_bytes" > "$m2_dir/resources.next"
        mv -f "$m2_dir/resources.next" "$m2_dir/resources"
        sleep 1 & m2_sample_sleep=$!
        wait "$m2_sample_sleep"; m2_sample_sleep=
    done
}
m2_cleanup() {
    m2_clean=0
    if [ -n "${m2_sampler:-}" ]; then
        m2_stop "$m2_sampler" >/dev/null 2>&1 || :
        m2_sampler=
    fi
    if [ -n "$m2_pid" ]; then
        kill -KILL "$m2_pid" 2>/dev/null || :
        m2_pid=
    fi
    if [ -n "$m2_runner" ]; then
        m2_stop "$m2_runner" >/dev/null 2>&1 || :
        m2_runner=
    fi
    if [ -n "$m2_observer" ]; then
        m2_stop "$m2_observer" 30 || m2_clean=1
        m2_observer=
    fi
    sysctl "debug.sce_xlate.exec_manifest=$m2_manifest" >/dev/null || m2_clean=1
    sysctl "debug.sce_xlate.match=$m2_match" "debug.sce_xlate.start_flags=$m2_flags" \
        "debug.sce_xlate.guest_signals=$m2_signals" "debug.sce_xlate.translator=$m2_translator" \
        "kern.coredump=$m2_core" >/dev/null || m2_clean=1
    if [ -n "${m2_dtrace_fraction:-}" ]; then
        sysctl "kern.dtrace.bufsize_max=$m2_dtrace_fraction" >/dev/null || m2_clean=1
    fi
    return "$m2_clean"
}
m2_main() (
    # No set -e: failure must still seal a red capture and restore every knob.
    m2_image=$1; m2_tier=$2
    case "$m2_image" in
        xlate_suspend_exact|xlate_suspend_rep|xlate_suspend_wait|xlate_suspend_exact_public|xlate_suspend_rep_public|xlate_suspend_wait_public|xlate_suspend_compile|xlate_suspend_compile_public|thread_suspend) ;;
        *) echo 'M3T2-ERROR controlled driver required'; exit 1 ;;
    esac
    case "$m2_tier" in native|interpreter|block|chain|region|helper|compile-deferral) ;; *) exit 78 ;; esac
    m2_dir=$(mktemp -d /tmp/m3t2.XXXXXXXX) || exit 1
    m2_run=$(uuidgen) || exit 1
    m2_manifest=$(sysctl -n debug.sce_xlate.exec_manifest && printf '.') || exit 1
    m2_manifest=${m2_manifest%.}; m2_manifest=${m2_manifest%?}
    m2_match=$(sysctl -n debug.sce_xlate.match) || exit 1
    m2_flags=$(sysctl -n debug.sce_xlate.start_flags) || exit 1
    m2_signals=$(sysctl -n debug.sce_xlate.guest_signals) || exit 1
    m2_translator=$(sysctl -n debug.sce_xlate.translator) || exit 1
    m2_core=$(sysctl -n kern.coredump) || exit 1
    m2_dtrace_fraction=
    m2_pid=; m2_runner=; m2_observer=; m2_sampler=
    trap 'm2_cleanup' EXIT
    trap 'exit 1' HUP INT TERM
    m2_buffer=2m; m2_switchrate=100hz
    if [ "$m2_image/$m2_tier" = thread_suspend/interpreter ]; then
        # Eight CPUs with double-buffered 16m principal buffers cost 256 MiB
        # before DTrace's userland formatting and the translated process.
        # Bound that allocation to 64 MiB and drain ten times as often. Own
        # and restore the cap; never silently shrink or tolerate drops.
        m2_dtrace_fraction=$(sysctl -n kern.dtrace.bufsize_max) || exit 1
        sysctl kern.dtrace.bufsize_max=32 >/dev/null || exit 1
        m2_buffer=4m; m2_switchrate=1000hz
    fi
    /root/orbis/m3t2-profile "$m2_tier" || exit 1
    m2_original=0
    [ "$m2_image" != thread_suspend ] || m2_original=1
    m2_select=$m2_image
    m2_block=0
    [ "$m2_tier" != block ] || m2_block=1
    m2_native=0
    [ "$m2_tier" != native ] || m2_select=
    [ "$m2_tier" != native ] || m2_native=1
    m2_destination=translated
    [ "$m2_tier" != native ] || m2_destination=native-oracle
    m2_row=$(printf '%s\t/jails/sony/root/orbis/%s' "$m2_destination" "$m2_image") || exit 1
    sysctl "debug.sce_xlate.exec_manifest=$m2_row" >/dev/null || exit 1
    sysctl "debug.sce_xlate.match=$m2_select" debug.sce_xlate.guest_signals=1 \
        debug.sce_xlate.translator=/root/orbis/orbis-xlate kern.coredump=0 >/dev/null || exit 1
    m2_bootfile=$(sysctl -n kern.bootfile) || exit 1
    m2_kernel=$(sha256 -q "$m2_bootfile") || exit 1
    kldstat -n orbis.ko >/dev/null || exit 1
    m2_module=
    for m2_path in /boot/kernel/orbis.ko /boot/modules/orbis.ko; do
        if [ -f "$m2_path" ]; then
            [ -z "$m2_module" ] || { echo 'M3T2-ERROR ambiguous module artifact'; exit 1; }
            m2_module=$(sha256 -q "$m2_path") || exit 1
        fi
    done
    [ -n "$m2_module" ] || exit 1
    m2_runtime=$(sha256 -q /root/orbis/orbis-xlate) || exit 1
    m2_binary=$(sha256 -q "/root/orbis/$m2_image") || exit 1
    set -- "$m2_image"
    case "$m2_image/$m2_tier" in
        xlate_suspend_exact/native|xlate_suspend_exact_public/native)
            set -- "$@" native-calibration ;;
    esac
    [ "$m2_image" != thread_suspend ] || set -- "$@" core
    timeout -k 2 300 sh -c '
        m2_path=$1; m2_mode=$2; shift 2
        echo $$ > "$m2_path"
        [ "$m2_mode" != native ] || kill -STOP $$
        exec proccontrol -m aslr -s disable jexec -d "$PWD" sony "./$@"
    ' sh "$m2_dir/pid" "$m2_tier" "$@" > "$m2_dir/stdout" 2>&1 & m2_runner=$!
    m2_i=0; m2_state=
    while [ "$m2_i" -lt 100 ]; do
        m2_pid=$(cat "$m2_dir/pid" 2>/dev/null)
        if [ -n "$m2_pid" ]; then
            m2_state=$(ps -o state= -p "$m2_pid") || m2_state=
            case "$m2_state" in *T*) break ;; esac
        fi
        kill -0 "$m2_runner" 2>/dev/null || break
        sleep 0.1; m2_i=$((m2_i+1))
    done
    case "$m2_state" in *T*) ;; *) echo 'M3T2-ERROR startup rendezvous'; exit 1 ;; esac
    printf 'M3T2-CAPTURE 2 %s 1 %s %s %s %s %s %s %s dtrace-monotonic-ns m3t2-v2\n' \
        "$m2_run" "$m2_image" "$m2_tier" "$m2_pid" "$m2_kernel" "$m2_module" "$m2_runtime" "$m2_binary"
    nm -n "/root/orbis/$m2_image" > "$m2_dir/symbols" || exit 1
    awk -v image="$m2_image" '$3 ~ /^sf_(exact_(inc|cmp|branch|end)|compile_(enter|cold|branch)|copy|rep_(copy|done)|handler_(loop|cmp|branch))$/ {print "M3T2-SYMBOL " image " " $3 " 0x" $1}' "$m2_dir/symbols"
    # No -p / pid provider: SELF is opaque to libproc. All rows come from
    # kernel SDT, including synchronous, explicitly gated XI REPORT witnesses.
    dtrace -C -Z -q -x "bufsize=$m2_buffer" -x "switchrate=$m2_switchrate" -x bufresize=manual -D "M2_TARGET=$m2_pid" -D "M2_NATIVE=$m2_native" -D "M2_BLOCK=$m2_block" -D "M2_ORIGINAL=$m2_original" -D "M2_RUN=\"$m2_run\"" -D 'M2_EXEC="1"' \
        -s /root/orbis/m3t2-observer.d -o "$m2_dir/trace" 2> "$m2_dir/err" & m2_observer=$!
    m2_i=0
    until grep -q '^M3T2-READY$' "$m2_dir/trace" 2>/dev/null || [ "$m2_i" -ge 100 ]; do
        kill -0 "$m2_observer" 2>/dev/null || break
        sleep 0.1; m2_i=$((m2_i+1))
    done
    grep -q '^M3T2-READY$' "$m2_dir/trace" 2>/dev/null || { cat "$m2_dir/err"; exit 1; }
    if [ "$m2_image/$m2_tier" = thread_suspend/interpreter ]; then
        m2_sample & m2_sampler=$!
    fi
    kill -CONT "$m2_pid" || exit 1
    wait "$m2_runner"; m2_status=$?; m2_runner=; m2_pid=
    # A large final buffer drain can exceed the target's two-second grace.
    # Record whether our own bounded flush watchdog caused SIGKILL.
    m2_stop "$m2_observer" 30 "$m2_dir/tracer-watchdog"; m2_trace_rc=$?; m2_observer=
    if [ -n "$m2_sampler" ]; then
        m2_stop "$m2_sampler" >/dev/null 2>&1 || :; m2_sampler=
    fi
    sed '/^M3T2-READY$/d' "$m2_dir/trace"
    # An error/drop diagnostic is part of the capture and cannot be hidden by
    # a successful tracer exit. The strict parser rejects any such line.
    cat "$m2_dir/err"
    if [ "$m2_image/$m2_tier" = thread_suspend/interpreter ]; then
        [ -s "$m2_dir/resources" ] || { echo 'M3T2-ERROR missing resource measurements'; exit 1; }
        cat "$m2_dir/resources"
        if [ -f "$m2_dir/tracer-watchdog" ]; then echo 1; else echo 0; fi
    fi
    printf 'M3T2-STDOUT '
    od -An -tx1 -v "$m2_dir/stdout" | tr -d ' \n'
    printf '\n'
    m2_cleanup; m2_clean_rc=$?
    trap - EXIT
    printf 'M3T2-END %s %s %s\n' "$m2_status" "$m2_clean_rc" "$m2_trace_rc"
    # Capture is already transported to the host's private --out directory.
    rm -rf "$m2_dir"
)
