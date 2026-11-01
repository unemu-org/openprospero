#!/bin/sh
# Run inside the disposable guest, from prison0. No elevated Sony process.
set -eu
image=/jails/sony/user/.s29-mkfs-image
test ! -e "$image"
work=$(mktemp -d /tmp/orbis-mkfs.XXXXXX)
unit=
mounted=0
cleanup() {
    status=$?
    trap - EXIT HUP INT TERM
    if [ "$mounted" = 1 ]; then
        umount "$work/mnt" || exit 1
    fi
    if [ -n "$unit" ]; then
        mdconfig -d -u "$unit" || exit 1
    fi
    rm -f "$image"
    rm -rf "$work"
    exit "$status"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
timeout -k 2 60 jexec sony /root/orbis/mkfs
fsck_ffs -n "$image"
unit=$(mdconfig -a -t vnode -f "$image")
mkdir "$work/mnt"
mount -t ufs -o rw "/dev/$unit" "$work/mnt"
mounted=1
test "$(stat -f '%u:%Lp' "$work/mnt")" = '0:755'
test "$(ls -A "$work/mnt" | wc -l | tr -d ' ')" = 0
printf 'S29.4 UFS2 roundtrip\n' > "$work/mnt/roundtrip"
test "$(cat "$work/mnt/roundtrip")" = 'S29.4 UFS2 roundtrip'
sync
umount "$work/mnt"
mounted=0
mdconfig -d -u "$unit"
unit=
fsck_ffs -n "$image"
echo 'mkfs: fsck, read-write mount, file roundtrip and second fsck PASS'
