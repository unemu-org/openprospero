#!/bin/sh
# Prison0 only. Stock sh on the command port and read-only virtio-9p exports.
# No service in the Sony jail. LNC owns launch and exit observation. A labelled
# prison0 SIGKILL shortcut handles the missing original termination boundary.
set -eu
J=${J:-/jails/sony}
R=${R:-/tmp/s24}
if [ -r /mnt/s24.conf ]; then . /mnt/s24.conf; fi

audio_snapshot() {
    [ "${AUDIO:-0}" = 1 ] || return 0
    # READ sound(4): verbose sndstat includes per-channel underrun counters.
    sysctl hw.snd.verbose=2 || return 1
    {
        echo "MEASURED sndstat $1 $(date -u '+%Y-%m-%dT%H:%M:%SZ')"
        cat /dev/sndstat
    } > "$R/dev-sndstat-$1.txt" || return 1
    cat "$R/dev-sndstat-$1.txt"
}

# Each stock diagnostic runs off the command UART, with time and size limits.
# No ptrace, gcore, debugger or signals to a title. Prefer the original launch
# service's PID: procstat -b may not resolve executable vnodes on p9fs.
stacks() {
    stacks_title=$(cat "$R/dev-active-title") || { echo 'stacks: no launched title'; return 1; }
    case $stacks_title in
    [A-Z][A-Z][A-Z][A-Z][0-9][0-9][0-9][0-9][0-9]) ;;
    *) echo 'stacks: invalid active title'; return 1 ;;
    esac
    stacks_jid=$(jls -j sony jid) || return 1
    case $stacks_jid in ''|*[!0-9]*|0) echo 'stacks: invalid Sony jail ID'; return 1 ;; esac
    stacks_dir=$(mktemp -d "$R/thread-stacks.XXXXXX") || return 1
    echo "dev-stacks begin title=$stacks_title jail=$stacks_jid"
    shutdown_probe "$stacks_dir/inventory" ps -ax -o jid= -o pid= -o comm=
    echo '=== dev-stacks inventory ==='
    cat "$stacks_dir/inventory"
    # Refuse an incomplete inventory, rather than capture a service.
    if ! grep -qx 'probe-status=0' "$stacks_dir/inventory"; then
        echo 'dev-stacks incomplete inventory'; return 1
    fi
    stacks_terminal=${PAD_TERMINAL:-/var/log/orbis-sony-console.log}
    shutdown_probe "$stacks_dir/service" awk -v title="$stacks_title" '
        function pid(s,    h,n,i) {
            if (!match(s, /pid=0[xX][[:xdigit:]]+/)) return 0
            h=tolower(substr(s,RSTART+6,RLENGTH-6)); n=0
            for (i=1;i<=length(h);i++) n=n*16+index("0123456789abcdef",substr(h,i,1))-1
            return n>1 && n<=2147483647 ? n : 0
        }
        /\[Syscore App\] createApp / {
            app=$0; sub(/^.*\[Syscore App\] createApp /,"",app)
            sub(/[^A-Z0-9].*$/,"",app)
            pending=(app==title)
            if (pending) selected=0
        }
        pending && (/\[Syscore App\] new pid=0[xX]/ || /\[AppMgr Trace\]: New Process, pid=0[xX]/) {
            selected=pid($0); pending=0
        }
        /\[Syscore App\] EVFILT_PROC NOTE_EXIT received/ {
            if (pid($0)==selected) selected=0
        }
        END {if (selected) printf "%.0f\n",selected}
    ' "$stacks_terminal"
    echo "=== dev-stacks launch service source=$stacks_terminal ==="
    cat "$stacks_dir/service"
    stacks_service_pid=
    if grep -qx 'probe-status=0' "$stacks_dir/service"; then
        stacks_service_pid=$(awk '/^[0-9]+$/ {print}' "$stacks_dir/service")
    fi
    echo "dev-stacks service-pid=${stacks_service_pid:-unavailable} (requires jail=$stacks_jid)"
    # Try the service PID first, cross-checked against the live jail inventory.
    # Fallback checks every jail process, without assuming its comm or argv.
    awk -v j="$stacks_jid" -v p="$stacks_service_pid" '
        $1==j && $2~/^[0-9]+$/ && $2>1 {if ($2==p) first=$2; else rest=rest $2 "\n"}
        END {if (first) print first; printf "%s",rest}
    ' \
        "$stacks_dir/inventory" > "$stacks_dir/pids"
    stacks_count=0
    while read -r stacks_pid; do
        shutdown_probe "$stacks_dir/bin-$stacks_pid" procstat -b "$stacks_pid"
        echo "=== dev-stacks executable pid=$stacks_pid ==="
        cat "$stacks_dir/bin-$stacks_pid"
        if grep -qx 'probe-status=0' "$stacks_dir/bin-$stacks_pid" &&
            awk -v p="$stacks_pid" -v s="$stacks_service_pid" -v t="/$stacks_title/eboot.bin" \
                '$1==p && (substr($NF,length($NF)-length(t)+1)==t || (p==s)) {found=1}
                 END {exit !found}' \
                "$stacks_dir/bin-$stacks_pid"; then
            stacks_count=$((stacks_count + 1))
            echo "dev-stacks target pid=$stacks_pid title=$stacks_title"
            shutdown_probe "$stacks_dir/kernel-$stacks_pid" procstat -kk "$stacks_pid"
            shutdown_probe "$stacks_dir/threads-$stacks_pid" procstat -t "$stacks_pid"
            shutdown_probe "$stacks_dir/waits-$stacks_pid" ps -H -p "$stacks_pid" \
                -o pid,tid,tdname,state,wchan,lockname
            shutdown_probe "$stacks_dir/fds-$stacks_pid" procstat -f "$stacks_pid"
            for stacks_part in kernel threads waits fds; do
                echo "=== dev-stacks $stacks_part pid=$stacks_pid ==="
                cat "$stacks_dir/$stacks_part-$stacks_pid"
            done
            case $(sysctl -n hw.machine_arch) in
            amd64)
                # Same non-stopping observer as syscore_stacks.sh. Scheduled
                # threads only: sleeping threads may have no PC sample at all.
                cat > "$stacks_dir/pc.d" <<'EOF'
