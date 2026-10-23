#!/bin/sh
# Host-side lifecycle for sony, also rc.d/jail's jail_program. Never force umount.
set -eu
root=/jails/sony
lock=/var/run/orbis-jail.lock

work=$(mktemp -d /tmp/orbis-jail.XXXXXX)
monitor=
finish() {
	if [ -n "$monitor" ]; then
		kill -TERM "$monitor" 2>/dev/null || :
		wait "$monitor" 2>/dev/null || :
	fi
	rm -rf "$work"
}
trap finish EXIT
trap 'exit 1' HUP INT TERM
snapshot() {
	mount -p > "$work/mounts"
	# Unexpected fixture submounts must be cleaned up by their owner.
	awk -v root="$root" '$2 ~ ("^" root "/") && $2 != root "/dev" { bad=1 }
	    $2 == root && $3 != "nullfs" { bad=1 }
	    $2 == root "/dev" && $3 != "devfs" { bad=1 }
	    END { exit bad }' "$work/mounts"
}
mounted() {
	awk -v path="$1" '$2 == path { found=1 } END { exit !found }' "$work/mounts"
}

# Internal workers run only below the locked, supervising invocation.
case ${1:-} in
_prepare|_release) action=$1; shift ;;
*)
	# FD mode keeps the lock in this shell, including while timeout reaps workers.
	# A fixed inode avoids unlink/recreate races; contention fails immediately.
	exec 9> "$lock"
	lockf -t 0 9
	bounded() {
		local seconds status
		# No -f here: cleanup must terminate AND reap all descendants.
		seconds=$1; shift
		timeout -k 2 "$seconds" "$@" &
		monitor=$!
		status=0
		wait "$monitor" || status=$?
		monitor=
		return "$status"
	}
	prepare() {
		if ! bounded 15 /bin/sh "$0" _prepare "$work/owns-mounts"; then
			# Only unwind mounts this attempt owns, never stale mounts rejected
			# during validation. The worker marks ownership before mounting.
			if [ -f "$work/owns-mounts" ]; then
				bounded 90 /bin/sh "$0" _release || :
			fi
			return 1
		fi
	}
	release() {
		bounded 90 /bin/sh "$0" _release || return 1
		# Reaping is finished before the lock can be dropped.
		bounded 15 /bin/sh /etc/orbis-console release sony "$root"
	}
	case ${1:-} in
	prepare) prepare; exit ;;
	release) bounded 90 /bin/sh "$0" _release; exit ;;
	esac
	# The image has one named jail. Accept rc.d's ordinary create/remove flags,
	# and preserve their arguments verbatim for jail(8).
	operation=
	while getopts 'cf:ip:qrv' option; do
		case $option in
		c|r) test -z "$operation"; operation=$option ;;
		f|i|p|q|v) ;;
		*) exit 2 ;;
		esac
	done
	test -n "$operation"
	# Reject other jail names and parameter overrides before touching mounts.
	shifted_count=$((OPTIND - 1))
	# Inspect positional arguments in a subshell; retain "$@" for jail(8).
	( shift "$shifted_count"; test "$#" -eq 0 || { test "$#" -eq 1 && test "$1" = sony; } )
	if [ "$operation" = c ]; then
		if jls -d -j sony jid > /dev/null 2>&1; then
			echo 'sony already exists (possibly dying)' >&2; exit 1
		fi
		prepare
	fi
	status=0
	jail "$@" || status=$?
	if [ "$operation" = r ] || [ "$status" -ne 0 ]; then
		# jail(8) has completed rollback. Never unmount a still-live jail.
		if jls -j sony jid > /dev/null 2>&1; then
			echo 'sony still running; refusing mount cleanup' >&2; exit 1
		fi
		release || exit 1
	fi
	exit "$status"
	;;
esac

case $action in
_prepare)
	snapshot
	if mounted "$root" || mounted "$root/dev"; then
		echo 'sony mounts survived previous stop' >&2; exit 1
	fi
	: > "$1"
	mount -t nullfs -o rw / "$root"
	mount -t devfs -o ruleset=100 . "$root/dev"
	;;
_release)
	# prison_deref delists BEFORE vnet_destroy and vrele(pr_root). Drop devfs
	# credentials first, then retry the root. The parent supplies the elapsed
	# 90s deadline and TERM/KILL/reap; iteration count is not a clock.
	trap 'echo "sony unmount timed out" >&2
	    cat "$work/error" "$work/mounts" >&2 2>/dev/null || :; exit 1' TERM
	: > "$work/error"
	while :; do
		snapshot
		if mounted "$root/dev"; then
			ls -1 "$root/dev" > /dev/null 2>&1 || :
			umount "$root/dev" > "$work/error" 2>&1 || :
		fi
		snapshot
		if ! mounted "$root/dev" && mounted "$root"; then
			umount "$root" > "$work/error" 2>&1 || :
		fi
		snapshot
		if ! mounted "$root" && ! mounted "$root/dev"; then break; fi
		sleep 1
	done
	;;
esac
