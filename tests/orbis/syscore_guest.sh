#!/bin/sh
# S24: direct SysCore launch, or opt-in original mini-syscore boot in "sony".
# Run by tests/orbis/syscore_explore.py from a read-only ISO mounted at /mnt, as root in prison0,
# with stdout on the result port (amd64 /dev/cuau1; arm64 /dev/ttyV0.1). NOT part of the gate (tests/orbis/run.py).
#
# /mnt/s24.conf sets:
#   LAUNCH       direct (default) or mini (original supervisor, storage required)
#   PROG         the Sony executable to start (default /system/sys/SceSysCore.elf)
#   WAIT         seconds to let it run (bounded; it is killed afterwards)
#   WORKAROUNDS  space-separated names of environment workarounds (case below); each one is
#                recorded in the output, because it changes what the run shows
#   EVF_NAMES    observer allowlist, recorded below; driver writes /mnt/evf_trace.d
#   EVF_ALL_OPS  include unchanged sets/clears (0 by default)
#   GNM_PAYLOAD opt-in Unix stream payload observer (driver default 1)
#   PAD_SCRIPT  opt-in test-only KLD and authored /mnt/pad-script.sh (default 0)
#   PAD_LOGIN_BUDGET  capped login seconds from Sony launch (default 0: timed script)
#   PAD_NATIVE_TRACE opt-in fingerprinted ShellUI pid probes (default 0)
#   XLATE_START_FLAGS optional arm64 XI start flags (decimal or hex; default 0)
#   AUDIO        opt-in native sound(4)/snd_hda output (default 0)
#   OBSERVER     opt-in /mnt/observer.d, PID/TID arguments (default 0)
#   OBSERVER_AT  absolute DTrace monotonic guest uptime, seconds
#   OBSERVER_TARGET exact process basename in this Sony jail
#   OBSERVER_DURATION capture timeout, seconds (1..600)
#   TITLE_APPS   validated TITLE_ID list of directory installs on /mnt/title-apps
#   LAUNCH_TITLE opt-in development LNC request for an installed title
#   LAUNCH_AT    absolute guest monotonic uptime in seconds (ADR-014 amendment)
#
# Output sections start with "=== <name> ===" lines; syscore_explore.py splits them into files.
set -u
echo "=== setup ==="
ncpu=$(sysctl -n hw.ncpu) || ncpu=
echo "hw.ncpu=$ncpu"
case $ncpu in
''|*[!0-9]*)
	echo 'ERROR: Sony guests require at least 8 CPUs; hw.ncpu could not be read'
	echo "=== end ==="
	exit 1 ;;
esac
if [ "$ncpu" -lt 8 ]; then
	echo "ERROR: Sony guests require at least 8 CPUs; hw.ncpu=$ncpu. Boot with SMP=8; logical-core remapping is not implemented."
	echo "=== end ==="
	exit 1
fi
LAUNCH=direct
PROG=/system/sys/SceSysCore.elf
WAIT=60
WORKAROUNDS=
PRE=
PRE_FILES=
NP_SNAPSHOT=0
EVF_NAMES=SceBootStatusFlags,SceAvSettingEvf
EVF_ALL_OPS=0
GNM_PAYLOAD=0
OPGPU_NO_DRAW=0
OPGPU_MODE=no-draw
PAD_SCRIPT=0
PAD_LOGIN_BUDGET=0
PAD_NATIVE_TRACE=0
AUDIO=0
OBSERVER=0
TITLE_APPS=
LAUNCH_TITLE=
LAUNCH_AT=0
DEV=0
DEV_TITLES=
DEV_TITLE_DIRS=
. /mnt/s24.conf
# Begin architecture setup. Fail before any Sony prelaunch or supervisor.
S24_ARCH=$(sysctl -n hw.machine_arch) || exit 1
case "$S24_ARCH" in
 aarch64)
    [ "$AUDIO" = 0 ] && [ "$NP_SNAPSHOT" = 0 ] &&
        [ "$PAD_NATIVE_TRACE" = 0 ] || {
        echo 'ERROR: arm64-host-features: audio/pid probes/debugger are unavailable'
        exit 1
    }
    [ -x /root/orbis/orbis-xlate ] || { echo 'ERROR: arm64-translator-missing'; exit 1; }
    sysctl debug.sce_xlate.translator=/root/orbis/orbis-xlate >/dev/null || exit 1
    sysctl debug.sce_xlate.guest_signals=1 "debug.sce_xlate.start_flags=${XLATE_START_FLAGS:-0}" >/dev/null || exit 1
    sysctl debug.sce_xlate.exec_translate_all=1 >/dev/null || exit 1
    # An inherited allowlist/match must not select only the first Sony image.
    sysctl debug.sce_xlate.exec_manifest= debug.sce_xlate.match= >/dev/null || exit 1
    GNM_PAYLOAD=0
    echo "arm64-translation: all Sony execs, guest_signals=1 start_flags=${XLATE_START_FLAGS:-0}"
    if [ "$OPGPU_NO_DRAW" = 1 ]; then
        echo 'SKIP gpu-byte-captures: arm64 GPU byte observers are not validated'
    else
        echo 'SKIP gpu-captures: GPU runtime disabled; opt in with --opgpu-draws/--opgpu-no-draw'
    fi
    echo 'SKIP pad-ipmi-metadata: amd64 SMAP copy probes are unavailable'
    echo 'SKIP gnm-payload: arm64 compositor payload observation is not validated'
    echo 'SKIP amd64-register-observers: native registers hold translator state'
    echo 'SKIP userspace-stacks: native ustack cannot unwind translated x86 frames'
    echo 'SKIP x86-core-lldb: translated process core reading is not validated'
    ;;
esac
# End architecture setup.
if [ "$DEV" = 1 ]; then
    # Refuse an image without the stock transport before starting Sony code.
    kldload -n virtio_p9fs || exit 1
fi
# Fail closed before any Sony prelaunch/supervisor process. Result text lives
# in setup.txt; host labels/events/skipped packets/flips in opgpu-backend.log.
if [ "$OPGPU_NO_DRAW" = 1 ]; then
    echo "opgpu-mode=$OPGPU_MODE (synthetic 27 MHz clock, 59.94 Hz; optional host scanout)"
    if kldstat -q -n opgpu.ko; then
        # Snapshot image: its boot module must match the ISO selection. Do not
        # accept a different installed module just because the name matches.
        cmp -s /boot/kernel/opgpu.ko /mnt/opgpu.ko || {
            echo 'ERROR: loaded opgpu module differs from selected module'; echo '=== end ==='; exit 1
        }
        echo 'opgpu-module=already-loaded matching-image'
    elif ! kldload /mnt/opgpu.ko; then
        echo 'ERROR: opgpu load failed before Sony startup'; echo '=== end ==='; exit 1
    fi
    if [ "$S24_ARCH" = aarch64 ]; then
        # Eight PINGs and a single 1 MiB checksum, each control request bounded
        # by 2 s. Require interrupts rather than masking a broken IRQ with poll.
        sysctl dev.opgpu.0.wait=0 dev.opgpu.0.timeout_ms=2000 >/dev/null || exit 1
        opgpu_intr_before=$(sysctl -n dev.opgpu.0.intrs) || exit 1
        case $opgpu_intr_before in ''|*[!0-9]*) exit 1;; esac
    fi
    if ! sysctl dev.opgpu.0.ping=8; then
        echo 'ERROR: opgpu load/PING failed before Sony startup'; echo '=== end ==='; exit 1
    fi
    opgpu_result=$(sysctl -n dev.opgpu.0.result) || exit 1
    echo "opgpu-ping: $opgpu_result"
    case $opgpu_result in
    'n=8 err=0 timeouts=0 '*) ;;
    *) echo 'ERROR: opgpu PING did not complete cleanly'; echo '=== end ==='; exit 1 ;;
    esac
    [ "$(sysctl -n dev.opgpu.0.dead)" = 0 ] || {
        echo 'ERROR: opgpu device is dead'; echo '=== end ==='; exit 1;
    }
    echo 'OPGPU-PING-VERIFIED before Sony startup'
    if [ "$S24_ARCH" = aarch64 ]; then
        sysctl dev.opgpu.0.ram_bench=1 >/dev/null || exit 1
        opgpu_ram=$(sysctl -n dev.opgpu.0.bench_result) || exit 1
        echo "opgpu-ram: $opgpu_ram"
        case $opgpu_ram in
        'ram len=1048576 '*' sum_ok=1 error=0') ;;
        *) echo 'ERROR: opgpu RAM checksum failed'; echo '=== end ==='; exit 1;;
        esac
        opgpu_intr_after=$(sysctl -n dev.opgpu.0.intrs) || exit 1
        case $opgpu_intr_after in ''|*[!0-9]*) exit 1;; esac
        [ "$opgpu_intr_after" -gt "$opgpu_intr_before" ] &&
            [ "$(sysctl -n dev.opgpu.0.wait)" = 0 ] &&
            [ "$(sysctl -n dev.opgpu.0.dead)" = 0 ] || {
            echo 'ERROR: opgpu interrupt/RAM preflight failed'; echo '=== end ==='; exit 1
        }
        echo "OPGPU-RAM-IRQ-VERIFIED intrs=$opgpu_intr_before->$opgpu_intr_after before Sony startup"
    fi