#pragma D option quiet
#pragma D option bufsize=1m
#pragma D option dynvarsize=4m
profile-97, sched:::off-cpu
/pid == $1 && !pc_seen[tid] && pc_count[cpu] < 4096/ {
 pc_seen[tid] = 1; pc_count[cpu]++;
 printf("dev-stacks guest-pc sampled pid=%d tid=%d pc=0x%x\n", pid, tid, uregs[R_RIP]);
}
tick-1s { exit(0); }
EOF
                echo 'dev-stacks native PCs: scheduled threads only; compare TIDs with procstat -t for unsampled sleepers'
                shutdown_probe "$stacks_dir/pc-$stacks_pid" dtrace -Z -s "$stacks_dir/pc.d" "$stacks_pid"
                cat "$stacks_dir/pc-$stacks_pid" ;;
            *) echo 'dev-stacks guest-pc unavailable: no existing read-only per-thread XI PC snapshot interface' ;;
            esac
            [ "$stacks_pid" != "$stacks_service_pid" ] || break
        fi
    done < "$stacks_dir/pids"
    echo "dev-stacks end title=$stacks_title processes=$stacks_count"
    [ "$stacks_count" -gt 0 ] || { echo 'dev-stacks title exited or executable identity unavailable'; return 1; }
}

pad_source() {
    pad_idle || return 1
    case $1 in
    ready)
        gzip -dc "$R/dev-pad.gz" > "$R/dev-pad.sh" || return 1
        rm -f "$R/dev-pad.gz"; return ;;
    reset) : > "$R/dev-pad.gz" ;;
    append) ;;
    *) return 1 ;;
    esac
    printf '%s\n' "$2" | base64 -d >> "$R/dev-pad.gz"
}

pad_pid() {
    read -r pad_job pad_token < "$R/dev-pad.pid" || return 1
    case $pad_job in ''|*[!0-9]*|0|1) echo 'invalid pad job pid'; return 1 ;; esac
    case $pad_token in ''|*[!0-9a-f]*) echo 'invalid pad job token'; return 1 ;; esac
}

pad_running() {
    [ -f "$R/dev-pad.pid" ] || return 1
    [ "$(cat "$R/dev-pad.pid")" = "$pad_job $pad_token" ] || return 1
    # A reused PID is not our worker; require its command line marker.
    pad_args=$(ps -ww -p "$pad_job" -o args=) || return 1
    case $pad_args in
    *"sh "*"/dev-guest.sh pad-worker $pad_token"|*"sh "*"/syscore_dev_guest.sh pad-worker $pad_token")
        kill -0 "$pad_job" 2>/dev/null ;;
    *) return 1 ;;
    esac
}

pad_idle() {
    [ -f "$R/dev-pad.pid" ] || return 0
    pad_pid || return 1
    if pad_running; then
        echo "previous pad job still running (pid $pad_job); use dev pad --cancel"
        return 1
    fi
    rm -f "$R/dev-pad.pid"
}

pad() {
    pad_idle || return 1
    case $1 in ''|*[!0-9a-f]*) echo 'invalid pad job token'; return 1 ;; esac
    JID=$(jls -j sony jid) || return 1
    case $JID in ''|*[!0-9]*|0) echo 'invalid pad jail ID'; return 1 ;; esac
    pad_value=$(sysctl -n debug.s24_pad.control) || return 1
    PAD_START=${pad_value##*:}
    case $PAD_START in ''|*[!0-9]*) echo 'invalid pad clock'; return 1 ;; esac
    export PAD_START JID R
    # READ FreeBSD stable/15 bin/sh/jobs.c:145-177,870-944: monitor mode creates a
    # process group even without a tty. One job executes the authored script;
    # there is no lease or supervisor. The same shell script supplies a command
    # line marker for stale PID checks and owns cleanup after host disconnect.
    set -m
    sh "$0" pad-worker "$1" < /dev/null > "$R/dev-pad.journal" 2>&1 &
    pad_started=$!
    set +m
    # Wait until the worker has published its record/journal identity. A short
    # script may already have removed its PID record by the time we reply.
    pad_ticks=0
    until grep -q "^pad-job $pad_started $1$" "$R/dev-pad.journal"; do
        [ "$pad_ticks" -lt 30 ] || { echo 'pad worker did not start'; return 1; }
        sleep 0.1; pad_ticks=$((pad_ticks + 1))
    done
    echo "pad-job $pad_started $1"
}

