# SPDX-License-Identifier: BSD-2-Clause
# Sourced only in prison0. Private artifacts never enter the checkout.
m3_stop_observer() {
    [ -n "${m3_observer:-}" ] || return 0
    # An asynchronous shell child inherits SIGINT ignored. FreeBSD dtrace
    # preserves SIG_IGN, so SIGINT cannot request its END actions here.
    kill -TERM "$m3_observer" 2>/dev/null || :
    rm -f "$m3_dir/flush-ready"
    ( flush_sleep=
      trap 'if [ -n "$flush_sleep" ]; then kill -TERM "$flush_sleep" 2>/dev/null || :; wait "$flush_sleep" 2>/dev/null || :; fi; exit 0' HUP INT TERM
      sleep 20 & flush_sleep=$!
      # Parent cancellation must wait until the trap owns this sleeper.
      : > "$m3_dir/flush-ready"
      wait "$flush_sleep"; flush_sleep=
      if kill -KILL "$m3_observer" 2>/dev/null; then : > "$m3_dir/tracer-forced"; fi ) & m3_flush=$!
    wait "$m3_observer"; m3_trace_rc=$?; m3_observer=
    # A fast tracer can exit before the asynchronous helper installs its trap.
    # Killing it then can leave its sleep holding capture pipes for 20 seconds.
    while [ ! -f "$m3_dir/flush-ready" ] && kill -0 "$m3_flush" 2>/dev/null; do sleep 0.01; done
    kill -TERM "$m3_flush" 2>/dev/null || :; wait "$m3_flush" 2>/dev/null || :
}
m3_resume_runtime() {
    # The witness runtime has a second rendezvous after registration/config:
    # SIGSTOP before the first guest instruction. The observer is already READY.
    n=0
    while [ "$n" -lt 300 ]; do
        state=$(ps -o state= -p "$m3_pid") || return 0 # early exit: retain its failure
        case "$state" in *T*) kill -CONT "$m3_pid"; return $? ;; esac
        kill -0 "$m3_runner" 2>/dev/null || return 0
        sleep 0.1; n=$((n+1))
    done
    m3_stage=runtime-startup-timeout
    return 1
}
m3_drive_exec() {
    # These two authored legs stop before the controlled exec attempt. Only
    # the captured root is resumed; the native reaper retains tree ownership.
    n=0
    while [ "$n" -lt 300 ]; do
        state=$(ps -o state= -p "$m3_pid") || return 1
        case "$state" in *T*) break ;; esac
        kill -0 "$m3_runner" 2>/dev/null || return 1
        sleep 0.1; n=$((n+1))
    done
    [ "$n" -lt 300 ] || return 1
    case "$m3_argument" in
        missing-translator) replacement= ;;
        # Already staged, source/fixture-bound authored text, never a Sony file.
        postcommit) replacement=/root/orbis/xlate_fork_invalid ;;
        *) return 1 ;;
    esac
    sysctl "debug.sce_xlate.translator=$replacement" >/dev/null || return 1
    kill -CONT "$m3_pid"
}
m3_dump_trace() {
    [ "${m3_dumped:-0}" = 0 ] || return 0
    [ ! -f "$m3_dir/trace" ] || sed '/^M3T3-READY$/d; /^M3T3-ROWS /d' "$m3_dir/trace"
    [ ! -f "$m3_dir/err" ] || cat "$m3_dir/err"
    m3_dumped=1
}
m3_exit() {
    # Stop/wait before reading stderr: startup failures previously returned
    # only a missing trace-file grep error and hid the D compiler diagnostic.
    m3_cleanup
    printf 'M3T3-ERROR %s\n' "$m3_stage"
    m3_dump_trace
    rm -rf "$m3_dir"
}
m3_cleanup() {
    [ -z "${m3_dir:-}" ] || : > "$m3_dir/cancel"
    if [ -n "${m3_runner:-}" ]; then
        # Native owner observes cancel and kills/reaps the entire descendant
        # tree, including detached process groups and stopped children.
        wait "$m3_runner" || :
        m3_runner=
    fi
    if [ -n "${m3_observer:-}" ]; then
        m3_stop_observer
    fi
    if [ -n "${m3_sampler:-}" ]; then
        kill -TERM "$m3_sampler" 2>/dev/null || :
        wait "$m3_sampler" 2>/dev/null || :; m3_sampler=
    fi
    if [ "${m3_have_manifest:-0}" = 1 ]; then
        sysctl "debug.sce_xlate.exec_manifest=$m3_old_manifest" >/dev/null || m3_restore=1
        if [ -n "${m3_old_dtrace_fraction:-}" ]; then
            sysctl "kern.dtrace.bufsize_max=$m3_old_dtrace_fraction" >/dev/null || m3_restore=1
        fi
        sysctl "debug.sce_xlate.exec_strict=$m3_old_strict" \
            "debug.sce_xlate.start_flags=$m3_old_flags" \
            "debug.sce_xlate.guest_signals=$m3_old_signals" \
            "debug.sce_xlate.translator=$m3_old_translator" \
            "kern.coredump=$m3_old_core" >/dev/null || m3_restore=1
    fi
}
m3_sample() {
    samples=0; rss=0; threads=0; fds=0
    sample_sleep=
    trap 'if [ -n "$sample_sleep" ]; then kill -TERM "$sample_sleep" 2>/dev/null || :; wait "$sample_sleep" 2>/dev/null || :; fi; exit 0' HUP INT TERM
    while kill -0 "$m3_runner" 2>/dev/null; do
        # Fixed-point ancestry is measurement only. procctl, not this PID
        # enumeration, owns cleanup. RSS is sampled tree sum, not exact peak.
        # FreeBSD treats the rest of ONE -o argument after '=' as a header.
        LC_ALL=C ps -ax -o pid= -o ppid= -o rss= -o nlwp= > "$m3_dir/ps" || return 1
        awk 'NF!=4 || $1!~/^[0-9]+$/ || $2!~/^[0-9]+$/ || $3!~/^[0-9]+$/ || $4!~/^[0-9]+$/ {bad=1}
             END {exit bad}' "$m3_dir/ps" || return 1
        ids=$(awk -v root="$m3_pid" '{p[$1]=$2;r[$1]=$3;t[$1]=$4} END {
            own[root]=1; for(i=0;i<256;i++) {changed=0; for(x in p) if(own[p[x]]&&!own[x]) {own[x]=1;changed=1} if(!changed)break}
            for(x in own) if(x in p) printf "%s ",x
        }' "$m3_dir/ps") || return 1
        values=$(awk -v ids="$ids" 'BEGIN {n=split(ids,a);for(i=1;i<=n;i++)own[a[i]]=1}
            own[$1] {r+=$3;t+=$4} END {print r+0,t+0}' "$m3_dir/ps") || return 1
        set -- $values; r=$1; t=$2
        [ "$r" -le "$rss" ] || rss=$r
        [ "$t" -le "$threads" ] || threads=$t
        if [ -n "$ids" ]; then
            f=$(procstat -h -f $ids 2>/dev/null | wc -l | tr -d ' ')
            [ "$f" -le "$fds" ] || fds=$f
        fi
        # Missing/exited trees are not successful observations. A sample of
        # the parked root is required before release; keep sampling after go.
        if [ -n "$ids" ]; then
            samples=$((samples+1))
            printf '%s %s %s %s\n' "$samples" "$rss" "$threads" "$fds" > "$m3_dir/resources.next"
            mv -f "$m3_dir/resources.next" "$m3_dir/resources"
        fi
        sleep 0.1 & sample_sleep=$!
        wait "$sample_sleep"; sample_sleep=
    done
}
m3_main() (
    # Public staging uses set -eu. Failed waits are evidence to seal, and must
    # not abort capture or interrupt its EXIT cleanup halfway through.
    set +e
    umask 077
    m3_image=$1; m3_tier=$2; m3_header=$3; m3_argument=$4
    case "$m3_argument" in ''|busy|refusals|unselected) ;;
        missing-translator|postcommit) [ "$m3_image" = xlate_fork_exec ] && [ "$m3_tier" != native ] || exit 78 ;;
        *) exit 78 ;; esac
    case "$m3_image" in xlate_fork_exact|xlate_fork_resources|xlate_fork_peers|xlate_fork_signals|xlate_fork_exec|xlate_fork_public|thread_suspend) ;; *) exit 2 ;; esac
    case "$m3_tier" in native) m3_flags=0; m3_mode=native-oracle ;; interpreter) m3_flags=19456; m3_mode=translated ;;
        block|chain|helper) m3_flags=17408; m3_mode=translated ;;
        region) m3_flags=21504; m3_mode=translated ;;
        background) m3_flags=50176; m3_mode=translated ;; *) exit 78 ;; esac
    # Dedicated held632 fixture: compiler products and host libthr callbacks.
    # All generations inherit the same flags on reconstruction.
    if [ "$m3_image/$m3_tier" = xlate_fork_peers/block ]; then
        m3_flags=$((m3_flags | 8192))
    fi
    m3_dir=$(mktemp -d /tmp/m3t3.XXXXXXXX) || exit 1
    m3_observer=; m3_runner=; m3_sampler=; m3_restore=0; m3_have_manifest=0
    m3_dumped=0; m3_stage=setup
    trap 'm3_exit' EXIT
    trap 'exit 1' HUP INT TERM
    m3_old_strict=$(sysctl -n debug.sce_xlate.exec_strict) || exit 1
    m3_old_flags=$(sysctl -n debug.sce_xlate.start_flags) || exit 1
    m3_old_signals=$(sysctl -n debug.sce_xlate.guest_signals) || exit 1
    m3_old_translator=$(sysctl -n debug.sce_xlate.translator) || exit 1
    m3_old_core=$(sysctl -n kern.coredump) || exit 1
    m3_old_manifest=$(sysctl -n debug.sce_xlate.exec_manifest && printf '.') || exit 1
    m3_old_manifest=${m3_old_manifest%.}; m3_old_manifest=${m3_old_manifest%?}
    m3_have_manifest=1
    m3_manifest=$(printf '%s\t/jails/sony/root/orbis/%s' "$m3_mode" "$m3_image") || exit 1
    # Only the exec fixture enters additional Sony destinations. Keep the
    # unselected and invalid images absent so their ENOEXEC checks stay real.
    if [ "$m3_image" = xlate_fork_exec ] && [ "$m3_argument" != unselected ]; then
        m3_manifest="$m3_manifest