fi
case $LAUNCH in
mini)
    if [ "$PROG" != /mini-syscore.elf ] || [ -n "$PRE" ]; then
        echo 'ERROR: mini-syscore must own SysAvControl and SysCore launches'; exit 2
    fi ;;
direct) ;;
*) echo "ERROR: unknown launch mode $LAUNCH"; exit 2 ;;
esac
J=/jails/sony
R=/tmp/s24          # host-side results
W=/tmp/s24w         # the process's cwd and core directory (same path in the jail: nullfs of /)
rm -rf $R $W; mkdir -p $R $W

# Begin optional launch requester helpers.
LNC_PID=
lnc_worker() {
    lnc_child=
    lnc_phase=clock
    lnc_finish() {
        lnc_status=$?
        trap - EXIT HUP INT TERM
        if [ -n "$lnc_child" ]; then
            kill -TERM "$lnc_child" 2>/dev/null || :
            lnc_tries=0
            while kill -0 "$lnc_child" 2>/dev/null && [ "$lnc_tries" -lt 30 ]; do
                sleep 0.1; lnc_tries=$((lnc_tries+1))
            done
            kill -KILL "$lnc_child" 2>/dev/null || :
            wait "$lnc_child" 2>/dev/null || :
        fi
        echo "lnc-kick-worker-status=$lnc_status phase=$lnc_phase"
        : > "$R/lnc.done"
    }
    trap lnc_finish EXIT
    trap 'echo lnc-kick-interrupted; exit 1' HUP INT TERM
    lnc_command() {
        (ulimit -f 8192; exec "$@") & lnc_child=$!
        wait "$lnc_child"; lnc_command_status=$?
        lnc_child=
        return "$lnc_command_status"
    }
    echo "lnc-kick-config title=$LAUNCH_TITLE at=$LAUNCH_AT jail=sony"
    # Use the same monotonic clock as the observer, independent of wall-clock setup.
    lnc_command timeout -k 2 10 dtrace -qn \
        'BEGIN { printf("%d\n", timestamp / 1000000000); exit(0); }' \
        > "$R/lnc-clock.txt" || exit 1
    read -r lnc_now < "$R/lnc-clock.txt"
    case $lnc_now in ''|*[!0-9]*) echo lnc-kick-clock-invalid; exit 1 ;; esac
    echo "lnc-kick-clock uptime_seconds=$lnc_now"
    lnc_phase=scheduled
    lnc_delay=$((LAUNCH_AT-lnc_now))
    while [ "$lnc_delay" -gt 0 ]; do
        sleep 1; lnc_delay=$((lnc_delay-1))
    done
    lnc_phase=installed
    if [ ! -f "$J/system_ex/app/$LAUNCH_TITLE/eboot.bin" ] &&
        [ ! -f "$J/user/app/$LAUNCH_TITLE/eboot.bin" ]; then
        echo 'lnc-kick-target-missing: supply --title-app or an installed title'; exit 1
    fi
    lnc_phase=calling
    # As in title_guest.py: jexec execs only the requester. The target eboot is
    # never executed here; original libSceLncUtil IPC asks ShellCore to launch it.
    lnc_rc=0
    lnc_command timeout -k 2 60 jexec -d /lnc_kick sony /lnc_kick/eboot.bin \
        < /dev/null || lnc_rc=$?
    echo "lnc-kick-exit-status=$lnc_rc"
    [ "$lnc_rc" = 0 ] || exit 1
    lnc_phase=complete
    exit 0
}
lnc_cleanup() {
    if [ -n "$LNC_PID" ]; then
        if [ ! -f "$R/lnc.done" ]; then kill -TERM "$LNC_PID" 2>/dev/null || :; fi
        wait "$LNC_PID" 2>/dev/null || :
        LNC_PID=
    fi
}
# End optional launch requester helpers.

# Begin optional observer helpers. No commands run unless OBSERVER=1.
# A private worker owns one bounded timeout process at a time. Its TERM trap
# forwards termination and reaps it before the main capture exports files.
observer_worker() {
    observer_child=
    observer_phase=clock
    observer_finish() {
        observer_status=$?
        trap - EXIT HUP INT TERM
        if [ -n "$observer_child" ]; then
            kill -TERM "$observer_child" 2>/dev/null || :
            observer_tries=0
            while kill -0 "$observer_child" 2>/dev/null && [ "$observer_tries" -lt 30 ]; do
                sleep 0.1; observer_tries=$((observer_tries+1))
            done
            kill -KILL "$observer_child" 2>/dev/null || :
            wait "$observer_child" 2>/dev/null || :
        fi
        echo "observer-worker-status=$observer_status phase=$observer_phase"
        : > "$R/observer.done"
    }
    trap observer_finish EXIT
    trap 'echo observer-interrupted; exit 1' HUP INT TERM
    observer_command() {
        # FreeBSD sh's file-size limit is in 512-byte blocks: 4 MiB per
        # stream, including a script that prints without a record budget.
        (ulimit -f 8192; exec "$@") & observer_child=$!
        wait "$observer_child"; observer_command_status=$?
        observer_child=
        return "$observer_command_status"
    }
    echo "observer-config at=$OBSERVER_AT target=$OBSERVER_TARGET duration=$OBSERVER_DURATION jail=$JID"
    # timestamp is the same monotonic clock used by the main S24 DTrace.
    # Do not subtract wall-clock kern.boottime while setup can set the time.
    observer_command timeout -k 2 10 dtrace -qn \
        'BEGIN { printf("%d\n", timestamp / 1000000000); exit(0); }' \
        > "$R/observer-clock.txt" 2> "$R/observer.err" || exit 1
    read -r observer_now < "$R/observer-clock.txt"
    case $observer_now in ''|*[!0-9]*) echo observer-clock-invalid; exit 1 ;; esac
    echo "observer-clock uptime_seconds=$observer_now"
    observer_phase=scheduled
    observer_delay=$((OBSERVER_AT-observer_now))
    while [ "$observer_delay" -gt 0 ]; do
        sleep 1; observer_delay=$((observer_delay-1))
    done
    observer_phase=resolve
    observer_attempt=0
    while [ "$observer_attempt" -lt 30 ]; do
        # Without -H, ps uses fill_kinfo_proc's FIRST_THREAD_IN_PROC, not
        # the lowest numeric TID (procstat -t sorts and can misidentify it).
        observer_command timeout -k 2 5 ps -ax -o jid= -o pid= -o tid= \
            -o etimes= -o stat= -o comm= > "$R/observer-processes.txt" 2>> "$R/observer.err" || exit 1
        observer_ids=$(awk -v j="$JID" -v name="$OBSERVER_TARGET" '
            $1==j && $6==name && $2~/^[0-9]+$/ && $3~/^[0-9]+$/ &&
            $4~/^[0-9]+$/ && $5!~/^[ZX]/ {
                if (!found || $4>age || ($4==age && $2<p)) {
                    found=1; age=$4; p=$2; t=$3
                }
            }
            END { if (found) print p,t }' "$R/observer-processes.txt")
        [ -z "$observer_ids" ] || break
        observer_attempt=$((observer_attempt+1)); sleep 1
    done
    [ -n "$observer_ids" ] || { echo observer-target-unavailable; exit 1; }
    read -r observer_pid observer_tid <<EOF
$observer_ids
EOF
    echo "observer-target pid=$observer_pid tid=$observer_tid name=$OBSERVER_TARGET"
    observer_phase=preflight
    observer_command timeout -k 2 15 dtrace -e -s /mnt/observer.d \
        "$observer_pid" "$observer_tid" > "$R/observer-preflight.txt" 2>> "$R/observer.err" || exit 1
    # Refuse an exited/replaced target rather than silently observing its
    # successor generation after a slow preflight. Never choose a new PID.
    observer_command timeout -k 2 5 ps -ax -o jid= -o pid= -o tid= \
        -o etimes= -o stat= -o comm= > "$R/observer-processes.txt" 2>> "$R/observer.err" || exit 1
    if ! awk -v j="$JID" -v p="$observer_pid" -v t="$observer_tid" -v name="$OBSERVER_TARGET" \
        '$1==j && $2==p && $3==t && $6==name && $5!~/^[ZX]/ {found=1}
         END {exit !found}' "$R/observer-processes.txt"; then
        echo observer-target-exited-before-enable; exit 1
    fi
    observer_phase=observing
    observer_rc=0
    # The END marker must be part of the same D program: a separate -n
    # program does not reference $1/$2 and DTrace rejects the extra arguments.
    { cat /mnt/observer.d && printf '\nEND { printf("S24-OBSERVER-DTRACE-END\\n"); }\n'; } \
        > "$R/observer-run.d" || exit 1
    observer_command timeout -s INT -k 2 "$OBSERVER_DURATION" dtrace -s "$R/observer-run.d" \
        "$observer_pid" "$observer_tid" > "$R/observer-out.txt" 2>> "$R/observer.err" || observer_rc=$?
    echo "observer-dtrace-status=$observer_rc"
    # FreeBSD timeout returns 124 even after -k sends SIGKILL. Require
    # DTrace's END marker to distinguish a drained SIGINT from escalation.
    case $observer_rc in
    0) ;;
    124)
        if ! grep -qx 'S24-OBSERVER-DTRACE-END' "$R/observer-out.txt"; then
            observer_phase=killed; exit 1
        fi ;;
    137) observer_phase=killed; exit 1 ;;
    *) exit 1 ;;
    esac
    observer_phase=complete
    exit 0
}
observer_cleanup() {
    [ -n "${OBSERVER_PID:-}" ] || return 0
    # The worker may have finished minutes ago. Its numeric PID can already
    # belong to another process; reap the cached child status without a signal.
    if [ -f "$R/observer.done" ]; then
        wait "$OBSERVER_PID" 2>/dev/null || :
        OBSERVER_PID=
        return 0
    fi
    if kill -0 "$OBSERVER_PID" 2>/dev/null; then
        kill -TERM "$OBSERVER_PID" 2>/dev/null || :
    fi
    observer_stop_tries=0
    while kill -0 "$OBSERVER_PID" 2>/dev/null && [ "$observer_stop_tries" -lt 60 ]; do
        sleep 0.1; observer_stop_tries=$((observer_stop_tries+1))
    done
    kill -KILL "$OBSERVER_PID" 2>/dev/null || :
    wait "$OBSERVER_PID" 2>/dev/null || :
    OBSERVER_PID=
}
observer_export() {
    echo '=== observer ==='
    cat "$R/observer-worker.txt"
    for observer_part in preflight out; do
        echo "--- observer $observer_part ---"
        [ ! -f "$R/observer-$observer_part.txt" ] || cat "$R/observer-$observer_part.txt"
    done
    echo '--- observer stderr ---'
    [ ! -f "$R/observer.err" ] || cat "$R/observer.err"
    echo 'S24-OBSERVER-EXPORT-END'
}
# End optional observer helpers.