pad_worker_exit() {
    pad_worker_rc=$?
    trap - EXIT
    set +e
    pad_neutral "$JID" 'worker cleanup'
    echo "pad-script-worker-rc=$pad_worker_rc"
    # Finish the journal before retiring our record so a replacement job can
    # reuse that journal without late writes from this worker.
    if [ "$(cat "$R/dev-pad.pid" 2>/dev/null)" = "$$ $pad_worker_token" ]; then
        rm -f "$R/dev-pad.pid"
    fi
    exit "$pad_worker_rc"
}

pad_worker() {
    pad_worker_token=$1
    trap pad_worker_exit EXIT
    trap 'exit 1' HUP INT TERM
    printf '%s %s\n' "$$" "$pad_worker_token" > "$R/dev-pad.pid"
    echo "pad-job $$ $pad_worker_token"
    . "$R/dev-pad.sh"
}

pad_status() {
    if [ -f "$R/dev-pad.pid" ] && pad_pid; then
        [ "$pad_token" = "$1" ] || { echo 'pad job replaced'; return 1; }
        if pad_running; then echo pad-script-pending; return 0; fi
    fi
    # Completion removes the PID record; the journal retains its generation.
    grep -Eq "^pad-job [0-9]+ $1$" "$R/dev-pad.journal" || { echo 'pad job replaced'; return 1; }
    cat "$R/dev-pad.journal"
}

pad_cancel() {
    pad_cancel_rc=0
    if [ -f "$R/dev-pad.pid" ]; then
        pad_pid || return 1
        if [ -n "$1" ] && [ "$pad_token" != "$1" ]; then
            echo 'pad job replaced; cancellation left the later job alone'
            return 0
        fi
        # A token alone does not make a reused PID safe to signal.
        if pad_running; then
            # Stop the whole job, including a sleep/sysctl child, before neutral.
            kill -KILL -- "-$pad_job" 2>/dev/null || :
            pad_ticks=0
            # After SIGKILL the marker can disappear before the children.
            while kill -0 -- "-$pad_job" 2>/dev/null && [ "$pad_ticks" -lt 30 ]; do
                sleep 0.1; pad_ticks=$((pad_ticks + 1))
            done
            if kill -0 -- "-$pad_job" 2>/dev/null; then
                echo "PAD CANCELLATION FAILED: job $pad_job still running"
                pad_cancel_rc=1
            else
                rm -f "$R/dev-pad.pid"
            fi
        else
            echo 'stale pad job record; no worker signalled'
            rm -f "$R/dev-pad.pid"
        fi
    elif [ -n "$1" ]; then
        echo 'no matching pad job; cancellation left later jobs alone'
        return 0
    fi
    pad_jid=$(jls -j sony jid) || { echo 'PAD NEUTRAL FAILED: cannot resolve jail'; return 1; }
    case $pad_jid in ''|*[!0-9]*|0) echo 'PAD NEUTRAL FAILED: invalid jail ID'; return 1 ;; esac
    pad_neutral "$pad_jid" cancelled || return 1
    return "$pad_cancel_rc"
}

pad_neutral() {
    pad_tries=0
    while [ "$pad_tries" -lt 3 ]; do
        pad_tries=$((pad_tries + 1))
        # Preserve attachment (including detached state), clear buttons only.
        pad_value=$(sysctl -n debug.s24_pad.control) || pad_value=
        pad_attached=${pad_value#*:}; pad_attached=${pad_attached%%:*}
        case $pad_attached in
        0|1)
            if sysctl -n "debug.s24_pad.control=$1:$pad_attached:00000000" > /dev/null; then
                echo "pad $2; neutral jid $1 attached $pad_attached (attempt $pad_tries)"
                return 0
            fi ;;
        esac
        echo "pad neutral attempt $pad_tries failed" >&2
        sleep 0.1
    done
    echo 'PAD NEUTRAL FAILED: buttons may still be held; retry dev pad --cancel' >&2
    return 1
}

# Follow the jail-owned nmdm drain, not prison0's UART/klog. The same file
# supplies the normal run's === terminal === export and the login gates.
terminal() {
    terminal_source=${PAD_TERMINAL:-/var/log/orbis-sony-console.log}
    echo "S24-DEV-TERMINAL source=$terminal_source"
    terminal_pipe=$R/dev-terminal.pipe
    mkfifo "$terminal_pipe"
    tail -n +1 -f "$terminal_source" > "$terminal_pipe" &
    terminal_pid=$!
    trap 'kill "$terminal_pid" 2>/dev/null || :; wait "$terminal_pid" 2>/dev/null || :; rm -f "$terminal_pipe"' EXIT
    trap 'exit 1' HUP INT TERM
    while IFS= read -r terminal_line; do
        printf 'S24-TERMINAL %s\n' "$terminal_line"
    done < "$terminal_pipe"
}

# Native prison0 diagnostics for a stuck rc.shutdown/jail removal. A timeout
# process can itself stick in a kernel walk, so also poll it and never wait on
# a live PID. Run probes in parallel to cover every surviving jail process.
shutdown_probe() {
    probe_log=$1; shift
    printf 'command: %s\n' "$*" > "$probe_log"
    (ulimit -f 2048; exec timeout --foreground -k 1 2 "$@") < /dev/null >> "$probe_log" 2>&1 & probe_pid=$!
    probe_ticks=0
    while kill -0 "$probe_pid" 2>/dev/null && [ "$probe_ticks" -lt 30 ]; do
        sleep 0.1; probe_ticks=$((probe_ticks + 1))
    done
    if kill -0 "$probe_pid" 2>/dev/null; then
        echo 'probe incomplete: 3s watchdog' >> "$probe_log"
        kill -KILL "$probe_pid" 2>/dev/null || :
    else
        probe_rc=0; wait "$probe_pid" || probe_rc=$?
        echo "probe-status=$probe_rc" >> "$probe_log"
    fi
}