$(printf '%s\t/jails/sony/root/orbis/xlate_fork_translated\nnative-oracle\t/jails/sony/root/orbis/xlate_fork_oracle' "$m3_mode")"
    fi
    sysctl debug.sce_xlate.exec_strict=1 "debug.sce_xlate.exec_manifest=$m3_manifest" "debug.sce_xlate.start_flags=$m3_flags" \
        debug.sce_xlate.guest_signals=1 debug.sce_xlate.translator=/root/orbis/orbis-xlate kern.coredump=0 >/dev/null || exit 1
    set -- "./$m3_image"
    [ -z "$m3_argument" ] || set -- "$@" "$m3_argument"
    [ "$m3_image/$m3_tier" != xlate_fork_exact/native ] || set -- "$@" native
    [ "$m3_image" != thread_suspend ] || set -- "$@" full
    if [ "$m3_image" = xlate_fork_public ]; then
        test -s m3t3-public.delta || { echo 'M3T3-ERROR private libkernel stub plan missing'; exit 1; }
        set -- "$@" "$(cat m3t3-public.delta)"
    fi
    # timeout is itself a native FreeBSD reaper. It bounds even a broken
    # harness owner. The inner owner seals status and forced cleanup counts.
    # Last resort is KILL: timeout's normal TERM also sends CONT, which used
    # to release a stalled witness into guest execution during teardown.
    timeout -s KILL 200 ./m3t3_reaper "$m3_dir" 180 32 /usr/sbin/jexec -d "$PWD" sony "$@" \
        > "$m3_dir/stdout" 2>&1 & m3_runner=$!
    n=0
    while [ ! -s "$m3_dir/pid" ] && [ "$n" -lt 100 ]; do sleep 0.1; n=$((n+1)); done
    m3_pid=$(cat "$m3_dir/pid") || exit 1
    m3_kernel=$(sha256 -q "$(sysctl -n kern.bootfile)") || exit 1
    # Require one actual loaded module artifact; ambiguity is not normalized.
    kldstat -n orbis.ko >/dev/null || exit 1
    m3_module=; n=0
    for path in /boot/kernel/orbis.ko /boot/modules/orbis.ko; do
        if [ -f "$path" ]; then m3_module=$(sha256 -q "$path"); n=$((n+1)); fi
    done
    [ "$n" -eq 1 ] || exit 1
    m3_runtime=$(sha256 -q ./orbis-xlate) || exit 1
    m3_run=$(uuidgen) || exit 1
    printf 'M3T3-CAPTURE 1 %s,"root":%s,"run":"%s","kernel":"%s","module":"%s","runtime":"%s","producer":"m3t3-sdt-v2"}\n' \
        "${m3_header%?}" "$m3_pid" "$m3_run" "$m3_kernel" "$m3_module" "$m3_runtime"
    m3_detailed=1; [ "$m3_image" != thread_suspend ] || m3_detailed=0
    # DTrace refuses the per-CPU buffers under the default bufsize_max fraction
    # (ENOMEM at enable). Own and restore the cap like the M3t-2 observer;
    # bufresize=manual still fails instead of silently shrinking.
    m3_old_dtrace_fraction=$(sysctl -n kern.dtrace.bufsize_max) || exit 1
    sysctl kern.dtrace.bufsize_max=32 >/dev/null || exit 1
    m3_stage=observer-startup
    dtrace -C -Z -q -x bufsize=4m -x switchrate=1000hz -x bufresize=manual \
        -D "M3_ROOT=$m3_pid" -D "M3_DETAILED=$m3_detailed" -s ./m3t3-observer.d -o "$m3_dir/trace" 2> "$m3_dir/err" & m3_observer=$!
    n=0
    until grep -q '^M3T3-READY$' "$m3_dir/trace" 2>/dev/null || [ "$n" -ge 100 ]; do
        kill -0 "$m3_observer" 2>/dev/null || break
        sleep 0.1; n=$((n+1))
    done
    grep -q '^M3T3-READY$' "$m3_dir/trace" 2>/dev/null || exit 1
    m3_stage=capture
    m3_sample & m3_sampler=$!
    # Give the first (parked root) resource sample time to commit.
    n=0
    while [ ! -s "$m3_dir/resources" ] && [ "$n" -lt 100 ]; do sleep 0.1; n=$((n+1)); done
    [ -s "$m3_dir/resources" ] || { m3_stage=resource-startup; exit 1; }
    : > "$m3_dir/go"
    case "$m3_argument" in missing-translator|postcommit)
        m3_drive_exec || { m3_stage=controlled-exec-driver; exit 1; } ;;
    esac
    # PREATTACHED suppresses every runtime attachment stop, including new execs.
    # The native owner's go gate is released only after DTrace READY.
    wait "$m3_runner"; m3_runner_rc=$?; m3_runner=
    m3_stop_observer
    kill -TERM "$m3_sampler" 2>/dev/null || :
    wait "$m3_sampler" 2>/dev/null; m3_sample_rc=$?; m3_sampler=
    [ "$m3_sample_rc" -eq 0 ] || echo 'M3T3-ERROR resource-sampler'
    m3_dump_trace  # every error/drop is fatal to the strict decoder
    m3_stage=seal
    set -- $(sed -n 's/^M3T3-REAPER //p' "$m3_dir/stdout")
    [ "$#" -eq 8 ] || {
        case "$m3_runner_rc" in 124|137) echo 'M3T3-ERROR owner-timeout' ;; *) echo 'M3T3-ERROR native-reaper-seal-missing' ;; esac
        exit 1
    }
    guest=$1; forced=$2; cleanup=$3; descendants=$4; reaped=$5; limit=$6; processes=$7; wait_rss=$8
    case "$limit" in
        0) ;; 1) echo 'M3T3-ERROR leg-timeout' ;; 2) echo 'M3T3-ERROR process-limit' ;;
        3) echo 'M3T3-ERROR leg-cancelled' ;; *) echo 'M3T3-ERROR owner-monitor-failure' ;;
    esac
    m3_rows=$(sed -n 's/^M3T3-ROWS //p' "$m3_dir/trace")
    case "$m3_rows" in ''|*[!0-9]*) echo 'M3T3-ERROR observer-seal-missing'; m3_rows=0 ;; esac
    set -- $(cat "$m3_dir/resources")
    [ "$#" -eq 4 ] || exit 1
    # wait4 accounts even a target whose entire lifetime fits between samples.
    [ "$wait_rss" -le "$2" ] || set -- "$1" "$wait_rss" "$3" "$4"
    stdout=$(sed '/^M3T3-REAPER /d' "$m3_dir/stdout" | od -An -tx1 -v | tr -d ' \n')
    watchdog=0; [ ! -f "$m3_dir/tracer-forced" ] && [ "$limit" = 0 ] || watchdog=1
    m3_cleanup; trap - EXIT
    printf 'M3T3-END 1 {"rows":%s,"guest":%s,"tracer":%s,"cleanup":%s,"watchdog":%s,"descendants":%s,"reaped":%s,"rss_kib":%s,"samples":%s,"fds":%s,"threads":%s,"forced":%s,"processes":%s,"stdout":"%s"}\n' \
        "$m3_rows" "$guest" "$m3_trace_rc" "$((cleanup+m3_restore))" "$watchdog" "$descendants" "$reaped" "$2" "$1" "$4" "$3" "$forced" "$processes" "$stdout"
    rm -rf "$m3_dir"
)
