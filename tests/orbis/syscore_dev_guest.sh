#!/bin/sh
# Prison0 only. Stock sh on COM2 and read-only virtio-9p directory exports.
# No service in the Sony jail. LNC owns launch and exit observation. A labelled
# prison0 SIGKILL shortcut handles the missing original termination boundary.
set -eu
J=${J:-/jails/sony}
R=${R:-/tmp/s24}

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
    timeout --foreground -k 1 2 "$@" < /dev/null >> "$probe_log" 2>&1 & probe_pid=$!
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

deploy() {
    title=$1
    generation=$2
    case $title in
    [A-Z][A-Z][A-Z][A-Z][0-9][0-9][0-9][0-9][0-9]) ;;
    *) echo 'invalid TITLE_ID'; return 1 ;;
    esac
    case $generation in
    deploy-*[!a-z0-9-]*|'') echo 'invalid deploy generation'; return 1 ;;
    deploy-*) ;; *) echo 'invalid deploy generation'; return 1 ;;
    esac
    grep -qx "$title" "$R/dev-titles" || { echo 'title not authorized at dev up'; return 1; }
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
    stop_title || return 1
    echo "dev-stopped $title"
    if [ -f "$R/dev-mounted-$title" ]; then
        step unmount umount "$target" || return 1
        rm -f "$R/dev-mounted-$title"
    fi
    # A fresh mount gives a new 9P session/vnodes on each deploy. The entire
    # host tree stays in place: Content, root PRXs/DLLs and sce_* are untouched.
    step mount mount -t p9fs -o ro "dev$title" "$target" || return 1
    : > "$R/dev-mounted-$title"
    step verify sh -c '[ -f "$1/eboot.bin" ] && [ -f "$1/sce_sys/param.sfo" ]' sh "$target" || return 1
    echo "dev-installed $title $generation $target p9fs ro"
    kick launch || return 1
    echo "dev-launched $title"
}

case ${1:-} in
fallback-candidates) fallback_candidates ;;
fallback-signal) [ "$#" -eq 4 ]; fallback_signal "$2" "$3" "$4" ;;
terminal) terminal ;;
shutdown-diagnostics) shutdown_diagnostics ;;
serve)
    stty -f /dev/cuau1 115200 raw -echo -ixon -ixoff clocal
    exec sh < /dev/cuau1 > /dev/cuau1 2>&1 ;;
deploy) [ "$#" -eq 3 ]; deploy "$2" "$3" ;;
locate) [ "$#" -eq 2 ]; locate "$2" ;;
*) echo 'expected serve, shutdown-diagnostics or deploy TITLE_ID generation'; exit 2 ;;
esac