uname -v
sha256 /boot/kernel/orbis.ko
echo "launch=$LAUNCH prog=$PROG wait=$WAIT workarounds=$WORKAROUNDS"
echo "evf-names=$EVF_NAMES evf-all-ops=$EVF_ALL_OPS"
echo "gnm-payload=$GNM_PAYLOAD"
# op-mol.34: record the actual network namespace before Sony startup. S24
# must use the rebuilt image; inherited host networking cannot exercise r39's fix.
jls -n -j sony vnet
if [ "$(jexec sony sysctl -n security.jail.vnet)" != 1 ]; then
	echo 'ERROR: sony must own a VNET; rebuild the VM image'
	exit 1
fi
echo '--- host interfaces before Sony startup'
ifconfig -a
echo '--- sony interfaces before Sony startup'
jexec sony ifconfig -a
kldload -n systrace_orbis sdt dtraceall; echo kldload-rc=$?
if [ "$S24_ARCH" = aarch64 ]; then
    sysctl kern.coredump=0 kern.logsigexit=1 || exit 1
else
    sysctl kern.corefile="$W/%N.%P.core" kern.coredump=1 kern.logsigexit=1
fi
for w in $WORKAROUNDS; do
	echo "workaround: $w"
	case $w in
	userdirs)   # writable trees SysCore/ShellCore use (s23 section 3)
		mkdir -p /user/data /user/home /user/system /system_data/settings /system_data/priv \
		    /system_tmp /data ;;
	kernelsys)  # the loader always maps /system/common/lib/libkernel.sprx (SCE_LIBKERNEL_PATH);
		    # put the system variant there (the image runs in snapshot mode)
		cp -f /system/common/lib/libkernel_sys.sprx /system/common/lib/libkernel.sprx ;;
	*)	echo "unknown workaround $w"; exit 2 ;;
	esac
done
if [ "$LAUNCH" = mini ]; then
    TITLE_APPS="$TITLE_APPS" DEV_TITLE_DIRS="$DEV_TITLE_DIRS" sh /mnt/retail-storage.sh || exit 1
else
    sh /mnt/identity.sh /system_data || exit 1
fi
ls -la $J/dev | head -40
JID=$(jls -j sony jid)
if [ "$DEV" = 1 ]; then
    printf '%s\n' "$JID" > "$R/dev-jid"
fi
if [ "$AUDIO" = 1 ]; then
    # GENERIC supplies sound/snd_hda; load the image's module as fallback.
    kldload -n snd_hda || { echo 'ERROR: snd_hda load failed'; exit 1; }
    [ -c /dev/dsp0 ] || { echo 'ERROR: no native sound device'; exit 1; }
    # Also support existing images whose installed rules predate audio.
    devfs -m "$J/dev" rule apply path 'dsp*' unhide || exit 1
    echo 'AUDIO: native sound(4), aout0 -> dsp (ASSUMED default sink)'
    cat /dev/sndstat
    sysctl hw.snd.default_unit dev.pcm.0
fi
if [ -n "$LAUNCH_TITLE" ]; then
    # A fixed backing path is the narrowly scoped ASSUMED authinfo policy key.
    # Keep helper and config off the firmware's read-only system_ex provider.
    mkdir -p "$J/lnc_kick" &&
        cp -f /mnt/lnc_kick/eboot.bin "$J/lnc_kick/eboot.bin" &&
        cp -f /mnt/lnc_kick/title_id "$J/lnc_kick/title_id" &&
        chmod 555 "$J/lnc_kick/eboot.bin" || exit 1
fi
PAD_PID=
PAD_LOADED=0
PAD_NATIVE_PID=
pad_native_cleanup() {
    if [ -n "$PAD_NATIVE_PID" ]; then
        touch "$R/pad-native.stop"
        wait "$PAD_NATIVE_PID" || :
        PAD_NATIVE_PID=
    fi
}
pad_cleanup() {
    if [ -n "$PAD_PID" ]; then
        kill "$PAD_PID" 2>/dev/null || :
        wait "$PAD_PID" 2>/dev/null || :
        PAD_PID=
    fi
    if [ "$PAD_LOADED" = 1 ]; then
        kldunload s24_pad_test || return 1
        PAD_LOADED=0
    fi
}
if [ "$PAD_SCRIPT" = 1 ]; then
    trap 'lnc_cleanup; observer_cleanup; pad_native_cleanup; pad_cleanup' EXIT
    trap 'exit 1' HUP INT TERM
    kldload /mnt/s24_pad_test.ko || exit 1
    PAD_LOADED=1
    pad_bound=$(sysctl -n debug.s24_pad.control) || exit 1
    [ "${pad_bound%%:*}" = "$JID" ] || { echo 'ERROR: pad jail binding mismatch'; exit 1; }
    echo "pad-module-bound jid=$JID initial=$pad_bound"
fi
if [ "$PAD_NATIVE_TRACE" = 1 ] || [ "$OBSERVER" = 1 ] || [ -n "$LAUNCH_TITLE" ]; then
    trap 'lnc_cleanup; observer_cleanup; pad_native_cleanup; pad_cleanup' EXIT
    trap 'exit 1' HUP INT TERM
fi
DRAIN_PIDS=$(pgrep -j sony -f -x '/bin/cat -u')
set -- $DRAIN_PIDS
if [ "$#" -ne 2 ]; then echo "missing or ambiguous jail terminal drains"; exit 1; fi
for d in $DRAIN_PIDS; do
	case "$d" in ''|*[!0-9]*) echo "invalid terminal drain pid"; exit 1 ;; esac
done

cat > $R/trace.d <<'EOF'
#pragma D option quiet
#pragma D option bufsize=32m
#pragma D option switchrate=20hz
#pragma D option dynvarsize=32m
#pragma D option strsize=256
BEGIN { t0 = timestamp; printf("S24-DT-READY\n"); }
BEGIN { printf("S24-PAD-CLOCK uptime_ms %d\n", timestamp/1000000); }
/* Startup causality: only ShellUI's stdout/stderr, bounded to 256 bytes per
 * write and 1024 records split across CPUs. Hex payload stays in run artifacts;
 * retain original length so truncation is explicit. Never symbolize each log. */
