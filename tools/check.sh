#!/bin/sh
#
# The M0 check in one command (op-bmr.40), then a one-screen summary.
#
# Usage: tools/check.sh [all [--vm-host HOST [--dry-run] [--allow-dirty]]|kernel|orbis --only GROUP|IMAGE|RECORD|--help]
#   all     (default) pins, keys, contracts, build.sh all, mkimage.sh, tools/qemu/smoke.py,
#           tests/orbis/run.py (the full gate is mandatory before EVERY merge)
#           all --vm-host bc250 sends HEAD and runs every step on that KVM host.
#           --allow-dirty sends committed HEAD only (local changes excluded).
#           --dry-run prints commands without contacting the host or writing files.
#           --allow-cold explicitly permits a cold world (~75 min on BC-250).
#           Logs return to obj/check/<run-id>/. See tools/README.md for setup/recovery.
#   kernel  pins, keys, contracts and build.sh kernel only: no image, no boot. It takes the lock all the same:
#           build.sh applies the patches to the FreeBSD tree and writes the shared obj
#           Reports PARTIAL; it never qualifies a merge.
#
#   orbis --only <selector> [--only <selector> ...]
#           development gate with selected Orbis groups/images/syscall nr or name, plus
#           dependencies; pins, keys, contracts, incremental build, ONE test image, selected VM run.
#           No smoke boot. Reports PARTIAL; it never qualifies a merge.
#   quick [--base REF] [--dry-run]
#           path-based development selection plus host checks and canaries; default base main.
#           Unknown paths fall back to all. --dry-run only prints the plan.
#
# Exit status: 0 only when every step and every check of all (the default, no selection) passed
# on pinned sources, none SKIPPED; 1 when a step failed; 3 when the image is in use; 4 when every
# step passed but OP_PIN_OVERRIDE=1 (summary "UNPINNED": an overridden run never reports a clean
# pass); 5 when a partial run (kernel or orbis --only) passed on pinned sources, or a full run
# passed with SKIPPED checks (not a merge gate); 129/130/143 on HUP/INT/TERM (the running step
# gets the signal too).
# quick --dry-run returns 0 for successful planning only; it runs no checks.
# Precedence: signals, image in use (3), failure (1), UNPINNED (4), partial or skipped pass (5).
# A successful UNPINNED partial run returns 4 and reports PARTIAL UNPINNED: source-pin
# trust takes precedence over partial success as the more cautious non-zero status.
#
# A check whose inputs are absent (the title check, op-gf6.31) reports SKIP: the run returns 5
# at best, the verdict line says "N orbis check(s) SKIPPED" and the summary lists them.
# OP_TITLE_REQUIRED=1 turns that SKIP into a failure when title or xlate is selected (a full
# run selects both; orbis --only of another group does not).
#
# Environment: ORBDATA (orbdata checkout for tools/contracts, default ~/src/orbkit-dev/orbdata);
# ORBSDK (orbsdk checkout for tools/contracts' orbsdk facts, default ~/src/orbis-ports/orbsdk);
# as tools/build/build.sh (FREEBSD_SRC, MAKEOBJDIRPREFIX, JOBS, OP_PIN_OVERRIDE,
# SOURCE_DATE_EPOCH, REPRODUCIBLE) and tests/orbis/run.py (PS4ABI_CONSOLE_RUN; for the title
# check OP_PS4_FW, OP_TITLE_APP or ORBIS_KIT_DIR, OP_TITLE_REQUIRED). Logs go to
# $MAKEOBJDIRPREFIX/check/<date>/ (OP_CHECK_LOGS selects the board run's private staging directory).
#
# The lock: $MAKEOBJDIRPREFIX/image and the obj tree are shared by every run. The check takes
# $MAKEOBJDIRPREFIX/image.lock, a symbolic link whose target is the owner's pid and
# process start time (LC_ALL=C ps -o lstart), so a reused pid is seen as stale. It refuses to start
# while a live owner holds the lock, or while a QEMU process uses an image under
# $MAKEOBJDIRPREFIX/image. A stale lock is not taken over: the check names it and stops, and a
# person removes it. The lock and the QEMU test protect check.sh runs against each other only:
# tools/qemu/run.sh, smoke.py and tests/orbis/run.py started by hand take no lock, and the
# QEMU test sees only a VM that is already running.
#
# The QEMU pin: the pins step compares the version that qemu-system-x86_64 --version prints
# with QEMU_TAG on macOS, QEMU_KVM_TAG on Linux. It cannot see which commit or patches
# the binary was built from.
#
# Signals: every step runs in its own process group (job control, set -m: a background job of
# a shell without it starts with SIGINT ignored, so Ctrl-C would not reach it). On HUP, INT or
# TERM the check sends TERM to the step's group, KILL after 5 s, and exits 129/130/143; the
# lock is released on exit only. A signal that lands between the fork of a step and the shell
# learning its pid is held until the pid is known. Steps read /dev/null: with job control a
# background step that read the terminal would stop on SIGTTIN.
#
# Limit: SIGKILL of check.sh (or a crash) cannot run the cleanup. The step's process group
# then runs on, and the lock reads as stale (dead pid). The pgid of the last step is in
# $MAKEOBJDIRPREFIX/image.lock.step; the stale-lock message prints it. A person kills that
# group and removes both files. The message prints the group's processes (pid, start time,
# command), because the number can be reused; when the group is gone it says so. SIGKILL of
# check.sh during the 5 s grace also leaves the KILL timer running: harmless, it only signals a
# group that is already ending.
#
# A step that leaves processes in its group (exit 0, but a child still runs) fails: "left
# processes in group N"; the group is then ended.
#
set -u
set -m