shutdown_diagnostics() {
    diagnostic_dir=$R/shutdown-diagnostics
    mkdir -p "$diagnostic_dir"
    diagnostic_jid=${JID:-}
    if [ -f "$R/dev-jid" ]; then diagnostic_jid=$(cat "$R/dev-jid"); fi
    case $diagnostic_jid in ''|*[!0-9]*) diagnostic_jid= ;; esac
    shutdown_probe "$diagnostic_dir/jls.txt" jls & jls_probe=$!
    shutdown_probe "$diagnostic_dir/ps.txt" ps -axlww -J sony & ps_probe=$!
    # The dying jail may no longer resolve by name. Its original numeric JID
    # still identifies surviving threads, including the jail-owned drains.
    if [ -n "$diagnostic_jid" ]; then
        shutdown_probe "$diagnostic_dir/pids.txt" ps -ax -o jid= -o pid= & pids_probe=$!
    else
        shutdown_probe "$diagnostic_dir/pids.txt" ps -ax -J sony -o pid= & pids_probe=$!
    fi
    wait "$jls_probe"; wait "$ps_probe"; wait "$pids_probe"
    echo '=== shutdown jls ==='; cat "$diagnostic_dir/jls.txt"
    echo '=== shutdown ps -axlww -J sony ==='; cat "$diagnostic_dir/ps.txt"
    echo '=== shutdown jail PID inventory ==='; cat "$diagnostic_dir/pids.txt"
    diagnostic_pids=$(awk -v j="$diagnostic_jid" '
        j != "" && NF == 2 && $1 == j && $2 ~ /^[0-9]+$/ && $2 > 0 {print $2}
        j == "" && NF == 1 && $1 ~ /^[0-9]+$/ && $1 > 0 {print $1}
    ' "$diagnostic_dir/pids.txt")
    diagnostic_jobs=
    for diagnostic_pid in $diagnostic_pids; do
        shutdown_probe "$diagnostic_dir/procstat-$diagnostic_pid.txt" procstat -kk "$diagnostic_pid" &
        diagnostic_jobs="$diagnostic_jobs $!"
    done
    for diagnostic_job in $diagnostic_jobs; do wait "$diagnostic_job"; done
    for diagnostic_pid in $diagnostic_pids; do
        echo "=== shutdown procstat -kk $diagnostic_pid ==="
        cat "$diagnostic_dir/procstat-$diagnostic_pid.txt"
    done
    echo 'shutdown-diagnostics-complete'
}

# Signal only the direct step command and its timer. FreeBSD timeout's default
# reaper can wait for (and signal) descendants after the kicker has exited.
cancel_step() {
    [ -n "${step_pid:-}" ] || return 0
    command_pid=$(cat "$R/dev-pending")
    if [ -n "$command_pid" ]; then kill -TERM "$command_pid" 2>/dev/null || :; fi
    kill -TERM "$step_pid" 2>/dev/null || :
    sleep 2
    if [ -n "$command_pid" ]; then kill -KILL "$command_pid" 2>/dev/null || :; fi
    kill -KILL "$step_pid" 2>/dev/null || :
    # An uninterruptible guest syscall must not trap the control shell in wait.
    if ! kill -0 "$step_pid" 2>/dev/null; then
        wait "$step_pid" 2>/dev/null || :
    fi
    if [ -z "$command_pid" ] || ! kill -0 "$command_pid" 2>/dev/null; then
        rm -f "$R/dev-pending"
    fi
    step_pid=
}

step() {
    step_name=$1; shift
    step_log=$R/dev-$step_name.txt
    echo "dev-step $step_name entering (60s deadline)"
    # No child holds the control UART, even if timeout's own wait gets stuck.
    : > "$R/dev-pending"
    timeout --foreground -k 2 60 sh -c '
        printf "%s\n" "$$" > "$1" || exit 1
        shift; exec "$@"
    ' sh "$R/dev-pending" "$@" < /dev/null > "$step_log" 2>&1 &
    step_pid=$!
    trap 'cancel_step; exit 1' HUP INT TERM
    ticks=0
    while kill -0 "$step_pid" 2>/dev/null; do
        # The exit adapter logs before _exit; fail promptly even if process
        # teardown stalls after an already-known requester failure.
        if grep -Eq '^LNCKICK exit status 0x0*[1-9a-f][0-9a-f]*$' "$step_log"; then
            cat "$step_log"
            echo "dev step $step_name failed: LNCKICK exited nonzero"
            cancel_step
            return 1
        fi
        if [ "$ticks" -ge 63 ]; then
            cat "$step_log"
            echo "dev step $step_name timed out (63s watchdog; cancelling)"
            cancel_step
            return 1
        fi
        sleep 1
        ticks=$((ticks + 1))
    done
    step_rc=0
    wait "$step_pid" || step_rc=$?
    step_pid=
    rm -f "$R/dev-pending"
    cat "$step_log"
    if [ "$step_rc" -ne 0 ]; then
        case $step_rc in
        124|137) echo "dev step $step_name timed out (status $step_rc)" ;;
        *) echo "dev step $step_name failed (status $step_rc)" ;;
        esac
        return 1
    fi
}

