#!/bin/sh
# Native-only regression, run as root on the FreeBSD guest. No Sony process.
# Usage: sh s27_automounter_boundary_native.sh /mnt/observer.d /tmp/s27-native
# Requires the boot-preloaded orbis module and systrace_orbis/sdt/dtraceall.
# Results stay private. A slow drain deliberately leaves records until after
# target exit: numeric PC records must not try to symbolize a dead process.
set -eu
source_script=$1
result_dir=$2
mkdir -p "$result_dir"
target=
timer=
cleanup() {
    status=$?
    trap - EXIT HUP INT TERM
    [ -z "$timer" ] || kill "$timer" 2>/dev/null || :
    [ -z "$target" ] || kill "$target" 2>/dev/null || :
    [ -z "$timer" ] || wait "$timer" 2>/dev/null || :
    [ -z "$target" ] || wait "$target" 2>/dev/null || :
    exit "$status"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
cp -f /usr/bin/yes "$result_dir/obstarget"
for mode in actual churn snapshot; do
    script="$result_dir/$mode.d"
    if [ "$mode" = churn ]; then
        # Exercise the very same main-thread entry/return/snapshot clauses
        # with native writes; all Orbis-specific probes remain unchanged.
        sed 's/syscall:orbis::/syscall:freebsd::/g' "$source_script" > "$script"
    elif [ "$mode" = snapshot ]; then
        # Deterministically simulate a return on another CPU after the
        # tick's predicate has selected its pending-call actions. A snapshot
        # must survive this clear; rereading main_start subtracts zero.
        awk '/pending_records\+\+; main_reported/ {print " main_start = 0;"}
             {print}' "$source_script" > "$script"
        echo 'BEGIN { main_start=timestamp; main_function="fixture"; }' >> "$script"
    else
        cp -f "$source_script" "$script"
    fi
    timeout -k 2 20 dtrace -e -s "$script" 1 100001 > "$result_dir/$mode.compile" 2>&1
    "$result_dir/obstarget" > /dev/null & target=$!
    tid=$(ps -p "$target" -o tid= | awk '{print $1}')
    : > "$result_dir/$mode.out"
    (i=0
     while ! grep -q '^S27-BOUNDARY pid ' "$result_dir/$mode.out" 2>/dev/null && [ "$i" -lt 30 ]; do
         sleep 1; i=$((i+1))
     done
     sleep 2; kill -TERM "$target") & timer=$!
    status=0
    timeout -s INT -k 2 45 dtrace -x switchrate=5s -s "$script" \
        "$target" "$tid" > "$result_dir/$mode.out" 2> "$result_dir/$mode.err" || status=$?
    wait "$timer" || :; timer=
    wait "$target" || :; target=
    [ "$status" = 0 ]
    grep -q 'main-sample .*pc 0x.*caller 0x' "$result_dir/$mode.out"
    grep -q 'ui-exit reason 2' "$result_dir/$mode.out"
    [ "$(grep -c '^S27-BOUNDARY-END$' "$result_dir/$mode.out")" = 1 ]
    ! grep -Ei 'sysctl\(kern.proc\)|aborted|error|drop|fault' "$result_dir/$mode.err"
    # A captured call starts after BEGIN. A raced zero timestamp would
    # produce uptime here, vastly exceeding time since BEGIN.
    awk '/main-pending/ { if ($NF > $1) exit 1 }' "$result_dir/$mode.out"
    if [ "$mode" = churn ]; then
        grep -q '^main-entry write count ' "$result_dir/$mode.out"
        # Enable may catch a return without its entry; target death may
        # leave an entered call unreturned. Interior calls must balance.
        awk '/^main-entry write/ {e=$NF}
             /^main-return write/ {r+=$NF}
             END {exit !(e>0 && r>=e-1 && r<=e+1)}' "$result_dir/$mode.out"
    elif [ "$mode" = snapshot ]; then
        grep -q 'main-pending function fixture' "$result_dir/$mode.out"
    fi
    echo "S27-NATIVE mode=$mode status=$status END=1"
done
