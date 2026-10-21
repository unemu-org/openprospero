#!/bin/sh
# op-5xv.4: a FreeBSD process and an Orbis process at the same time, each in its own ABI
# (docs/research/m1-parallel-abi.md). Run in the guest from /root/orbis by tests/orbis/run.py,
# with orbis.ko loaded.
#
# parallel_orbis (a Sony image) and parallel_native (a FreeBSD ELF) run side by side, each
# with a FIFO in and a FIFO out. In each of 3 rounds, and once more at the end, both print
# "round <k> blocked" and then wait for a token: parallel_orbis inside kevent (it has no
# read), parallel_native inside read. The driver then polls ps until it sees both inside
# those syscalls at once, prints that snapshot, and only then sends the tokens. Every step
# waits for an event (a FIFO open, a line, a token); the poll's cap only stops a hang, and
# when it is reached the driver prints the snapshot and fails.
#
# At the end: SIGTERM to parallel_orbis while it waits in kevent (a FreeBSD parent, an Orbis
# child: P4a, P6a), EOF to parallel_native, both exit statuses, and the sce_dynlib malloc
# count before the start and after both are gone (p_emuldata freed: P5).
#
# Every wait is bounded: each line by LINE_CAP (read -t), each ps poll by POLL_CAP, and the whole
# run by a DEADLINE watchdog (SIGALRM), which also covers the FIFO opens and the final waits.
# Any failure, a child closing its FIFO early (SIGPIPE) and SIGINT/SIGTERM included, prints
# "parallel: FAIL <reason>" and a ps snapshot, kills both children, removes the FIFOs and
# exits 1.
#
# run.py sets PARALLEL_JAIL (the Sony jail). Knobs to show the loud failure, set by hand only
# (run.py sets neither):
# PARALLEL_STALL=<k> makes parallel_orbis skip its "round <k> blocked" line;
# PARALLEL_NATIVE_IGNORE_EOF=1 makes parallel_native sleep instead of exiting on EOF.
#
# Output lines: "orbis: …" and "native: …" from the two programs, "parallel: …" from here.
set -u

ROUNDS=3
POLL_CAP=200		# polls of 0.05 s: a 10 s safety cap, not a timing assumption
LINE_CAP=10		# seconds to wait for one line from a child
DEADLINE=60		# seconds for the whole run
WANT_ORBIS_WCHAN=kqread
WANT_NATIVE_WCHAN=piperd

D=/tmp/parallel.$$
rm -rf "$D"
mkdir "$D" || exit 1
mkfifo "$D/o_in" "$D/o_out" "$D/n_in" "$D/n_out" || exit 1

inuse() {
	vmstat -m | awk '$1 == "sce_dynlib" { print $2; found = 1 } END { if (!found) print 0 }'
}

opid= npid= wdog= status=running

cleanup() {
	[ -n "$wdog" ] && pkill -KILL -P "$wdog" 2>/dev/null
	for p in $opid $npid $wdog; do
		kill -KILL "$p" 2>/dev/null
	done
	rm -rf "$D"
}

fail() {
	trap - EXIT PIPE INT TERM ALRM
	echo "parallel: FAIL $*"
	ps -ax -o pid,ppid,emul,stat,wchan,comm | egrep 'PID|parallel_' | sed 's/^/parallel: ps /'
	cleanup
	exit 1
}

trap 'fail "SIGPIPE: a child closed its FIFO before the driver wrote to it"' PIPE
trap 'fail "interrupted"' INT TERM
trap 'fail "the ${DEADLINE} s deadline for the whole run passed"' ALRM
trap '[ "$status" = done ] || fail "the driver stopped early"' EXIT
start=$(date +%s)
# The watchdog holds none of the driver's descriptors, and cleanup kills its sleep too, so
# nothing of it outlives the driver or keeps a pipe of the caller open.
( exec </dev/null >/dev/null 2>&1; sleep "$DEADLINE" && kill -ALRM $$ ) &
wdog=$!

# A read -t that returned 128+n: the line cap, or the whole-run deadline if that has passed
# (both end the read the same way; the clock tells them apart).
timed_out() {
	if [ $(( $(date +%s) - start )) -ge "$DEADLINE" ]; then
		fail "the ${DEADLINE} s deadline for the whole run passed, waiting for $1"
	fi
	fail "no line for ${LINE_CAP} s, waiting for $1"
}