kick() {
    printf '%s\n' "$title" > "$J/lnc_kick/title_id" || return 1
    printf '%s\n' "$1" > "$J/lnc_kick/action" || return 1
    step "$1" jexec -d /lnc_kick sony /lnc_kick/eboot.bin || return 1
    grep -qx 'LNCKICK exit status 0x0000000000000000' "$R/dev-$1.txt" || {
        echo "dev step $1 failed: missing successful LNCKICK exit"; return 1;
    }
}

fallback_candidates() {
    fallback_jid=$(jls -j sony jid) || return 1
    case $fallback_jid in ''|*[!0-9]*|0) echo 'invalid Sony jail ID'; return 1 ;; esac
    printf '%s\n' "$fallback_jid" > "$R/dev-fallback-jid"
    ps -ax -o jid= -o pid= -o lstart= -o comm= > "$R/dev-fallback-snapshot" || return 1
    # A name only limits the scan. It never authorizes a signal: the requester
    # must match the requested title's current LNC app ID through appinfo.
    awk -v j="$fallback_jid" '$1==j && $NF=="eboot.bin" {print $2}' \
        "$R/dev-fallback-snapshot" > "$J/lnc_kick/pids"
}

fallback_signal() {
    title=$1; fallback_pid=$2; fallback_app=$3
    case $fallback_pid in ''|*[!0-9]*|0|1) echo 'invalid fallback PID'; return 1 ;; esac
    [ "$fallback_pid" -le 2147483647 ] || return 1
    fallback_jid=$(cat "$R/dev-fallback-jid") || return 1
    previous=$(awk -v j="$fallback_jid" -v p="$fallback_pid" \
        '$1==j && $2==p && $NF=="eboot.bin" {$1=$1; print}' "$R/dev-fallback-snapshot")
    ps -p "$fallback_pid" -o jid= -o pid= -o lstart= -o comm= > "$R/dev-fallback-current" || return 1
    current=$(awk -v j="$fallback_jid" -v p="$fallback_pid" \
        '$1==j && $2==p && $NF=="eboot.bin" {$1=$1; print}' "$R/dev-fallback-current")
    [ -n "$previous" ] && [ "$previous" = "$current" ] || {
        echo 'dev fallback PID/jail/start identity changed; refusing signal'; return 1;
    }
    echo "DEV-TOOL SHORTCUT: prison0 SIGKILL title=$title app_id=$fallback_app pid=$fallback_pid"
    # Use the native utility, outside the Sony personality. An external command
    # also lets host tests replace it without ever signalling a host process.
    env kill -KILL "$fallback_pid"
}

stop_title() {
    if kick stop; then
        grep -q '^LNCKICK dev stop complete ' "$R/dev-stop.txt" || {
            echo 'dev step stop failed: missing verified stop completion'; return 1;
        }
        return 0
    fi
    # No fallback on timeout, resolver/permission failure, a missing marker or
    # any unrelated error. This exact refusal is established by dev3 + READ.
    grep -qx 'LNCKICK exit status 0x0000000000000006' "$R/dev-stop.txt" &&
    grep -qx 'LNCKICK sceLncUtilForceKillApp return 0x0000000080aa0003' "$R/dev-stop.txt" &&
    grep -qx 'LNCKICK dev stop state retries exhausted 0x0000000000000005' "$R/dev-stop.txt" || return 1
    [ ! -f "$R/dev-pending" ] || { echo 'dev stop still cleaning up; refusing fallback'; return 1; }
    step fallback-candidates sh "$0" fallback-candidates || return 1
    kick probe || return 1
    if ! grep -qx 'LNCKICK dev probe absent 0x0000000000000000' "$R/dev-probe.txt"; then
        grep -qx 'LNCKICK dev probe complete 0x0000000000000000' "$R/dev-probe.txt" || return 1
        fallback_pid_hex=$(awk '/^LNCKICK dev fallback target pid 0x[0-9a-f]+$/ {n++; p=$NF} END {if(n==1) print p; else exit 1}' "$R/dev-probe.txt") || return 1
        fallback_app_hex=$(awk '/^LNCKICK dev fallback app id 0x[0-9a-f]+$/ {n++; p=$NF} END {if(n==1) print p; else exit 1}' "$R/dev-probe.txt") || return 1
        fallback_pid=$((fallback_pid_hex))
        step fallback-signal sh "$0" fallback-signal "$title" "$fallback_pid" "$fallback_app_hex" || return 1
    fi
    # Process death alone is insufficient: original SysCore/ShellCore must
    # observe it and release the title before the installed mount is changed.
    kick absent || return 1
    grep -qx 'LNCKICK dev wait-absent complete 0x0000000000000000' "$R/dev-absent.txt" || {
        echo 'dev fallback failed: LNC absence not verified'; return 1;
    }
}