syscall:orbis:write:entry
/execname == "eboot.bin" && (arg0 == 1 || arg0 == 2) && arg2 > 0 &&
 ui_log_records[cpu] < 1024 / $1/ {
 ui_log_records[cpu]++;
 this->ui_log_size = arg2 < 256 ? arg2 : 256;
 printf("%6d %d %s ui-log tid %d fd %d bytes %d captured %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, arg0, arg2, this->ui_log_size);
 tracemem(copyin(arg1, this->ui_log_size), 256, this->ui_log_size);
}
syscall:orbis::entry /execname == "eboot.bin" && probefunc == "#75"/ {
 printf("%6d %d %s madvise-source tid %d addr 0x%x len 0x%x advice %d rip 0x%x\n",
     (timestamp-t0)/1000000, pid, execname, tid,
     uregs[R_RDI], uregs[R_RSI], (int)uregs[R_RDX], uregs[R_RIP]);
 ustack(12);
}
syscall:orbis:open:entry
/execname == "eboot.bin" && copyinstr(arg0) == "/dev/sshot"/ {
 printf("%6d %d %s sshot-open-source tid %d\n", (timestamp-t0)/1000000, pid, execname, tid);
 ustack(12);
}
syscall:orbis:orbis_thr_suspend_ucontext:entry
/execname == "eboot.bin" && !ui_first_suspend[pid, tid]/ {
 ui_first_suspend[pid, tid] = 1;
 printf("%6d %d %s first-suspend-source tid %d\n", (timestamp-t0)/1000000, pid, execname, tid);
 ustack(12);
}
syscall:orbis:dynlib_process_needed_and_relocate:entry /execname == "SceShellCore"/ {
	printf("%6d %d %s startup-599\n", (timestamp-t0)/1000000, pid, execname);
}
syscall:orbis:dynlib_get_list:entry /execname == "SceShellCore"/ {
	printf("%6d %d %s list-592\n", (timestamp-t0)/1000000, pid, execname);
	ustack(8);
}
syscall:orbis:orbis_mname:entry /execname == "SceShellCore" && arg2 != 0/ {
	printf("%6d %d %s heap-name %s\n", (timestamp-t0)/1000000, pid, execname, copyinstr(arg2));
	ustack(10);
}
/* Startup provenance for eager promotion: callback resolution, original
 * preload/profile queries and explicit provider arrival, without executing
 * imported Sony functions on the observer's behalf. */
syscall:orbis:dynlib_dlsym:entry
/execname == "SceSysCore.elf" || execname == "SceShellCore"/ {
 printf("%6d %d %s lookup %s\n", (timestamp-t0)/1000000, pid, execname, copyinstr(arg1));
 ustack(6);
}
syscall:orbis:dynlib_load_prx:entry
/execname == "SceSysCore.elf" || execname == "SceShellCore"/ {
 printf("%6d %d %s load-source %s\n", (timestamp-t0)/1000000, pid, execname, copyinstr(arg0));
 ustack(8);
}
syscall:orbis:orbis_get_proc_type_info:return
/execname == "SceSysCore.elf" || execname == "SceShellCore"/ { ustack(8); }
syscall:orbis:orbis_mdbg_service:entry
/arg0 == 0x4f504c54/ {
 printf("%6d %d %s lazy-call-source\n", (timestamp-t0)/1000000, pid, execname);
 ustack(12);
}
syscall:orbis::entry {
	self->a0 = arg0; self->a1 = arg1; self->a2 = arg2; self->a3 = arg3; self->a4 = arg4;
	self->a5 = arg5;
}
/* The old stat decoder elides arguments; use the actual userspace register. */
syscall:orbis::entry /probefunc == "compat11.stat"/ { self->a0 = uregs[R_RDI]; }
syscall:orbis::entry { @calls[execname, probefunc] = count(); }
/* IsInitOK's status travels in user memory even on syscall success.
 * Bound the observer and retain its caller to distinguish boot policy
 * from IPC-delivered errors. Output stays in the private run artifacts. */
syscall:orbis:orbis_regmgr_call:return
/self->a0 == 0x11 && errno == 0 && self->a2 != 0 && regmgr_init_records[pid] < 8/ {
 regmgr_init_records[pid]++;
 this->regmgr_init_status = *(uint32_t *)copyin(self->a2, 4);
 printf("%6d %d %s regmgr-init tid %d status 0x%x\n",
     (timestamp-t0)/1000000, pid, execname, tid, this->regmgr_init_status);
 ustack(12);
}
/* Heartbeat diagnosis: process totals merge the collector with its workers.
 * Keep exhaustive per-thread counts/results and sampled on-CPU PCs. Avoid
 * hot-path ustack symbolization of the large anonymous Mono module set. */
syscall:orbis::entry /execname == "eboot.bin"/ {
 @ui_calls[pid, tid, probefunc] = count();
}
syscall:orbis::return /execname == "eboot.bin"/ {
 @ui_returns[pid, tid, probefunc, errno] = count();
}
profile-19 /execname == "eboot.bin"/ {
 @ui_cpu[pid, tid, arg1 == 0] = count();
}
profile-19 /execname == "eboot.bin" && arg1 != 0 &&
 stringof(curthread->td_name) == "SceShellUIMain"/ {
 @ui_pcs[pid, tid, arg1] = count();
}
/* Successful 634 copies a stable 11.00 context. Print only scalar GPRs,
 * at most four snapshots per caller/target. No bytes or stack symbolization.
 * Offsets are established in t2-thread-suspend.md; no native CTF layout. */
syscall:orbis::return
/execname == "eboot.bin" && probefunc == "orbis_thr_get_ucontext" &&
 errno == 0 && ui_context_seen[pid, tid, self->a0] < 4/ {
 ui_context_seen[pid, tid, self->a0]++;
 this->ui_context = (uint64_t *)copyin(self->a1, 0x100);
 printf("%6d %d %s ui-context caller %d target %d rip 0x%x rsp 0x%x rbp 0x%x rax 0x%x rdi 0x%x rsi 0x%x\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->a0,
     this->ui_context[28], this->ui_context[31], this->ui_context[17],
     this->ui_context[15], this->ui_context[9], this->ui_context[10]);
}
END {
 printa("ui-call-count pid %d tid %d syscall %s count %@d\n", @ui_calls);
 printa("ui-return-count pid %d tid %d syscall %s errno %d count %@d\n", @ui_returns);
 printa("ui-cpu-samples pid %d tid %d kernel %d count %@d\n", @ui_cpu);
 printa("ui-pc pid %d tid %d pc 0x%x count %@d\n", @ui_pcs);
}
/* Record admissions as well as failures: a pending 632 never has a return
 * record. The caller TID must not be mistaken for the suspended target. */
syscall:orbis::entry
/probefunc == "orbis_thr_suspend_ucontext" || probefunc == "orbis_thr_resume_ucontext" ||
 probefunc == "orbis_thr_get_ucontext"/ {
 printf("%6d %d %s thread-context enter %s caller %d target %d context 0x%x\n",
     (timestamp-t0)/1000000, pid, execname, probefunc, tid, arg0,
     probefunc == "orbis_thr_get_ucontext" ? arg1 : 0);
}
syscall:orbis::return
/probefunc == "orbis_thr_suspend_ucontext" || probefunc == "orbis_thr_resume_ucontext" ||
 probefunc == "orbis_thr_get_ucontext"/ {
 printf("%6d %d %s thread-context return %s caller %d target %d result %d errno %d\n",
     (timestamp-t0)/1000000, pid, execname, probefunc, tid, self->a0, (int)arg0, errno);
}
/* READ mini-syscore spawn provenance. Record successful calls as well as
 * failures; fd inventory alone cannot prove who installed the AV channel. */
syscall:orbis::return
/probefunc == "socketpair" && errno == 0/ {
 this->fds = (int *)copyin(self->a3, 8);
 printf("%6d %d %s socketpair domain %d type %d protocol %d -> %d %d\n",
     (timestamp-t0)/1000000, pid, execname, self->a0, self->a1, self->a2,
     this->fds[0], this->fds[1]);
}
syscall:orbis::return
/probefunc == "orbis_rdup" || probefunc == "dup2" || probefunc == "wait4"/ {
 printf("%6d %d %s handoff %s(0x%x, 0x%x) = %d errno %d\n",
     (timestamp-t0)/1000000, pid, execname, probefunc,
     self->a0, self->a1, (int)arg0, errno);
}
/* Missing slots have no systrace argument decoder. Read the amd64 syscall
 * registers so #251's zero argN values cannot be mistaken for rfork flags.
 * Keep the live names too, for the implementation re-run. RIP identifies the
 * library syscall site; the remaining registers may be wrapper state, not
 * additional kernel arguments (rfork takes only flags).
 */
syscall:orbis::entry
/probefunc == "#251" || probefunc == "rfork" || probefunc == "orbis_rfork"/ {
	printf("%6d %d %s rfork tid %d flags 0x%x regs(0x%x, 0x%x, 0x%x, 0x%x, 0x%x, 0x%x) rip 0x%x\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, (uint32_t)uregs[R_RDI],
	    uregs[R_RDI], uregs[R_RSI], uregs[R_RDX], uregs[R_R10], uregs[R_R8], uregs[R_R9],
	    uregs[R_RIP]);
}
/* op-mol.15: UNIMPL slots have no argument decoder. Capture raw registers
 * and pair selectors with results; keep these probes when adapters become live.
 * r9 is intentional state in Sony's umtx wrappers; its meaning is unverified.
 */
syscall:orbis::entry
/probefunc == "#454" || probefunc == "_umtx_op" || probefunc == "orbis_umtx_op"/ {
	self->umtx = 1;
	self->umtx_op = (int)uregs[R_RSI];
	printf("%6d %d %s umtx tid %d op %d obj 0x%x val 0x%x uaddr1 0x%x uaddr2 0x%x r9 0x%x rip 0x%x\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, self->umtx_op,
	    uregs[R_RDI], uregs[R_RDX], uregs[R_R10], uregs[R_R8], uregs[R_R9], uregs[R_RIP]);
}
syscall:orbis::return /self->umtx/ {
	printf("%6d %d %s umtx tid %d op %d = %d errno %d\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, self->umtx_op, (int)arg0, errno);
	self->umtx = 0; self->umtx_op = 0;
}
syscall:orbis::entry
/probefunc == "#609" || probefunc == "budget_getid" || probefunc == "orbis_budget_getid"/ {
	self->budget_getid = 1;
	printf("%6d %d %s budget_getid tid %d regs(0x%x, 0x%x, 0x%x, 0x%x, 0x%x, 0x%x) rip 0x%x\n",
	    (timestamp - t0) / 1000000, pid, execname, tid,
	    uregs[R_RDI], uregs[R_RSI], uregs[R_RDX], uregs[R_R10], uregs[R_R8], uregs[R_R9],
	    uregs[R_RIP]);
}
syscall:orbis::return /self->budget_getid/ {
	printf("%6d %d %s budget_getid tid %d = %d errno %d\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, (int)arg0, errno);
	self->budget_getid = 0;
}
/* Observe exec attempts even before 59 is live, including their path. */
syscall:orbis::entry
/probefunc == "#59" || probefunc == "execve" || probefunc == "orbis_execve"/ {
	printf("%6d %d %s execve tid %d regs(0x%x, 0x%x, 0x%x) rip 0x%x\n",
	    (timestamp - t0) / 1000000, pid, execname, tid, uregs[R_RDI], uregs[R_RSI],
	    uregs[R_RDX], uregs[R_RIP]);
}
syscall:orbis::entry
/(probefunc == "#59" || probefunc == "execve" || probefunc == "orbis_execve") &&
    uregs[R_RDI] != 0/ {
	printf("%6d %d %s execve path %s\n", (timestamp - t0) / 1000000, pid, execname,
	    copyinstr(uregs[R_RDI]));
}
orbis:::nosys { printf("%6d %d %s nosys %d\n", (timestamp - t0) / 1000000, pid, execname, (int)arg0); }
syscall:orbis::return /errno != 0/ {
	printf("%6d %d %s fail %s(0x%x, 0x%x, 0x%x, 0x%x) = %d errno %d\n", (timestamp - t0) / 1000000,
	    pid, execname, probefunc, self->a0, self->a1, self->a2, self->a3, (int)arg0, errno);
	@fail[execname, probefunc, errno] = count();
}
/* path or name argument in arg0 */
syscall:orbis::return
/self->a0 != 0 && (probefunc == "open" || probefunc == "access" || probefunc == "mkdir" ||
    probefunc == "compat11.stat" || probefunc == "compat11.lstat" || probefunc == "readlink" ||
    probefunc == "chdir" || probefunc == "unlink" || probefunc == "rename" ||
    probefunc == "rmdir" || probefunc == "truncate" || probefunc == "compat11.statfs" ||
    probefunc == "chmod" || probefunc == "compat12.shm_open" || probefunc == "orbis_shm_open" || probefunc == "shm_unlink" ||
    probefunc == "orbis_evf_create" || probefunc == "orbis_evf_open" ||
    probefunc == "orbis_namedobj_create" || probefunc == "dynlib_load_prx" ||
    probefunc == "ksem_open" || probefunc == "kmq_open")/ {
	printf("%6d %d %s path %s(\"%s\", 0x%x) = %d errno %d\n", (timestamp - t0) / 1000000, pid,
	    execname, probefunc, copyinstr(self->a0), self->a1, (int)arg0, errno);
}
/* path in arg1 */
syscall:orbis::return
/self->a1 != 0 && (probefunc == "openat" || probefunc == "mkdirat" ||
    probefunc == "compat11.fstatat" || probefunc == "unlinkat")/ {
	printf("%6d %d %s path %s(%d, \"%s\") = %d errno %d\n", (timestamp - t0) / 1000000, pid,
	    execname, probefunc, (int)self->a0, copyinstr(self->a1), (int)arg0, errno);
}
syscall:orbis::return
/probefunc == "orbis_nmount" || probefunc == "nmount" ||
 probefunc == "orbis_unmount" || probefunc == "unmount"/ {
 printf("%6d %d %s storage %s iov/path 0x%x count/flags 0x%x flags 0x%x = %d errno %d\n",
     (timestamp-t0)/1000000, pid, execname, probefunc,
     self->a0, self->a1, self->a2, (int)arg0, errno);
}
/* Sony semaphores (549-556): args from registers, systrace has no layout for them */
syscall:orbis::entry /probefunc == "#549" || probefunc == "#550" || probefunc == "#551" ||
    probefunc == "#552" || probefunc == "#553" || probefunc == "#554" || probefunc == "#555" ||
    probefunc == "#556"/ {
	self->sem = 1;
	printf("%6d %d %s sema %s(0x%x, 0x%x, 0x%x, 0x%x)\n", (timestamp - t0) / 1000000, pid,
	    execname, probefunc, uregs[R_RDI], uregs[R_RSI], uregs[R_RDX], uregs[R_R10]);
}
syscall:orbis::entry /(probefunc == "#549" || probefunc == "#551") && uregs[R_RDI] != 0/ {
	printf("%6d %d %s sema name %s\n", (timestamp - t0) / 1000000, pid, execname,
	    copyinstr(uregs[R_RDI]));
}
syscall:orbis::return /self->sem/ {
	self->sem = 0;
	printf("%6d %d %s sema %s = %d errno %d\n", (timestamp - t0) / 1000000, pid, execname,
	    probefunc, (int)arg0, errno);
}
/* Identity causality: successful/failed reads and metadata only, never bytes. */
syscall:orbis:orbis_sysctl:entry /arg1 == 2/ {
 this->identity_mib = (int *)copyin(arg0, 8);
 self->identity_oid = this->identity_mib[0] == 7 &&
     (this->identity_mib[1] == 1075 || this->identity_mib[1] == 1076) ?
     this->identity_mib[1] : 0;
}
syscall:orbis:orbis_sysctl:return /self->identity_oid != 0/ {
 printf("%6d %d %s openpsid tid %d oid 7.%d result %d errno %d\n",
     (timestamp-t0)/1000000, pid, execname, tid, self->identity_oid, (int)arg0, errno);
 self->identity_oid = 0;
}
/* the MIB (first two levels) and, for name2oid, the name of a failed sysctl */
syscall:orbis:orbis_sysctl:return /errno != 0/ {
	this->m = (int *)copyin(self->a0, 8);
	printf("%6d %d %s sysctl mib %d.%d len %d = errno %d\n", (timestamp - t0) / 1000000, pid,
	    execname, this->m[0], this->m[1], (int)self->a1, errno);
}
syscall:orbis:orbis_sysctl:return /errno != 0 && self->a1 >= 4/ {
	this->m = (int *)copyin(self->a0, 16);
	printf("%6d %d %s sysctl mib4 %d.%d.%d.%d\n", (timestamp - t0) / 1000000, pid, execname,
	    this->m[0], this->m[1], this->m[2], this->m[3]);
}
syscall:orbis:orbis_sysctl:return /errno != 0 && self->a4 != 0 && self->a5 > 0 && self->a5 < 128/ {
	printf("%6d %d %s sysctl name %s\n", (timestamp - t0) / 1000000, pid, execname,
	    copyinstr(self->a4, self->a5));
}
/* 612: the flag word the kernel answered (op-mol.8) */
syscall:orbis:orbis_get_proc_type_info:return /errno == 0/ {
	this->q = (uint32_t *)copyin(self->a0, 16);
	printf("%6d %d %s proc_type_info flags 0x%x\n", (timestamp - t0) / 1000000, pid, execname,
	    this->q[3]);
}
/* Bounded IPMI correlation is composed from pad_trace.d below. */
proc:::create {
	printf("%6d %d %s proc create child %d\n", (timestamp - t0) / 1000000, pid, execname,
	    args[0]->p_pid);
}
proc:::exec { printf("%6d %d %s proc exec %s\n", (timestamp - t0) / 1000000, pid, execname,
	    stringof(arg0)); }
proc:::exec-failure { printf("%6d %d %s proc exec-failure %d\n", (timestamp - t0) / 1000000, pid,
	    execname, arg0); }
proc:::exec-success { printf("%6d %d %s proc exec-success\n", (timestamp - t0) / 1000000, pid,
	    execname); }
proc:::exit { printf("%6d %d %s proc exit reason %d\n", (timestamp - t0) / 1000000, pid, execname,
	    arg0); }
proc:::signal-send /execname != "dtrace"/ {
	printf("%6d %d %s signal-send %d to %d (%s)\n", (timestamp - t0) / 1000000, pid, execname,
	    arg2, args[1]->p_pid, stringof(args[1]->p_comm));
}
/* Native FreeBSD trap admission, before Mono's handler consumes SIGSEGV.
 * Saved user registers and stack identify the actual fault, not the later
 * fatal-report signal. Bounded; no user code bytes are copied. */
fbt::trapsignal:entry /execname == "eboot.bin" && ui_faults[pid] < 32/ {
 ui_faults[pid]++;
 this->ksi = (struct ksiginfo *)arg1;
 printf("%6d %d %s ui-native-fault tid %d signal %d code %d address 0x%x rip 0x%x rsp 0x%x rax 0x%x rbx 0x%x rcx 0x%x rdx 0x%x rsi 0x%x rdi 0x%x\n",
     (timestamp-t0)/1000000, pid, execname, tid,
     this->ksi->ksi_info.si_signo, this->ksi->ksi_info.si_code,
     (uint64_t)this->ksi->ksi_info.si_addr, uregs[R_RIP], uregs[R_RSP],
     uregs[R_RAX], uregs[R_RBX], uregs[R_RCX], uregs[R_RDX],
     uregs[R_RSI], uregs[R_RDI]);
 ustack(24);
}
sce:::dynlib-map { printf("%6d %d %s map handle %d %s base 0x%x text 0x%x-0x%x\n",
	    (timestamp - t0) / 1000000, arg0, execname, arg1, stringof(arg2), arg3, arg4, arg5); }
sce:::mdbg-out-text { printf("%6d %d %s mdbg %s\n", (timestamp - t0) / 1000000, pid, execname,
	    stringof(arg1)); }
END { printa("count %s %s %@d\n", @calls); printa("failcount %s %s errno %d: %@d\n", @fail); }
EOF
cat /mnt/evf_trace.d >> $R/trace.d || exit 1
if [ "$S24_ARCH" = aarch64 ]; then
    # Host composition reuses the base above without native x86 register reads.
    cp -f /mnt/arm64-trace.d $R/trace.d || exit 1
    cat /mnt/evf_trace.d >> $R/trace.d || exit 1
    if [ "$OPGPU_NO_DRAW" = 1 ]; then
        cat /mnt/gpu_trace.d >> $R/trace.d || exit 1
        for gpu_probe in sce:::gpu-op sce:::gpu-wire sce:::gpu-phase sce:::kevent-deliver \
            fbt::graphics_ioctl:entry fbt::graphics_ioctl:return \
            fbt::codec_ioctl:entry fbt::codec_ioctl:return \
            fbt::orbis_dce_ioctl:entry fbt::orbis_dce_ioctl:return \
            fbt::sys_ioctl:entry fbt::sys_ioctl:return fbt::orbis_gpu_send:entry fbt::orbis_gpu_send:return; do
            dtrace -l -n "$gpu_probe" > "$R/gpu-probes.txt" 2>&1 || exit 1
            cat "$R/gpu-probes.txt"
            awk '$1 ~ /^[0-9]+$/ { found=1 } END { exit !found }' "$R/gpu-probes.txt" || exit 1
        done
    fi
else
cat /mnt/gpu_trace.d >> $R/trace.d || exit 1
cat /mnt/pad_trace.d >> $R/trace.d || exit 1
# Fail on missing required observer probes instead of accepting an empty trace
# under -Z (the older, unrelated fragments intentionally tolerate absent SDT).
dtrace -l -n 'sce:::gpu-op' -n 'fbt::graphics_ioctl:' \
    -n 'fbt::codec_ioctl:' -n 'fbt::orbis_dce_ioctl:' -n 'fbt::sys_ioctl:' || exit 1
# Check each required probe separately: one match must not hide another's absence.
# copyin/copyout are IFUNC resolvers; require the actual SMAP/ERMS implementations.
for pad_probe in syscall:orbis:open:entry syscall:orbis:open:return \
    syscall:orbis:orbis_ioctl:entry syscall:orbis:orbis_ioctl:return \
    syscall:orbis:read:entry syscall:orbis:read:return \
    syscall:orbis:orbis_ipmimgr_call:entry syscall:orbis:orbis_ipmimgr_call:return \
    fbt:kernel:copyin_*smap_*:entry fbt:kernel:copyin_*smap_*:return \
    fbt:kernel:copyout_*smap_*:entry fbt:kernel:copyout_*smap_*:return \
    fbt:orbis:ipmi_enqueue:entry fbt:orbis:ipmi_finish:entry
do
    # This dtrace can return zero for a description with no matches. Check
    # the numeric listing rows as well as its exit status; -Z must not hide it.
    dtrace -l -n "$pad_probe" > "$R/pad-probes.txt" 2>&1
    pad_probe_rc=$?
    cat "$R/pad-probes.txt"
    if [ "$pad_probe_rc" -ne 0 ] || ! awk '$1 ~ /^[0-9]+$/ { found=1 } END { exit !found }' "$R/pad-probes.txt"; then
        echo "ERROR: required S24 observer probe missing: $pad_probe"
        exit 1
    fi
done
fi # Byte captures and SMAP pad/IPMI observers stay on amd64.
if [ "$S24_ARCH" = aarch64 ]; then
    for arm_probe in syscall:orbis::entry sce:xi::refused sce:xi::report sce:xi::trap proc:::exec-success; do
        dtrace -l -n "$arm_probe" > "$R/arm-probes.txt" 2>&1 || exit 1
        cat "$R/arm-probes.txt"
        awk '$1 ~ /^[0-9]+$/ { found=1 } END { exit !found }' "$R/arm-probes.txt" || exit 1
    done
fi
if [ "$PAD_SCRIPT" = 1 ]; then
    cat /mnt/pad-script-trace.d >> $R/trace.d || exit 1
    for pad_feed_probe in fbt:orbis:sce_hid_pad_set:entry fbt:orbis:sce_hid_pad_set:return; do
        dtrace -l -n "$pad_feed_probe" > "$R/pad-probes.txt" 2>&1
        pad_feed_rc=$?
        cat "$R/pad-probes.txt"
        if [ "$pad_feed_rc" -ne 0 ] || ! awk '$1 ~ /^[0-9]+$/ { found=1 } END { exit !found }' "$R/pad-probes.txt"; then
            echo "ERROR: required S24 producer probe missing: $pad_feed_probe"
            exit 1
        fi
    done
fi
if [ "$OPGPU_NO_DRAW" = 1 ]; then
    echo 'BEGIN { runtime_capture = 1; }' >> $R/trace.d
    dtrace -l -n 'sce:::gpu-phase' -n 'sce:::kevent-deliver' || exit 1
fi
if [ "$GNM_PAYLOAD" = 1 ]; then
    cat /mnt/gnm_trace.d >> $R/trace.d || exit 1
    dtrace -l -n 'fbt::soreceive:' -n 'fbt::sousrsend:' || exit 1
fi
if [ "$S24_ARCH" = aarch64 ]; then
    # Compile the final composition, including the native test producer, before
    # starting Sony. Listing probes alone cannot check CTF or argument types.
    dtrace -e -s "$R/trace.d" "$ncpu" "$JID" || exit 1
fi
# $1 is the CPU count (per-CPU budgets); $2 scopes pad/IPMI to this exact jail.
if [ "$DEV" = 1 ]; then
    # Persistent sessions stream mdbg/klog through the console. Keep only the
    # finite scripted pad probes; a full syscall trace would grow indefinitely.
    cat > "$R/trace.d" <<'DEVTRACE'
#pragma D option quiet
BEGIN { t0 = timestamp; devcpus = $1; devjid = $2; printf("S24-DT-READY\n"); }
BEGIN { printf("S24-PAD-CLOCK uptime_ms %d\n", timestamp/1000000); }
DEVTRACE
    if [ "$PAD_SCRIPT" = 1 ]; then
        cat /mnt/pad-script-trace.d >> "$R/trace.d" || exit 1
    fi
fi
dtrace -Z -s $R/trace.d -o $R/dt.txt "$ncpu" "$JID" 2> $R/dt.err & D=$!
i=0; until grep -q S24-DT-READY $R/dt.txt 2>/dev/null || [ $i -ge 120 ] || ! kill -0 $D 2>/dev/null
do sleep 1; i=$((i+1)); done
echo dtrace-waited=$i
cat $R/dt.err
if ! grep -q S24-DT-READY $R/dt.txt 2>/dev/null || ! kill -0 $D 2>/dev/null; then
    echo 'ERROR: S24 observer did not start'; exit 1
fi

dmesg -c > /dev/null
cd $W
for pre_file in $PRE_FILES; do
	cp -f "${pre_file%:*}" "${pre_file##*:}" || exit 1
	chmod 755 "${pre_file##*:}"
done
if [ "$LAUNCH" = mini ]; then
	sha256 /mini-syscore.elf /SceSysAvControl.elf /system/sys/SceSysCore.elf
fi
# Original firmware prelaunch, explicit in the run config and trace. No
# synthetic endpoint or Sony state mutation; all jail processes are cleaned.
pre_n=0
for pre in $PRE; do
	pre_n=$((pre_n+1)); pre_path=${pre%:*}; pre_lead=${pre##*:}
	jexec -d $W sony "$pre_path" > "$R/pre-$pre_n.txt" 2>&1 < /dev/null &
	echo "prelaunch=$pre_path pid=$! lead=$pre_lead"
	sleep "$pre_lead"
done
# jexec execs the command: $! is the Sony process.
if [ "$PAD_SCRIPT" = 1 ]; then
    pad_clock=$(sysctl -n debug.s24_pad.control) || exit 1
    PAD_START=${pad_clock##*:}
    export PAD_START JID R
    if [ "$PAD_LOGIN_BUDGET" -gt 0 ]; then
        echo "S24-PAD-LOGIN-START seconds=$PAD_LOGIN_BUDGET"
    fi
fi
jexec -d $W sony $PROG > $R/out.txt 2>&1 < /dev/null & P=$!
MEMS=
if [ "$S24_ARCH" = aarch64 ]; then
    # Translated processes are much larger than native ones (op-xe1.26.28):
    # sample resident sizes and the page counters every 10 s until teardown.
    ( while :; do
        echo "--- mem epoch $(date +%s)"
        sysctl -n vm.stats.vm.v_free_count vm.stats.vm.v_wire_count \
            vm.stats.vm.v_active_count vm.stats.vm.v_inactive_count \
            vm.stats.vm.v_laundry_count 2>/dev/null | tr '\n' ' '; echo
        ps -axo pid,rss,vsz,comm -J sony 2>/dev/null | sort -k2 -n -r | head -20
        sleep 10
      done ) > $R/mem.txt 2>&1 & MEMS=$!
fi
if [ -n "$LAUNCH_TITLE" ] && [ "$DEV" = 0 ]; then
    lnc_worker > "$R/lnc_kick.txt" 2>&1 & LNC_PID=$!
fi
if [ "$OBSERVER" = 1 ]; then
    observer_worker > "$R/observer-worker.txt" 2>&1 & OBSERVER_PID=$!
fi
if [ "$PAD_NATIVE_TRACE" = 1 ]; then
    sh /mnt/pad-native-guest.sh "$JID" "$R" > "$R/pad-native-worker.txt" 2>&1 &
    PAD_NATIVE_PID=$!
fi
if [ "$PAD_SCRIPT" = 1 ]; then
    if [ "$DEV" = 1 ]; then
        # Explicitly share the normal terminal export's source with the gate
        # reader and live forwarder; inherited overrides must not split them.
        PAD_TERMINAL=/var/log/orbis-sony-console.log
        export PAD_TERMINAL
        (
            sh /mnt/pad-script.sh & pad_child=$!
            trap 'kill "$pad_child" 2>/dev/null || :; wait "$pad_child" 2>/dev/null || :; exit 1' HUP INT TERM
            # Publish the status atomically: readers poll pad-script.rc and must
            # never see a created but still empty file.
            wait "$pad_child"; echo "$?" > "$R/pad-script.rc.tmp"
            mv -f "$R/pad-script.rc.tmp" "$R/pad-script.rc"
        ) > "$R/pad-script.txt" 2>&1 & PAD_PID=$!
    else
        sh /mnt/pad-script.sh > "$R/pad-script.txt" 2>&1 & PAD_PID=$!
    fi
fi
echo "started pid $P at $(date +%T)"

# rc.d/jail retains both base cat drains for the whole jail lifetime.
jpids() {
	# DRAIN_PIDS may hold one pid per line; awk -v rejects a newline in a value.
	ps -ax -o jid= -o pid= | awk -v j=$JID -v d="$(printf '%s ' $DRAIN_PIDS)" '
	    BEGIN { n=split(d,a); for(i=1;i<=n;i++) drain[a[i]]=1 }
	    $1 == j && !($2 in drain) { print $2 }'
}
snap() {
	echo "--- snapshot $1 at $(date +%T)"
	ps -axww -o jid,pid,ppid,pgid,stat,wchan,nlwp,time,comm,args | awk -v j=$JID 'NR == 1 || $1 == j'
	for p in $(jpids); do
		procstat -kk $p 2>&1 | head -60
	done
}
np_snapshot() {
if [ "$NP_SNAPSHOT" = 1 ]; then
	# READ offsets for the pinned 11.00 userspace image (allocator N1/N4).
	# Refuse another image; memory-read failure is unavailable, never zero.
	if [ "$(sha256 -q /system/common/lib/libSceNpCommon.sprx)" = e287986bcbd019553f913215d8ffb1f5bc05b2113e5c6326ac688745a4b509f3 ]; then
		sysctl -n kern.sce.dynlib_maps > "$R/maps.txt"
		ps -ax -o jid= -o pid= -o comm= | awk -v j=$JID '$1==j && $3 ~ /ShellCore/ {print $2}' > "$R/shell-pids"
		while read shellpid; do
			# The diagnostic map reader intentionally skips an aspace whose
			# loader lock is busy. Retry briefly instead of calling that absence.
			nptry=0; npbase=
			while [ "$nptry" -lt 20 ]; do
				sysctl -n kern.sce.dynlib_maps > "$R/maps.txt"
				npbase=$(awk -v p="$shellpid" '$1==p && $7=="/system/common/lib/libSceNpCommon.sprx" {print $3}' "$R/maps.txt")
				[ -n "$npbase" ] && break
				nptry=$((nptry+1)); sleep 0.1
			done
			case "$npbase" in
			''|*[!0-9a-fA-Fx]*) echo "np-snapshot pid=$shellpid unavailable-provider-absent-or-ambiguous" ;;
			0x[0-9a-fA-F]*)
				npword=$((npbase+0x480ac)); npptrs=$((npbase+0x480c0))
				echo "np-snapshot pid=$shellpid base=$npbase"
				timeout -k 2 20 lldb --batch -p "$shellpid" \
				    -o "memory read -f x -s 4 -c 1 $npword" \
				    -o "memory read -f x -s 8 -c 2 $npptrs" -o detach
				echo "np-snapshot-rc=$?" ;;
			*) echo "np-snapshot pid=$shellpid unavailable-provider-absent" ;;
			esac
		done < "$R/shell-pids"
	else echo 'np-snapshot unavailable-image-mismatch'; fi
fi
}
t=0
dev_ready=0
dev_failed=0
DEV_TERMINAL_PID=
if [ "$DEV" = 1 ]; then
    echo "S24-DEV-WAIT seconds=$WAIT"
    printf '%s\n' $DEV_TITLES > "$R/dev-titles"
    sh /mnt/dev-guest.sh serve &
    sh /mnt/dev-guest.sh terminal & DEV_TERMINAL_PID=$!
fi
while [ "$DEV" = 1 ] || [ $t -lt $WAIT ]; do
    if [ "$DEV" = 1 ]; then
        if [ -f "$R/dev.stop" ]; then
            [ "$dev_ready" = 1 ] || dev_failed=1
            break
        fi
        if [ "$PAD_SCRIPT" = 1 ] &&
            { grep -q '^pad-login failed:' "$R/pad-script.txt" ||
              { [ -f "$R/pad-script.rc" ] && [ "$(cat "$R/pad-script.rc")" != 0 ]; }; }; then
            echo 'S24-DEV-FAILED pad worker failed'
            dev_failed=1; break
        fi
        if [ "$dev_ready" = 0 ] &&
            grep -Fq 'LoadSync : TopMenu : LayerScene' /var/log/orbis-sony-console.log &&
            { [ "$PAD_SCRIPT" = 0 ] ||
              { grep -q '^pad-script-complete$' "$R/pad-script.txt" &&
                # The script prints its marker before its EXIT trap writes the
                # final neutral sample; the rc file appears only after the trap,
                # so host keyboard input cannot race that last write.
                [ -f "$R/pad-script.rc" ] && [ "$(cat "$R/pad-script.rc")" = 0 ]; }; }; then
            echo S24-DEV-READY
            dev_ready=1
        fi
        if [ "$dev_ready" = 0 ] && [ "$t" -ge "$WAIT" ]; then
            echo 'S24-DEV-FAILED dev home/pad readiness timed out'
            dev_failed=1; break
        fi
    fi
	# Persistent readiness must not block in a diagnostic procstat/stack walk.
	if [ "$DEV" = 0 ]; then
	case $t in 3|10|30) snap $t ;; esac
	if [ "$NP_SNAPSHOT" = 1 ] && [ "$t" -eq 12 ]; then
		echo "np-snapshot-phase=early"; np_snapshot
	fi
	fi
	if ! kill -0 $P 2>/dev/null && [ -z "$(jpids)" ]; then
		if [ "$DEV" = 1 ]; then
			echo 'S24-DEV-FAILED Sony jail exited'
			dev_failed=1
		fi
		echo "jail empty after ${t}s"; break
	fi
	sleep 1; t=$((t+1))
done
if [ -n "$DEV_TERMINAL_PID" ]; then
    kill "$DEV_TERMINAL_PID" 2>/dev/null || :
    wait "$DEV_TERMINAL_PID" 2>/dev/null || :
fi
alive=0; kill -0 $P 2>/dev/null && alive=1
echo "waited=$t prog-alive=$alive"
if [ "$PAD_SCRIPT" = 1 ]; then
    pad_rc=0
    if kill -0 "$PAD_PID" 2>/dev/null; then
        kill "$PAD_PID" 2>/dev/null || :
    fi
    wait "$PAD_PID" || pad_rc=$?
    PAD_PID=
    echo "pad-script-worker-rc=$pad_rc" >> "$R/pad-script.txt"
fi

# Native observation covers WAIT, not the slow final procstat/stack snapshots.
# A target exiting during those diagnostics must not turn a completed window
# into target-exited. Exits inside the window remain explicit failures.
if [ "$PAD_NATIVE_TRACE" = 1 ]; then
    pad_native_cleanup
fi
if [ "$OBSERVER" = 1 ]; then
    observer_cleanup
    # Export before final snapshots, terminal/DECI and the large trace.
    observer_export
fi

if [ -n "$LAUNCH_TITLE" ] && [ "$DEV" = 0 ]; then
    lnc_cleanup
    echo '=== lnc_kick ==='
    cat "$R/lnc_kick.txt"
fi
if [ "$DEV" = 0 ] && [ "$dev_failed" = 0 ]; then
if [ -n "$MEMS" ]; then
    kill "$MEMS" 2>/dev/null; wait "$MEMS" 2>/dev/null
    echo "=== memory ==="
    cat $R/mem.txt
fi
echo "=== final ==="
snap final
if [ "$LAUNCH" = mini ]; then
    echo '--- retail mounts (host paths, native flags)'
    mount -p | awk '$2 ~ /^\/jails\/sony(\/|$)/'
    echo '--- retail statfs from Sony jail'
    jexec sony df -k /system /system_ex /preinst /preinst2 /system_data /user /eap_user /update
fi
sysctl -n kern.sce.dynlib_maps
echo "np-snapshot-phase=final"
np_snapshot
for p in $(jpids); do
	echo "--- procstat -f/-v/-t $p"
	# Bounded: a kernel bug in a descriptor or thread walk must not wedge the run.
	timeout -k 2 10 procstat -f $p 2>&1; echo "procstat-f-rc=$?"
	timeout -k 2 10 procstat -t $p 2>&1; echo "procstat-t-rc=$?"
	timeout -k 2 10 procstat -v $p 2>&1 | head -150
	if [ "$S24_ARCH" = aarch64 ]; then
	    # Translator mappings sit above the guest window, past the first 150.
	    echo "--- procstat -v by resident pages $p"
	    timeout -k 2 30 procstat -v $p > $R/vm-$p.txt 2>&1
	    sort -k5 -n -r $R/vm-$p.txt | head -15
	    # Totals: guest window (< 0x800000000000) versus translator mappings,
	    # and resident pages by mapping size class (log2 pages).
	    awk -v pid=$p '$1 == pid && $5 ~ /^[0-9]+$/ {
	        side = (length($2) > 14 || ($2 >= "0x800000000000" && length($2) == 14)) ? "host" : "guest"
	        n[side]++; r[side] += $5
	        len = 0; sz = $5; while (sz > 1) { sz /= 2; len++ }
	        h[side " res2^" len] += $5; c[side " res2^" len]++ }
	        END { for (k in n) printf "total %s maps %d resident %d pages\n", k, n[k], r[k]
	              for (k in h) printf "class %s maps %d resident %d pages\n", k, c[k], h[k] }' \
	        $R/vm-$p.txt | sort
	fi