# All gate descendants, including direct/quick runs, use the reference lowering.
export OPGPU_FLOAT=exact

case "${1:-all}" in
-h|--help) sed -n '2,/^set -u/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
quick) shift; exec python3 "$(dirname "$0")/../tests/orbis/impact.py" "$@" ;;
all|kernel|orbis) what=${1:-all}; [ "$#" -eq 0 ] || shift ;;
*) echo "usage: $0 [all|kernel|orbis --only GROUP|IMAGE|RECORD|quick [--base REF] [--dry-run]|--help]" >&2; exit 2 ;;
esac

REPO=$(cd "$(dirname "$0")/.." && pwd)
vm_host=""
if [ "$what" = all ] && [ "${1:-}" = --vm-host ]; then
	[ "$#" -ge 2 ] || { echo "check: --vm-host needs an SSH host" >&2; exit 2; }
	vm_host=$2; shift 2
	case "$vm_host" in
	""|[!a-zA-Z0-9]*|*[!a-zA-Z0-9_.-]*) echo "check: --vm-host needs an SSH alias" >&2; exit 2 ;;
	esac
	# Delegate before any local pin check, directory creation, image lock or build.
	exec python3 -B "$REPO/tools/gate_remote.py" --host "$vm_host" "$@"
fi

# Parse after remote delegation so the remote worker receives explicit consent.
if [ "${1:-}" = --allow-cold ]; then
	export OP_ALLOW_COLD=1
	shift
fi

# Preserve the selection arguments for both image preparation and execution.
if [ "$what" = orbis ]; then
	[ "$#" -gt 0 ] || { echo "check: orbis requires --only <group|image|record>" >&2; exit 2; }
	python3 -c 'import sys; a=sys.argv[1:]; sys.exit(0 if len(a)%2==0 and all(a[i]=="--only" and a[i+1] for i in range(0,len(a),2)) else 2)' "$@" || exit 2
elif [ "$#" -ne 0 ]; then
	echo "check: --only is for the partial orbis mode; all is mandatory before every merge" >&2
	exit 2
fi

MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
export MAKEOBJDIRPREFIX FREEBSD_SRC
. "$REPO/tools/pins"
mkdir -p "$MAKEOBJDIRPREFIX"

LOCK=$MAKEOBJDIRPREFIX/image.lock
child=""
# The start time of a process, the same in every locale (LC_ALL=C fixes the date format).
lstart() {
	LC_ALL=C ps -o lstart= -p "$1" 2>/dev/null | sed 's/^ *//; s/ *$//'
}
me="$$ $(lstart $$)"
forking=0
pending=""

# Release the lock if it is ours. No "taken" flag: a signal between the ln and setting such a
# flag left the lock behind (MEASURED, research note); the target (pid and start time) says
# whose it is.
unlock() {
	if [ "$(readlink "$LOCK" 2>/dev/null)" = "$me" ]; then
		[ -e "$LOCK.step" ] && unlink "$LOCK.step"
		unlink "$LOCK"
	fi
	return 0
}
# A signal ends the running step's process group, then the check (the EXIT trap releases the
# lock). The traps are set before the lock is taken, so a signal in between cannot leave it.
# end_group <pgid>: TERM to the group, KILL after 5 s if any member is left.
end_group() {
	kill -TERM -- "-$1" 2>/dev/null || return 0
	_g=0
	while kill -0 -- "-$1" 2>/dev/null && [ $_g -lt 50 ]; do
		sleep 0.1
		_g=$((_g + 1))
	done
	kill -KILL -- "-$1" 2>/dev/null
	return 0
}
stop() {
	# Further signals are ignored here: a second Ctrl-C during the grace must not leave the step
	# running and the lock taken (MEASURED, research note).
	trap '' HUP INT TERM
	if [ -n "$child" ]; then
		kill -TERM -- "-$child" 2>/dev/null
		# KILL after the grace, from a timer in its own group; waiting the step reaps the
		# leader (a zombie leader keeps kill -0 on the group true).
		( sleep 5; kill -KILL -- "-$child" ) </dev/null >/dev/null 2>&1 &
		_timer=$!
		wait "$child" 2>/dev/null
		kill -KILL -- "-$child" 2>/dev/null
		kill -KILL -- "-$_timer" 2>/dev/null
		wait "$_timer" 2>/dev/null
	fi
	echo "check: $1, stopped" >&2
	exit "$2"
}
on_signal() {
	# Between the fork and child=$!: hold the signal until the step's pid is known.
	if [ $forking = 1 ] && [ -z "$child" ]; then
		pending="$1 $2"
		return
	fi
	stop "$1" "$2"
}
trap unlock EXIT
trap 'on_signal HUP 129' HUP
trap 'on_signal INT 130' INT
trap 'on_signal TERM 143' TERM