locate() {
    title=$1
    # Use the same installed locations as the one-shot LNC requester. Refuse
    # ambiguous installs: the original Shell registration chooses the location.
    target=
    for partition in system_ex user; do
        parent=$J/$partition/app
        candidate=$parent/$title
        [ ! -L "$J/$partition" ] && [ ! -L "$parent" ] && [ ! -L "$candidate" ] || {
            echo 'unsafe installed title path'; return 1;
        }
        if [ -f "$candidate/eboot.bin" ]; then
            [ -z "$target" ] || { echo 'ambiguous installed title'; return 1; }
            target=$candidate
        fi
    done
    if [ -z "$target" ]; then
        # dev up seeds this empty leaf before mini mounts system_ex read-only.
        # It supplies no database entry: Shell/LNC still enforce registration.
        target=$J/system_ex/app/$title
        [ -d "$target" ] || { echo 'missing dev mountpoint'; return 1; }
    fi
    printf '%s\n' "$target" > "$R/dev-target"
}

# Run inside a step: even lstat of a 9P path can block. Stock stat defaults
# to lstat; only its C-locale ENOENT diagnostic authorizes an absent result.
trophy_type() {
    trophy_path=$1
    if trophy_stat=$(LC_ALL=C stat -f '%HT' "$trophy_path" 2>&1); then
        case $trophy_stat in
        Directory) echo directory ;;
        'Symbolic Link') echo 'unsafe trophy path' >&2; return 1 ;;
        *) echo other ;;
        esac
    else
        case $trophy_stat in
        *': No such file or directory') echo absent ;;
        *) printf '%s\n' "$trophy_stat" >&2; return 1 ;;
        esac
    fi
}

observer_running() {
    # Completion is diagnostic: an interrupted worker can leave its child alive.
    for observer_record in pid child-pid; do
        [ -f "$R/deploy-observer.$observer_record" ] || continue
        observer_live_pid=$(cat "$R/deploy-observer.$observer_record")
        case $observer_live_pid in ''|*[!0-9]*|0|1) continue ;; esac
        if kill -0 "$observer_live_pid" 2>/dev/null; then return 0; fi
    done
    return 1
}

observer_idle() {
    if observer_running; then
        echo 'previous deploy observer still running; deploy refused'
        return 1
    fi
}

observer_source() {
    observer_idle || return 1
    case $1 in
    ready)
        gzip -dc "$R/deploy-observer.gz" > "$R/deploy-observer.d" || return 1
        rm -f "$R/deploy-observer.gz"
        return 0 ;;
    reset) : > "$R/deploy-observer.gz" ;;
    append) ;;
    *) return 1 ;;
    esac
    printf '%s\n' "$2" | base64 -d >> "$R/deploy-observer.gz"
}

# The worker owns/reaps timeout and records its status after DTrace closes
# both streams. Its own descriptors never hold the control UART open.
observer_worker() {
    observer_child=
    observer_finish() {
        observer_status=$?
        trap - EXIT HUP INT TERM
        if [ -n "$observer_child" ]; then
            kill -INT "$observer_child" 2>/dev/null || :
            observer_tries=0
            while kill -0 "$observer_child" 2>/dev/null && [ "$observer_tries" -lt 30 ]; do
                sleep 0.1; observer_tries=$((observer_tries + 1))
            done
            kill -KILL "$observer_child" 2>/dev/null || :
            if ! kill -0 "$observer_child" 2>/dev/null; then
                wait "$observer_child" 2>/dev/null || :
            fi
        fi
        printf '%s\n' "$observer_status" > "$R/deploy-observer.status"
        : > "$R/deploy-observer.done"
    }
    trap observer_finish EXIT
    trap 'exit 1' HUP INT TERM
    (ulimit -f 32768; exec timeout -s INT -k 2 "$1" \
        dtrace -q -x bufsize=16m -x switchrate=50hz -s "$R/deploy-observer-run.d" "$2") \
        > "$R/deploy-observer.txt" 2> "$R/deploy-observer.err" & observer_child=$!
    printf '%s\n' "$observer_child" > "$R/deploy-observer.child-pid"
    observer_rc=0
    wait "$observer_child" || observer_rc=$?
    observer_child=
    exit "$observer_rc"
}

observer_start() {
    observer_jid=$(jls -j sony jid) || return 1
    case $observer_jid in ''|*[!0-9]*|0) echo 'invalid observer jail ID'; return 1 ;; esac
    {
        printf 'BEGIN { printf("S24-DEV-OBSERVER-BEGIN\\n"); }\n'
        cat "$R/deploy-observer.d" &&
        printf '\nEND { printf("S24-DEV-OBSERVER-END\\n"); }\n'
    } > "$R/deploy-observer-run.d" || return 1
    rm -f "$R/deploy-observer.done" "$R/deploy-observer.status" \
        "$R/deploy-observer.pid" "$R/deploy-observer.child-pid"
    : > "$R/deploy-observer.txt"
    : > "$R/deploy-observer.err"
    printf '%s\n' "$generation" > "$R/deploy-observer.generation"
    observer_now=$(date +%s) || return 1
    printf '%s\n' "$((observer_now + $1 + 2))" > "$R/deploy-observer.deadline"
    sh "$0" observer-worker "$1" "$observer_jid" < /dev/null \
        > "$R/deploy-observer-worker.txt" 2>&1 & observer_worker_pid=$!
    printf '%s\n' "$observer_worker_pid" > "$R/deploy-observer.pid"
    observer_ticks=0
    while [ "$observer_ticks" -lt 20 ]; do
        if grep -qx 'S24-DEV-OBSERVER-BEGIN' "$R/deploy-observer.txt"; then
            [ ! -f "$R/deploy-observer.done" ] || break
            observer_running || break
            echo "dev-observer-started pid=$observer_worker_pid seconds=$1 jail=$observer_jid"
            return 0
        fi
        observer_running || break
        sleep 1; observer_ticks=$((observer_ticks + 1))
    done
    kill -TERM "$observer_worker_pid" 2>/dev/null || :
    observer_ticks=0
    while observer_running && [ "$observer_ticks" -lt 30 ]; do
        sleep 0.1; observer_ticks=$((observer_ticks + 1))
    done
    # Leave the worker alive to reap/report its child; killing both together
    # races the status write. It has its own bounded termination handler.
    if observer_running && [ -f "$R/deploy-observer.child-pid" ]; then
        observer_cancel_pid=$(cat "$R/deploy-observer.child-pid")
        case $observer_cancel_pid in
        ''|*[!0-9]*|0|1) ;;
        *) kill -KILL "$observer_cancel_pid" 2>/dev/null || : ;;
        esac
    fi
    echo 'dev observer failed: BEGIN marker missing or observer exited before launch'
    # dtrace's compile/enable error; line numbers count one prepended BEGIN line.
    head -c 2048 "$R/deploy-observer.err" 2>/dev/null | sed 's/^/dev observer stderr: /'
    return 1
}

