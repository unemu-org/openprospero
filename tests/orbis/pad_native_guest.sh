#!/bin/sh
# Optional S24 worker. Native prison0 tooling observes one exact-jail ShellUI.
# No native rtld assumptions, firmware changes, console or network operations.
set -eu
JID=$1
R=$2
child=
phase=arguments
reported=0
fail() {
    reported=1
    echo "pad-native-unavailable $1"
    exit "${2:-1}"
}
cleanup() {
    if [ -n "$child" ]; then
        kill -TERM "$child" 2>/dev/null || :
        tries=0
        while kill -0 "$child" 2>/dev/null && [ "$tries" -lt 20 ]; do
            sleep 0.25; tries=$((tries+1))
        done
        kill -KILL "$child" 2>/dev/null || :
        wait "$child" || :
        child=
    fi
}
finish() {
    status=$?
    trap - EXIT
    cleanup
    if [ "$status" -ne 0 ] && [ "$reported" -eq 0 ]; then
        echo "pad-native-unavailable unexpected-$phase"
    fi
    echo "pad-native-worker-status $status phase $phase"
}
trap finish EXIT
trap 'exit 1' HUP INT TERM
case $JID in ''|*[!0-9]*) fail invalid-jail 2 ;; esac
echo 'pad-native-worker version 1'
# ISO9660 folds names and removes extra dots. Use single-extension filenames
# and reject a broken staged image before registering any probes.
phase=preflight
for file in pad-native-template.d pad-native-offsets.txt pad-native-resolve.awk \
    pad-native-fingerprints.txt pad-native-register; do
    [ -r "/mnt/$file" ] || fail "missing-$file"
done
[ -x /mnt/pad-native-register ] || fail registrar-not-executable
phase=fasttrap
kldload -n fasttrap
phase=module-resolution

# The kernel diagnostic deliberately skips busy loader tables. Missing or
# ambiguous rows are retried; never reuse another eboot's base or a stale PID.
attempt=0
while [ ! -e "$R/pad-native.stop" ]; do
    ps -ax -o jid= -o pid= -o comm= |
        awk -v j="$JID" '$1==j && $3=="eboot.bin" {print $2}' > "$R/pad-native-pids.txt"
    sysctl -n kern.sce.dynlib_maps > "$R/pad-native-maps.txt"
    if awk -f /mnt/pad-native-resolve.awk "$R/pad-native-pids.txt" \
        "$R/pad-native-maps.txt" > "$R/pad-native-resolved.txt"; then break; fi
    attempt=$((attempt+1))
    if [ "$attempt" -ge 120 ]; then fail module-resolution; fi
    sleep 1
done
[ ! -e "$R/pad-native.stop" ] || { fail stopped-before-resolution; }
read -r target < "$R/pad-native-resolved.txt"
case $target in ''|*[!0-9]*) fail invalid-target 2 ;; esac
echo "pad-native-target pid $target"

phase=fingerprints
# Check the canonical original files too; offsets are specific to these images.
# The VM's Sony root is /jails/sony. Never stage original bytes into git.
while read -r digest path; do
    actual=$(timeout -k 2 20 sha256 -q "/jails/sony$path") || {
        fail image-read;
    }
    [ "$actual" = "$digest" ] || { fail image-mismatch; }
done < /mnt/pad-native-fingerprints.txt

printf 's/PN_PID/%s/g\n' "$target" > "$R/pad-native.sed"
set -- $(awk '$1=="psm" {print $2,$3,$4}' "$R/pad-native-resolved.txt")
[ "$#" -eq 3 ] || fail psm-map 2
printf 's/PN_PSM_BASE/%s/g\ns/PN_PSM_LOW/%s/g\ns/PN_PSM_HIGH/%s/g\n' "$1" "$2" "$3" >> "$R/pad-native.sed"
registered=0
while read -r stage module offset kind; do
    phase=register-$stage
    [ ! -e "$R/pad-native.stop" ] || fail stopped-before-registration
    row=$(awk -v m="$module" '$1==m {print $2,$3,$4,$5}' "$R/pad-native-resolved.txt")
    set -- $row
    [ "$#" -eq 4 ] || fail "map-$stage" 2
    base=$1 low=$2 high=$3 extent=$4
    address=$((base+offset))
    [ "$address" -ge "$((base))" ] && [ "$address" -lt "$((base+extent))" ] || fail "bounds-$stage" 2
    if [ "$kind" = code ]; then
        [ "$address" -ge "$((low))" ] && [ "$address" -lt "$((high))" ] || fail "text-bounds-$stage" 2
        if timeout -k 2 5 /mnt/pad-native-register "$target" "$address" "$stage"; then
            registered=$((registered+1))
        else
            status=$?
            echo "pad-native-register-result stage $stage status $status"
            fail "register-$stage" "$status"
        fi
    else
        case $stage in mode) token=PN_MODE ;; suspended) token=PN_SUSPENDED ;;
            physical) token=PN_PHYSICAL ;; *) fail "data-$stage" 2 ;; esac
        printf 's/%s/%s/g\n' "$token" "$address" >> "$R/pad-native.sed"
    fi
done < /mnt/pad-native-offsets.txt
echo "pad-native-registered count $registered"
phase=render
sed -f "$R/pad-native.sed" /mnt/pad-native-template.d > "$R/pad-native.d"

# Wildcard provider avoids libdtrace's unavailable FreeBSD rtld resolver;
# each probe additionally predicates on the exact PID and jail.
phase=enabling
dtrace -s "$R/pad-native.d" -o "$R/pad-native-dt.txt" "$JID" 2> "$R/pad-native.err" &
child=$!
attempt=0
until grep -q '^pad-native-ready ' "$R/pad-native-dt.txt" 2>/dev/null; do
    kill -0 "$child" 2>/dev/null || { fail enabling; }
    attempt=$((attempt+1))
    [ "$attempt" -lt 60 ] || { fail enabling-timeout; }
    sleep 1
done
echo 'pad-native-armed'
phase=observing
while [ ! -e "$R/pad-native.stop" ]; do
    kill -0 "$target" 2>/dev/null || { fail target-exited; }
    kill -0 "$child" 2>/dev/null || { fail observer-exited; }
    sleep 1
done
phase=stopping
kill -TERM "$child"
wait "$child"
child=
phase=complete