done
echo "=== stacks ==="
if [ "$S24_ARCH" = aarch64 ]; then
    echo 'SKIP userspace-stacks: native ustack cannot unwind translated x86 frames'
else
    . /mnt/stacks.sh
fi
# End the observation before cleanup can wake supervisors or close AV sockets.
kill $D; wait $D
if [ "$PAD_NATIVE_TRACE" = 1 ]; then
    # Keep the same lossless compressed export and stderr failure checks.
    # Small lifecycle/error logs are also plaintext in results.log, independent
    # of the compressed trace. Do not duplicate the native event stream here.
    echo '=== pad-native ==='
    cat "$R/pad-native-worker.txt"
    [ ! -f "$R/pad-native.err" ] || cat "$R/pad-native.err"
    cat "$R/pad-native-worker.txt" >> "$R/dt.txt"
    [ ! -f "$R/pad-native-dt.txt" ] || cat "$R/pad-native-dt.txt" >> "$R/dt.txt"
    [ ! -f "$R/pad-native.err" ] || cat "$R/pad-native.err" >> "$R/dt.err"
fi
if [ "$PAD_SCRIPT" = 1 ]; then
    echo '=== pad-script ==='
    cat "$R/pad-script.txt"
    # Detach only after observer shutdown; cleanup is not a scripted edge.
    pad_cleanup || exit 1