# Read lines from fd $1, echo them, until the line $2; at most LINE_CAP s per line.
until_line() {
	while :; do
		IFS= read -t "$LINE_CAP" -r line <&"$1"
		rc=$?
		[ $rc -gt 128 ] && timed_out "'$2' on fd $1"
		[ $rc -ne 0 ] && fail "fd $1 closed before '$2'"
		echo "$line"
		[ "$line" = "$2" ] && return 0
	done
}

# Both inside their waiting syscall, seen in one ps snapshot.
both_blocked() {
	n=0
	while [ $n -lt $POLL_CAP ]; do
		snap=$(ps -o pid= -o wchan= -p "$opid,$npid")
		ow=$(echo "$snap" | awk -v p="$opid" '$1 == p { print $2 }')
		nw=$(echo "$snap" | awk -v p="$npid" '$1 == p { print $2 }')
		if [ "$ow" = "$WANT_ORBIS_WCHAN" ] && [ "$nw" = "$WANT_NATIVE_WCHAN" ]; then
			ps -o pid,emul,stat,wchan,comm -p "$opid,$npid" | sed "s/^/parallel: round $1 ps /"
			echo "parallel: round $1: Orbis ELF64 pid $opid in $ow and FreeBSD ELF64 pid $npid in $nw at once"
			return 0
		fi
		n=$((n + 1))
		sleep 0.05
	done
	fail "round $1: not both blocked after $POLL_CAP polls (orbis '$ow', native '$nw')"
}

before=$(inuse)
# PARALLEL_JAIL=<jail>: start the Sony image in that jail (op-gf6.24: the kernel refuses a Sony
# exec in prison0); jexec execs it, so $! is its pid. parallel_native stays where the driver runs.
if [ -n "${PARALLEL_JAIL:-}" ]; then
	set -- jexec -d "$PWD" "$PARALLEL_JAIL"
else
	set --
fi
"$@" ./parallel_orbis ${PARALLEL_STALL:+--stall "$PARALLEL_STALL"} <"$D/o_in" >"$D/o_out" &
opid=$!
./parallel_native ${PARALLEL_NATIVE_IGNORE_EOF:+--ignore-eof} <"$D/n_in" >"$D/n_out" &
npid=$!
# Each open pairs with the child's (the child opens its input, then its output).
exec 3>"$D/o_in" 4>"$D/n_in" 5<"$D/o_out" 6<"$D/n_out"

echo "parallel: pids orbis $opid native $npid"

k=1
while [ $k -le $((ROUNDS + 1)) ]; do
	until_line 5 "orbis: round $k blocked"
	until_line 6 "native: round $k blocked"
	both_blocked $k
	if [ "$k" -eq 1 ]; then
		# FIFO opens happen in the child shell before jexec/exec. Only the child output
		# and blocked syscalls prove both execs have completed. Keep them blocked while
		# sampling the personalities, before giving either process its first token.
		emuls=$(ps -o emul= -p "$opid"; ps -o emul= -p "$npid")
		echo "parallel: emul of orbis/native: $(echo $emuls)"
	fi
	if [ $k -le $ROUNDS ]; then
		echo t >&3
		echo t >&4
	fi
	k=$((k + 1))
done
echo "parallel: both ABIs blocked at once in all $((ROUNDS + 1)) rounds"

during=$(inuse)
kill -TERM "$opid"
wait "$opid"
ost=$?
exec 4>&-
# Drain parallel_native's output until it closes it (EOF on its input ends it). A bounded
# builtin read, not cat: sh runs the ALRM trap only between commands, never while an external
# command such as cat blocks in the foreground.
while :; do
	IFS= read -t "$LINE_CAP" -r line <&6
	rc=$?
	[ $rc -gt 128 ] && timed_out "native to close its output after EOF on its input"
	[ $rc -ne 0 ] && break
	echo "$line"
done
wait "$npid"
nst=$?
exec 3>&- 5<&- 6<&-
after=$(inuse)
echo "parallel: orbis status $ost (143 is SIGTERM), native status $nst"
echo "parallel: sce_dynlib in use: before $before, while running $during, after $after"
opid= npid=
[ "$ost" -eq 143 ] || fail "orbis status $ost, not 143 (SIGTERM)"
[ "$nst" -eq 0 ] || fail "native status $nst, not 0"
[ "$after" -eq "$before" ] || fail "sce_dynlib in use $after after the run, $before before"
status=done
cleanup
echo "parallel: done"