observer_remaining() {
    observer_deadline=$(cat "$R/deploy-observer.deadline") || return 1
    case $observer_deadline in ''|*[!0-9]*) return 1 ;; esac
    observer_now=$(date +%s) || return 1
    observer_left=$((observer_deadline - observer_now))
    if [ "$observer_left" -lt 0 ]; then observer_left=0; fi
    [ "$observer_left" -le 1802 ] || return 1
    printf '%s\n' "$observer_left"
}

observer_info() {
    observer_generation=$(cat "$R/deploy-observer.generation") || return 1
    observer_left=$(observer_remaining) || return 1
    echo "dev-observer $observer_generation $observer_left"
}

observer_wait() {
    observer_left=$(observer_remaining) || return 1
    observer_ticks=0
    while observer_running; do
        [ "$observer_ticks" -lt "$((observer_left + 10))" ] || {
            echo 'deploy observer did not end within its deadline'; return 1;
        }
        sleep 1; observer_ticks=$((observer_ticks + 1))
    done
    observer_status=$(cat "$R/deploy-observer.status") || return 1
    case $observer_status in ''|*[!0-9]*) return 1 ;; esac
    echo "observer-dtrace-status=$observer_status"
}

observer_status() {
    [ "$(cat "$R/deploy-observer.generation")" = "$1" ] || return 1
    if observer_running; then
        echo observer-pending
    else
        observer_wait
    fi
}

observer_export() {
    [ -z "${2:-}" ] || [ "$(cat "$R/deploy-observer.generation")" = "$2" ] || return 1
    observer_idle || return 1
    case $1 in txt|err) ;; *) return 1 ;; esac
    [ -f "$R/deploy-observer.status" ] && [ -f "$R/deploy-observer.$1" ] || return 1
    echo S24-DEV-OBSERVER-DATA-BEGIN
    gzip -c "$R/deploy-observer.$1" | base64
    echo S24-DEV-OBSERVER-DATA-END
}

deploy() {
    title=$1
    generation=$2
    observer_seconds=${3:-0}
    prepare_only=${4:-0}
    rm -f "$R/dev-prepared"
    case $observer_seconds in ''|*[!0-9]*) echo 'invalid observer duration'; return 1 ;; esac
    [ "$observer_seconds" -ge 0 ] && [ "$observer_seconds" -le 1800 ] || return 1
    case $title in
    [A-Z][A-Z][A-Z][A-Z][0-9][0-9][0-9][0-9][0-9]) ;;
    *) echo 'invalid TITLE_ID'; return 1 ;;
    esac
    case $generation in
    deploy-*[!a-z0-9-]*|'') echo 'invalid deploy generation'; return 1 ;;
    deploy-*) ;; *) echo 'invalid deploy generation'; return 1 ;;
    esac
    grep -qx "$title" "$R/dev-titles" || { echo 'title not authorized at dev up'; return 1; }
    observer_idle || return 1
    if [ -f "$R/dev-pending" ]; then
        pending=$(cat "$R/dev-pending")
        if [ -n "$pending" ] && kill -0 "$pending" 2>/dev/null; then
            echo "previous dev step still cleaning up (pid $pending); mount unchanged"
            return 1
        fi
        rm -f "$R/dev-pending"
    fi
    # Metadata on an old 9P mount can block too; keep it off the control shell.
    step locate sh "$0" locate "$title" || return 1
    target=$(cat "$R/dev-target")
    # A failed stop must never lead to changing the mount beneath a live title.
    rm -f "$R/dev-active-title"
    stop_title || return 1
    echo "dev-stopped $title"
    # A cancelled mount_nullfs may have mounted without writing the marker.
    # The kernel mount table does not traverse the old 9P tree.
    mount -p > "$R/dev-mounts" || return 1
    if awk -v p="$target/sce_sys/trophy" '$2 == p {found=1} END {exit !found}' "$R/dev-mounts"; then
        step unmount-trophy umount "$target/sce_sys/trophy" || return 1
    fi
    rm -f "$R/dev-trophy-$title"
    if [ -f "$R/dev-mounted-$title" ]; then
        step unmount umount "$target" || return 1
        rm -f "$R/dev-mounted-$title"
    fi
    # A fresh mount gives a new 9P session/vnodes on each deploy. The entire
    # host tree stays in place: Content, root PRXs/DLLs and sce_* are untouched.
    step mount mount -t p9fs -o ro "dev$title" "$target" || return 1
    : > "$R/dev-mounted-$title"
    step verify sh -c '[ -f "$1/eboot.bin" ] && [ -f "$1/sce_sys/param.sfo" ]' sh "$target" || return 1
    step trophy-type sh "$0" trophy-type "$target/sce_sys/trophy" || return 1
    trophy_state=$(cat "$R/dev-trophy-type.txt") || return 1
    case $trophy_state in
    directory)
        step trophy mount -t nullfs -o ro /var/empty "$target/sce_sys/trophy" || return 1
        : > "$R/dev-trophy-$title"
        echo "dev-trophy-policy $title sce_sys/trophy hidden (ADR-016)"
        ;;
    absent)
        echo "dev-trophy-policy $title no trophy directory"
        ;;
    other)
        echo "dev-trophy-policy $title trophy path is not a directory"
        ;;
    *) echo 'invalid trophy path state'; return 1 ;;
    esac
    echo "dev-installed $title $generation $target p9fs ro"
    printf '%s %s %s\n' "$title" "$generation" "$observer_seconds" > "$R/dev-prepared"
    [ "$prepare_only" = 0 ] || return 0
    deploy_launch "$title" "$generation"
}