fi
echo "=== stdout ==="
cat $R/out.txt
for pre_out in "$R"/pre-*.txt; do
	[ ! -f "$pre_out" ] || { echo "--- $pre_out"; cat "$pre_out"; }
done
echo "=== terminal ==="
cat /var/log/orbis-sony-console.log
echo "=== deci ==="
cat /var/log/orbis-sony-deci.log
echo "=== klog ==="
dmesg
echo "=== cores ==="
if [ "$S24_ARCH" = aarch64 ]; then
    echo 'SKIP x86-core-lldb: translated process core reading is not validated'
else
for c in $W/*.core; do
	[ -e "$c" ] || continue
	echo "--- core $c"
	procstat -v $c 2>&1 | head -200
	lldb --batch -c $c -o 'register read' -o 'thread list' -o 'bt' 2>&1 | head -80
	# The load trace survives process exit. Read the same allocator scalars
	# from its core if the live diagnostic missed the process/lock window.
	case "$c" in */SceShellCore.elf.*.core) shellcore=1 ;; *) shellcore=0 ;; esac
	if [ "$NP_SNAPSHOT" = 1 ] && [ "$shellcore" = 1 ] &&
	    [ "$(sha256 -q /system/common/lib/libSceNpCommon.sprx)" = e287986bcbd019553f913215d8ffb1f5bc05b2113e5c6326ac688745a4b509f3 ]; then
		npbase=$(awk '/SceShellCore.elf map handle .*\/system\/common\/lib\/libSceNpCommon.sprx base / { for (i=1;i<NF;i++) if ($i=="base") print $(i+1) }' "$R/dt.txt" | sort -u)
		case "$npbase" in
		''|*[!0-9a-fA-Fx]*) echo 'np-snapshot-phase=core unavailable-provider-absent-or-ambiguous' ;;
		0x[0-9a-fA-F]*)
			echo "np-snapshot-phase=core base=$npbase"
			timeout -k 2 20 lldb --batch -c "$c" \
			    -o "memory read -f x -s 4 -c 1 $((npbase+0x480ac))" \
			    -o "memory read -f x -s 8 -c 2 $((npbase+0x480c0))"
			echo "np-core-snapshot-rc=$?" ;;
		esac
	fi