# owner_alive <lock target>: whether "<pid> <start time>" is a live process with that start.
owner_alive() {
	_pid=${1%% *}
	_start=${1#* }
	[ -n "$_pid" ] && kill -0 "$_pid" 2>/dev/null &&
	    [ "$(lstart "$_pid")" = "$_start" ]
}

take_lock() {
	for _try in 1 2; do
		ln -s "$me" "$LOCK" 2>/dev/null && return 0
		# The owner may have released it between ln and readlink: try once more.
		_owner=$(readlink "$LOCK" 2>/dev/null) || continue
		if owner_alive "$_owner"; then
			echo "check: $MAKEOBJDIRPREFIX/image is in use by check pid ${_owner%% *}" \
			    "(started ${_owner#* }; $LOCK)" >&2
		else
			echo "check: stale lock $LOCK ($_owner is gone); remove it by hand if no VM" \
			    "run uses $MAKEOBJDIRPREFIX/image" >&2
			if [ -r "$LOCK.step" ]; then
				_pg=$(cat "$LOCK.step")
				# The number may be reused: show who is in the group, a person decides.
				if kill -0 -- "-$_pg" 2>/dev/null; then
					echo "check: its last step's process group $_pg still exists:" >&2
					LC_ALL=C ps -o pid,lstart,command \
					    -p "$(pgrep -g "$_pg" | paste -sd, -)" >&2
					echo "check: if these are the step's, kill -TERM -- -$_pg; then remove" \
					    "$LOCK and $LOCK.step" >&2
				else
					echo "check: its last step's process group $_pg is gone; remove only" \
					    "$LOCK and $LOCK.step" >&2
				fi
			fi
		fi
		return 1
	done
	echo "check: could not take $LOCK" >&2
	return 1
}

take_lock || exit 3
if [ "$what" != kernel ]; then
	if pgrep -f "qemu-system.*$MAKEOBJDIRPREFIX/image" >/dev/null 2>&1; then
		echo "check: a QEMU process uses $MAKEOBJDIRPREFIX/image:" >&2
		pgrep -fl "qemu-system.*$MAKEOBJDIRPREFIX/image" >&2
		exit 3
	fi
fi

LOGS=${OP_CHECK_LOGS:-$MAKEOBJDIRPREFIX/check/$(date '+%Y%m%d-%H%M%S')}
mkdir -p "$LOGS"
printf 'step\tstart_epoch\tduration_s\tresult\n' > "$LOGS/timings.tsv"
SUMMARY=""
failed=0
t_all=$(date +%s)

# run <name> <command...>: one step in the background (so a signal reaches it), its log in
# $LOGS/<name>.log; later steps are skipped after a failure.
run() {
	name=$1; shift
	if [ $failed = 1 ]; then
		SUMMARY="$SUMMARY
SKIP  $name"
		return
	fi
	t0=$(date +%s)
	printf '==> %-12s ' "$name"
	forking=1
	"$@" < /dev/null > "$LOGS/$name.log" 2>&1 &
	child=$!
	echo "$child" > "$LOCK.step"
	forking=0
	# shellcheck disable=SC2086
	[ -n "$pending" ] && stop $pending
	if wait "$child"; then step_rc=0; else step_rc=$?; fi
	# run.py returns 5 for a partial pass, and for a full pass with SKIPPED checks (counted
	# below); a full run's 5 without a SKIP line is a failure.
	if [ "$step_rc" = 0 ] || { [ "$step_rc" = 5 ] && [ "$name" = orbis ] &&
	    { [ "$what" = orbis ] || grep -q '^SKIP  ' "$LOGS/orbis.log"; }; }; then
		res=PASS
	else
		res=FAIL; failed=1
	fi
	# A step must not leave processes in its group (a QEMU, a server): the step fails and the
	# group is ended (TERM, KILL after the grace). The leader is reaped by now, so the group
	# exists only if other members do.
	if kill -0 -- "-$child" 2>/dev/null; then
		echo "check: step $name left processes in group $child:" >> "$LOGS/$name.log"
		LC_ALL=C ps -o pid,lstart,command -p "$(pgrep -g "$child" | paste -sd, -)" \
		    >> "$LOGS/$name.log" 2>&1
		res="FAIL (left processes in group $child)"; failed=1
		end_group "$child"
	fi
	unlink "$LOCK.step"
	child=""
	dt=$(( $(date +%s) - t0 ))
	echo "$res ${dt} s"
	printf '%s\t%s\t%s\t%s\n' "$name" "$t0" "$dt" "$res" >> "$LOGS/timings.tsv"
	SUMMARY="$SUMMARY
$res  $name  ${dt} s  $LOGS/$name.log"
}

# The pins: FreeBSD commit and tree (as build.sh checks them), and the QEMU that boots the
# image: its version must be the pinned one.
pins() {
	freebsd_prepare "$FREEBSD_SRC" "$REPO/tools/build/patches" || return 1
	echo "FreeBSD $FREEBSD_BRANCH $FREEBSD_COMMIT + $FREEBSD_PATCHES"
	[ "$what" != kernel ] || return 0
	q=$(command -v "${QEMU:-qemu-system-x86_64}") || { echo "no QEMU in PATH"; return 1; }
	line=$("$q" --version | head -1)
	v=$(echo "$line" | sed -n 's/^QEMU emulator version \([0-9][0-9.]*\).*/\1/p')
	echo "QEMU $q: $line"
	wanted=$(qemu_tag)
	if [ "$v" != "${wanted#v}" ]; then
		pin_fail "QEMU $q is version '${v:-?}' (\"$line\"), tools/pins wants ${wanted#v}" ||
		    return 1
	fi
}

run pins pins
if [ "$what" != kernel ]; then
	# Refuse an unexpected cold world before contracts/payload preparation.
	run world-preflight "$REPO/tools/build/build.sh" preflight
	if [ $failed = 1 ] && [ -f "$LOGS/world-preflight.log" ]; then
		cat "$LOGS/world-preflight.log" >&2
	fi
fi
# ADR-016 decision 1: no Sony key material or key-bearing package step in tracked code
# (tools/no_sony_keys.py; its test also scans the checkout).
run keys python3 "$REPO/tools/test_no_sony_keys.py"
# The contracts against orbdata and orbsdk at their locks, FreeBSD at the pin and the generated
# files (tools/contracts, op-5xv.1, op-5xv.3). No orbdata or orbsdk checkout, a missing lock
# commit or no Lua 5.4 for
# tools/build/sysent.sh is a failure of the step, not a skip.
run contracts python3 "$REPO/tools/contracts/contracts.py" check
if [ "$what" != kernel ]; then
	run build "$REPO/tools/build/build.sh" all
	# Prepare payloads and their command plan BEFORE the sole image build. Smoke and Orbis
	# now boot exactly that image; build and install use this same checkout/obj path.
	run mkimage python3 "$REPO/tests/orbis/run.py" --prepare-only --out "$LOGS/orbis" "$@"
	if [ "$what" = all ]; then
		run smoke python3 "$REPO/tools/qemu/smoke.py" --log "$LOGS/smoke-console.log"
	fi
	run orbis python3 "$REPO/tests/orbis/run.py" --no-build --no-image --out "$LOGS/orbis" "$@"
else
	run build "$REPO/tools/build/build.sh" kernel
fi

if [ $failed = 1 ]; then
	verdict=FAIL; rc=1
elif [ "${OP_PIN_OVERRIDE:-0}" = 1 ]; then
	verdict="UNPINNED (every step passed, but OP_PIN_OVERRIDE=1)"; rc=4
else
	verdict=PASS; rc=0
fi
# Checks without their inputs (the title check without OP_PS4_FW, chapter 12): they do not fail
# the gate, but they never count as passed: the status is 5 like a partial run, and the verdict
# and the summary name them.
skipped=$(grep -c '^SKIP  ' "$LOGS/orbis.log" 2>/dev/null)
if [ $rc = 0 ] && { [ "$what" != all ] || [ "${skipped:-0}" != 0 ]; }; then
	rc=5
fi
[ "${skipped:-0}" = 0 ] || verdict="$verdict, $skipped orbis check(s) SKIPPED (not a full pass)"
echo
[ "$what" = all ] || verdict="PARTIAL $verdict (full gate required before every merge)"
echo "check ($what): $verdict in $(( $(date +%s) - t_all )) s"
echo "$SUMMARY" | sed '/^$/d'
if [ "$what" != kernel ] && [ $failed = 0 ]; then
	echo "orbis checks passed: $(grep -c '^PASS' "$LOGS/orbis.log" 2>/dev/null || echo 0)"
fi
[ "${skipped:-0}" = 0 ] || grep '^SKIP  ' "$LOGS/orbis.log"
exit $rc
