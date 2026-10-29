#!/bin/sh
# Run in prison0 in the disposable test VM. Never configure a host interface.
set -eu
work=$(mktemp -d /tmp/orbis-vnet.XXXXXX)
listener=
cleanup() {
	if [ -n "$listener" ]; then
		kill "$listener" 2>/dev/null || :
		wait "$listener" 2>/dev/null || :
	fi
	rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
ifconfig -a > "$work/host-before"
netstat -rn -f inet > "$work/routes4-before"
netstat -rn -f inet6 > "$work/routes6-before"
# A real prison0-only listener, with a positive host control. Keep it alive
# across recreation; check each negative probe's exit status (not a timeout).
nc -l -k 127.0.0.1 49334 > "$work/listener" 2>&1 < /dev/null &
listener=$!
i=0
until nc -z -w 1 127.0.0.1 49334; do
	kill -0 "$listener"
	test "$i" -lt 30
	sleep 0.1; i=$((i + 1))
done

host_isolation() {
	kill -0 "$listener"
	nc -z -w 1 127.0.0.1 49334
	status=0
	timeout -k 2 5 jexec sony nc -z -w 1 127.0.0.1 49334 || status=$?
	test "$status" -eq 1
	kill -0 "$listener"
	nc -z -w 1 127.0.0.1 49334
}

loopback() {
	# Empty/failed enumeration must not count as isolation.
	test "$(jexec sony sysctl -n security.jail.vnet)" = 1
	case "$(jexec sony ifconfig -l)" in
	lo0) ;;
	'lo0 eth0'|'eth0 lo0')
		# S27: an Orbis call may have created the cable-less ifnet.
		jexec sony ifconfig eth0 > "$work/eth0"
		grep -Eq 'status: no carrier' "$work/eth0"
		;;
	*) return 1 ;;
	esac
	jexec sony ifconfig lo0 > "$work/lo0"
	cat "$work/lo0"
	grep -Eq 'flags=.*<UP[,>]' "$work/lo0"
	grep -Eq 'inet 127\.0\.0\.1 netmask 0xff000000' "$work/lo0"
	grep -Eq 'inet6 ::1 prefixlen 128' "$work/lo0"
}
probes() {
	# Both images must finish successfully. No host-to-jail TCP is required:
	# the existing net_init/freebsd_sockets fixtures keep both endpoints jailed.
	for personality in native orbis; do
		case $personality in native) image=vnet_native ;; orbis) image=vnet ;; esac
		label="vnet-$1-$personality"
		echo "$label-begin"
		status=0
		timeout -k 2 15 jexec sony "/root/orbis/$image" || status=$?
		echo "$label-rc=$status"
		echo "$label-end"
		test "$status" -eq 0
	done
}
loopback
host_isolation
probes before
loopback
# rc.d/jail hides stop errors once the name disappears; invoke its wrapper directly.
timeout -k 2 120 /etc/orbis-jail -r sony
if jls -d -j sony jid; then echo 'FAIL VNET jail survived stop'; exit 1; fi
mount -p > "$work/mounts"
awk '$2 == "/jails/sony" || $2 ~ /^\/jails\/sony\// { bad=1 }
    END { exit bad }' "$work/mounts"
echo 'vnet: stopped jail has no remaining mounts'
# -f: the wrapper calls jail -c, whose console drains outlive creation.
# Include failed-creation cleanup in this operation's deadline.
timeout -f -k 2 240 /etc/orbis-jail -c sony
loopback
host_isolation
probes after
loopback
ifconfig -a > "$work/host-after"
cmp "$work/host-before" "$work/host-after"
netstat -rn -f inet > "$work/routes4-after"
netstat -rn -f inet6 > "$work/routes6-after"
cmp "$work/routes4-before" "$work/routes4-after"
cmp "$work/routes6-before" "$work/routes6-after"
echo 'vnet: isolated loopback restored; host unchanged'