done
fi
echo "=== files ==="
for d in /user /system_data /data /system_tmp; do
	[ -e "$J$d" ] && find "$J$d" -ls 2>&1 | head -40
done
else
    # Persistent dev shutdown/reload needs a short clean stop, not a full
    # retrospective run capture (32 stack samples alone can take minutes).
    # The terminal stream and console/results logs already exist on the host.
    echo 'S24-DEV-SHUTDOWN skipping final diagnostics and database export'
    kill "$D"; wait "$D"
    echo '=== pad-script ==='
    [ ! -f "$R/pad-script.txt" ] || cat "$R/pad-script.txt"
    pad_cleanup || dev_failed=1
fi
echo "=== teardown ==="
# Begin bounded teardown. Freeze the launch supervisor first, then all clients,
# before killing any child: otherwise wait4/socket EOF can trigger restarts.
# Keep the jail-owned terminal drains; all signals are scoped to the jail.
jexec sony kill -STOP "$P" 2>/dev/null
i=0
while [ $i -lt 10 ]; do
	clients=$(jpids)
	[ -n "$clients" ] || break
	for p in $clients; do jexec sony kill -STOP "$p" 2>/dev/null; done
	for p in $clients; do jexec sony kill -KILL "$p" 2>/dev/null; done
	sleep 1; i=$((i+1))