deploy_launch() {
    # A failed or stale preparation cannot launch a different generation.
    prepared=$(cat "$R/dev-prepared") || return 1
    [ "${prepared% *}" = "$1 $2" ] || { echo 'deploy preparation mismatch'; return 1; }
    title=$1
    generation=$2
    observer_seconds=${prepared##* }
    rm -f "$R/dev-prepared"
    if [ "$observer_seconds" -ne 0 ]; then
        observer_start "$observer_seconds" || return 1
    fi
    audio_snapshot launch || return 1
    kick launch || return 1
    printf '%s\n' "$title" > "$R/dev-active-title.new"
    mv -f "$R/dev-active-title.new" "$R/dev-active-title"
    echo "dev-launched $title"
}

serve() {
    audio_snapshot up || return 1
    case $(sysctl -n hw.machine_arch) in
    aarch64) control_port=/dev/ttyV0.2 ;;  # results stay on ttyV0.1 (tools/qemu/run.sh)
    amd64) control_port=/dev/cuau1 ;;
    *) echo 'unsupported dev command port architecture'; return 1 ;;
    esac
    # amd64 reuses the bidirectional results chardev (COM2). arm64 uses its own
    # control port: QEMU drops virtio serial output while no client is connected.
    # Hold the port open across stty; close the temporary fd after dup so
    # jexec/lnc_kick and translated titles inherit only the usual 0/1/2.
    exec 3<> "$control_port"
    stty -f "$control_port" 115200 raw -echo -ixon -ixoff clocal || return 1
    exec sh <&3 >&3 2>&1 3>&-
}

case ${1:-} in
fallback-candidates) fallback_candidates ;;
fallback-signal) [ "$#" -eq 4 ]; fallback_signal "$2" "$3" "$4" ;;
terminal) terminal ;;
stacks) stacks ;;
shutdown-diagnostics) shutdown_diagnostics ;;
serve) serve ;;
deploy) [ "$#" -eq 3 ] || [ "$#" -eq 4 ]; deploy "$2" "$3" "${4:-0}" ;;
deploy-prepare) [ "$#" -eq 3 ] || [ "$#" -eq 4 ]; deploy "$2" "$3" "${4:-0}" 1 ;;
deploy-launch) [ "$#" -eq 3 ]; deploy_launch "$2" "$3" ;;
pad-source)
    if [ "$2" = ready ]; then [ "$#" -eq 2 ]; else [ "$#" -eq 3 ]; fi
    pad_source "$2" "${3:-}" ;;
pad) [ "$#" -eq 2 ]; pad "$2" ;;
pad-worker) [ "$#" -eq 2 ]; pad_worker "$2" ;;
pad-status) [ "$#" -eq 2 ]; pad_status "$2" ;;
pad-cancel) [ "$#" -le 2 ]; pad_cancel "${2:-}" ;;
audio-snapshot) [ "$#" -eq 2 ]; audio_snapshot "$2" ;;
down)
    down_rc=0
    if [ -f "$R/dev-pad.pid" ] || sysctl -n debug.s24_pad.control > /dev/null 2>&1; then
        pad_cancel "" || down_rc=1
    fi
    audio_snapshot down || down_rc=1
    touch "$R/dev.stop"
    exit "$down_rc" ;;
observer-source)
    if [ "$2" = ready ]; then [ "$#" -eq 2 ]; else [ "$#" -eq 3 ]; fi
    observer_source "$2" "${3:-}" ;;
observer-worker) [ "$#" -eq 3 ]; observer_worker "$2" "$3" ;;
observer-info) observer_info ;;
observer-wait) observer_wait ;;
observer-status) [ "$#" -eq 2 ]; observer_status "$2" ;;
observer-export) [ "$#" -eq 2 ] || [ "$#" -eq 3 ]; observer_export "$2" "${3:-}" ;;
locate) [ "$#" -eq 2 ]; locate "$2" ;;
trophy-type) [ "$#" -eq 2 ]; trophy_type "$2" ;;
*) echo 'expected serve, shutdown-diagnostics or deploy TITLE_ID generation'; exit 2 ;;
esac
