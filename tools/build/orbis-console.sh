#!/bin/sh
# rc.d/jail owns two nmdm pairs and base cat drains. No input is supplied.
set -eu
action=$1 jail=$2 root=$3
prefix=nmdm-orbis-$jail
dev=$root/dev
log=${4:-/var/log/orbis-$jail}
nodes='console deci_stdin deci_stdout deci_stderr'

remove_links() {
	for node in $nodes; do
		case $node in console) target=$prefix-consoleA ;; *) target=$prefix-deciA ;; esac
		if [ "$(readlink "$dev/$node" 2>/dev/null)" = "$target" ]; then
			rm -f "$dev/$node"
		fi
	done
}
pairs_present() {
	# Enumerate host /dev: the jail hides B, and stat/lookup of a missing
	# nmdm name would clone it. A and B can disappear separately on teardown.
	ls -1 /dev | grep -F -x -q -e "$prefix-consoleA" -e "$prefix-consoleB" \
	    -e "$prefix-deciA" -e "$prefix-deciB"
}
startup_cleanup() {
	remove_links || :
	if [ -n "$drains$bootstrap" ]; then
		jexec "$jail" /bin/kill -KILL $drains $bootstrap 2>/dev/null || :
	fi
	rm -f "$log-console.ready" "$log-deci.ready"
}

case $action in
start)
	# jail_remove/destroy_dev_sched are asynchronous. Normal restart must
	# allow the old jail's last references and device destruction to finish.
	i=0
	while pairs_present; do
		if [ "$i" -ge 100 ]; then echo 'stale jail terminals' >&2; exit 1; fi
		sleep 0.1; i=$((i + 1))
	done
	for node in $nodes; do
		if [ -e "$dev/$node" ] || [ -L "$dev/$node" ]; then exit 1; fi
	done
	kldload -n nmdm
	umask 077
	drains= bootstrap=
	trap startup_cleanup EXIT
	trap 'exit 1' HUP INT TERM
	for kind in console deci; do
		pair=$prefix-$kind
		ready=$log-$kind.ready
		rm -f "$ready"
		: > "$log-$kind.log"
		# Clone with jail credentials. B stays hidden by the ruleset; the
		# failed lookup still creates both nodes. Unhide B only for setup.
		timeout -k 2 5 jexec "$jail" test -c "/dev/${pair}B" || :
		# Observe creation in host /dev; hidden B is absent from jail readdir.
		ls -1 /dev | grep -F -x -q "${pair}B"
		devfs -m "$dev" rule apply path "${pair}B" unhide
		# B asserts carrier before waiting for A. This temporary opener
		# releases A's first open; the permanent drain then holds BOTH ends.
		# Later console ctty revocation invalidates its retained A fd too;
		# reopening console then resets termios. The deci pair is unaffected.
		jexec "$jail" /bin/sh -c 'exec 4<> "/dev/$1"B; exec /bin/sleep 30' sh "$pair" \
		    > /dev/null 2>&1 < /dev/null &
		bootstrap=$!
		jexec "$jail" /bin/sh -c '
			exec 3<> "/dev/$1"A
			exec 4<> "/dev/$1"B
			stty -f "/dev/$1"A raw -echo clocal || exit 1
			stty -f "/dev/$1"B raw -echo clocal || exit 1
			# Keep draining during stop.timeout SIGTERM to the clients.
			# Jail removal SIGKILLs it; poststop waits before managed unmounts.
			trap "" TERM
			: > "$2"
			# Read the retained fd; cat needs no further open of B.
			exec /bin/cat -u <&4
		' sh "$pair" "$ready" > "$log-$kind.log" 2>&1 < /dev/null &
		drain=$!; drains="$drains $drain"
		i=0
		until [ -f "$ready" ]; do
			kill -0 "$drain"
			test "$i" -lt 50
			sleep 0.1; i=$((i + 1))
		done
		# A and B are retained at setup, so bootstrap exit is not a last close.
		# Never signal a potentially recycled host pid.
		jexec "$jail" /bin/kill -KILL "$bootstrap" 2>/dev/null || :
		wait "$bootstrap" 2>/dev/null || :
		bootstrap=
		devfs -m "$dev" rule apply path "${pair}B" hide
		rm -f "$ready"
		kill -0 "$drain"
	done
	for node in $nodes; do
		case $node in console) target=$prefix-consoleA ;; *) target=$prefix-deciA ;; esac
		ln -s "$target" "$dev/$node"
	done
	trap - EXIT HUP INT TERM
	;;
stop)
	# Leave both drains running through client shutdown. Jail removal kills
	# them asynchronously; release waits before jail(8) unmounts the filesystems.
	remove_links
	;;
release)
	# jail.c:stopcommands runs poststop AFTER jail_remove, BEFORE unmounts.
	# Kill delivery, device destruction and prison references drain asynchronously.
	# TCP TIME_WAIT holds the prison via inp_cred for 2*MSL (milliseconds).
	# Round up to seconds, add 15s for teardown, and poll once per second.
	msl=$(sysctl -n net.inet.tcp.msl 2>/dev/null) || msl=30000
	case $msl in ''|*[!0-9]*) msl=30000 ;; esac
	limit=$(( (2 * msl + 999) / 1000 + 15 ))
	i=0
	while :; do
		# Readdir populates devfs and purges dead cdev entries/credentials.
		# Ignore refresh failure: jail -C may run this after devfs is unmounted.
		# Discard the listing; pair-name detection still uses host /dev only.
		ls -1 "$dev" > /dev/null 2>&1 || :
		present=0
		if pairs_present; then present=1; fi
		if ! jls -d -j "$jail" jid > /dev/null 2>&1 && [ "$present" -eq 0 ]; then
			break
		fi
		if [ "$i" -ge "$limit" ]; then echo 'jail terminal release timed out' >&2; exit 1; fi
		sleep 1; i=$((i + 1))
	done
	;;
*) exit 2 ;;
esac