done
left=$(jpids | wc -l | tr -d ' ')
echo "teardown-left=$left"
teardown_status=0
if kill -0 "$P" 2>/dev/null; then
	echo 'S24-WARN: program still alive after bounded jail cleanup'
	teardown_status=1
else
	wait "$P"; echo "prog-status=$?"
fi
[ "$left" -eq 0 ] || teardown_status=1
echo "teardown-status=$teardown_status"
# End bounded teardown.
# Export stable directory-install evidence after all Sony writers have stopped.
# Keep the existing 40-entry cap everywhere else.
if [ "$DEV" = 0 ] && [ "$dev_failed" = 0 ]; then
for entry in system-ex-app:/system_ex/app user-app:/user/app user-appmeta:/user/appmeta mms:/system_data/priv/mms; do
    echo "=== ${entry%%:*} ==="
    directory="$J${entry#*:}"
    if [ -e "$directory" ]; then find "$directory" -ls 2>&1; else echo absent; fi
done
for entry in app_db_base64:app.db app_db_journal_base64:app.db-journal; do
    database="$J/system_data/priv/mms/${entry#*:}"
    [ -f "$database" ] || continue
    echo "=== ${entry%%:*} ==="
    b64encode -r - < "$database" || exit 1
done
fi
# Export only after cleanup. A full UI run produces hundreds of MiB of
# repetitive trace; raw UART export used to exhaust the host deadline before
# cleanup was even attempted. The driver restores the exact trace.txt bytes.
echo "=== trace_gzip_base64 ==="
grep -v S24-DT-READY "$R/dt.txt" | gzip -c | b64encode -r -
echo "=== trace_stderr ==="
# Drops and runtime faults may arrive after the startup stderr snapshot.
cat "$R/dt.err"
echo "=== end ==="
exit "$((teardown_status || dev_failed))"
