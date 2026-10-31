#!/bin/sh
# Disposable VM only: fresh UFS fixture, never an existing retail provider.
# exercise uses a private jail root and removes its filesystem afterward.
# library leaves fresh storage in sony for the final original-library check.
set -eu
mode=${1:-exercise}
name=regmgr-persist-fixture
label=/dev/label/da0x9.crypt
work=
disk=
mounted=0
jail_created=0
case "$mode" in
exercise)
    work=$(mktemp -d /tmp/orbis-regmgr.XXXXXX)
    root=$work/root
    mkdir -p "$root"
    cp -f /root/orbis/regmgr "$root/regmgr"
    ;;
library) root=/jails/sony ;;
*) exit 2 ;;
esac
cleanup() {
    if [ "$jail_created" = 1 ]; then jail -r "$name"; jail_created=0; fi
    if [ "$mounted" = 1 ]; then
        i=0
        until umount "$root/system_data"; do
            i=$((i+1)); [ "$i" -lt 30 ] || return 1
            sleep 1
        done
    fi
    [ -z "$disk" ] || mdconfig -d -u "$disk"
    [ -z "$work" ] || rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
# Refuse an existing provider/mount, including a live Sony session.
[ ! -e "$label" ]
! mount -p | awk -v p="$root/system_data" '$2 == p { found=1 } END { exit !found }'
mkdir -p "$root/system_data"
new_jail() {
    jail -c name="$name" path="$root" persist children.max=16
    jail_created=1
}
restart_jail() {
    jail -r "$name"
    jail_created=0
    new_jail
}
if [ "$mode" = exercise ]; then
    ! jls -j "$name" >/dev/null 2>&1
    new_jail
    jexec "$name" /regmgr not-ready
fi
disk=$(mdconfig -a -t swap -s 32m)
# newfs -L rejects '.'; production names the provider through geom_label too.
kldload -n geom_label
glabel label da0x9.crypt "/dev/$disk"
newfs -U "$label" >/dev/null
mount -t ufs "$label" "$root/system_data"
mounted=1
if [ "$mode" = library ]; then
    # Last Sony client of the gate: module unload releases its domain; the VM
    # owns this swap-backed provider until shutdown. No lifecycle test follows.
    trap - EXIT HUP INT TERM
    exit 0
fi
jexec "$name" /regmgr seed
restart_jail
jexec "$name" /regmgr verify
# Seed has 87 writes: slot 0 contains the complete newest snapshot.
printf 'broken peer\n' > "$root/system_data/settings/openprospero-regmgr.1"
restart_jail
jexec "$name" /regmgr verify
printf 'broken newest\n' > "$root/system_data/settings/openprospero-regmgr.0"
restart_jail
jexec "$name" /regmgr error
jail -r "$name"
jail_created=0
# These files are exclusively this fixture's fresh provider.
rm -f "$root/system_data/settings/openprospero-regmgr.0" \
    "$root/system_data/settings/openprospero-regmgr.1" \
    "$root/system_data/settings/openprospero-regmgr.tmp"
new_jail
jexec "$name" /regmgr
jail -r "$name"
jail_created=0
cleanup
trap - EXIT HUP INT TERM
echo 'registry VFS persistence, domain reload, recovery and corrupt-store rejection PASS'
