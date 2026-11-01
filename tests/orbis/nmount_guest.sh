#!/bin/sh
# Disposable VM only. Original Sony binaries are saved and restored.
set -eu
work=$(mktemp -d /tmp/orbis-nmount.XXXXXX)
cleanup() {
    jail -r nmount-confined 2>/dev/null || :
	# The auxiliary jail has no VNET; allow its root vnode to drain before
	# removing its dedicated nullfs root. Never traverse a surviving mount.
	i=0
	while mount -p | awk -v p="$work/root" '$2 == p { found=1 } END { exit !found }'; do
		umount "$work/root" 2>/dev/null && break
		i=$((i+1)); test "$i" -lt 30 || return 1
		sleep 1
	done
    for name in system/sys/SceSysCore.elf system/vsh/SceShellCore.elf; do
        # An unfinished backup says nothing about the original.
        [ -f "$work/$name.saved" ] || continue
        if [ -f "$work/$name" ]; then cp -p -f "$work/$name" "/$name"; else rm -f "/$name"; fi
    done
    # The host sentinel is a separate fixture, never lifecycle-owned.
    if [ -f "$work/host-mounted" ]; then umount "$work/host"; fi
    rm -rf "$work" /tmp/orbis-nmount-outside
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
for name in system/sys/SceSysCore.elf system/vsh/SceShellCore.elf; do
    mkdir -p "$work/$(dirname "$name")" "/$(dirname "$name")"
    if [ -e "/$name" ]; then cp -p -f "/$name" "$work/$name"; fi
    : > "$work/$name.saved"
done
# Finish both backup decisions before replacing either executable.
name=system/sys/SceSysCore.elf
cp -f /root/orbis/privileged "/$name"
timeout -k 2 15 jexec sony "/$name" system
for name in system/sys/SceSysCore.elf system/vsh/SceShellCore.elf; do
    cp -f /root/orbis/nmount "/$name"
done
# These must come from jail preparation, never from the probe itself.
test -d /jails/sony/data && test -d /jails/sony/user/data
echo 'nmount: lifecycle supplied data source and target'
mkdir -p /system_ex/app/NPXS20001 /mnt/sandbox/NPXS20001_000/app0 \
    /mnt/sandbox/NPXS20001_000/dev \
    /tmp/nmount-target /mnt/sandbox/NPXS20001_000/readonly /tmp/orbis-nmount-outside
printf 'nmount\n' > /data/marker
printf 'nmount\n' > /system_ex/app/NPXS20001/marker
printf 'nmount\n' > /tmp/orbis-nmount-outside/marker
printf 'nmount\n' > /mnt/sandbox/NPXS20001_000/dev/underlay
# These really exist on the host; the sandbox alias must keep them hidden.
test -c /dev/mem && test -c /dev/vtbd0
# The replay must never pass vacuously with a missing or empty payload.
test -r /root/orbis/nmount_views.csv
test "$(grep -c '^nullfs,' /root/orbis/nmount_views.csv)" -eq 43
# Replay every reached type-0 view and the READ continuation. All mountpoints
# are prepared before the first mount, as LNC does on retail.
while IFS=, read -r type source dest mode flags evidence; do
    [ "$type" = nullfs ] || continue
    mkdir -p "$source" "$dest"
    printf 'nmount\n' > "$source/view-marker"
done < /root/orbis/nmount_views.csv
views() {
    # READ continuations are checked independently: some destinations lie
    # inside the later /user or /system_ex view of that very same source.
    for phase in READ MEASURED; do
        while IFS=, read -r type source dest mode flags evidence; do
            [ "$type" = nullfs ] || continue
            case "$evidence" in "$phase"*) ;; *) continue ;; esac
            keep=keep; [ "$phase" != READ ] || keep=remove
            timeout -k 2 15 jexec sony /system/vsh/SceShellCore.elf view "$source" "$dest" "$mode" "$keep" "$flags"
        done < /root/orbis/nmount_views.csv
    done
    # Do not traverse mount -p escaped paths to select cleanup targets.
    mount -p > "$work/views"
    while IFS=, read -r type source dest mode flags evidence; do
        [ "$type" = nullfs ] || continue
        case "$evidence" in MEASURED*) ;; *) continue ;; esac
        awk -v dest="/jails/sony$dest" -v mode="$mode" '
            $2 == dest { if ($3 != "nullfs" || $4 !~ /nosuid/ ||
                (mode == "ro" && $4 !~ /(^|,)ro(,|$)/) ||
                (mode == "rw" && $4 !~ /(^|,)rw(,|$)/)) exit 1; n++ }
            END { if (n != 1) exit 1 }' "$work/views"
    done < /root/orbis/nmount_views.csv
    echo 'nmount: complete LNC type-0 views and options PASS'
}
probes() {
    # sce_unsupported has a shared 10/s budget. Preserve the runner's existing
    # diagnostic checks independently of the growing refusal-test burst.
    sleep 2
    timeout -k 2 15 jexec sony /system/sys/SceSysCore.elf diagnostics
    timeout -k 2 15 jexec sony /root/orbis/nmount title
    timeout -k 2 15 jexec sony /system/sys/SceSysCore.elf syscore
    # The RO fixture is separate from the measured aliases; recreate it for ShellCore.
    umount /jails/sony/mnt/sandbox/NPXS20001_000/readonly
    timeout -k 2 15 jexec sony /system/vsh/SceShellCore.elf devfs
    timeout -k 2 15 jexec sony /system/vsh/SceShellCore.elf shellcore
    jls -j sony -n allow.mount | grep -qw allow.nomount
    status=0
    jexec sony mount -t nullfs /data /tmp/nmount-target || status=$?
    test "$status" -ne 0
    status=0
    jexec sony mount -t devfs devfs /tmp/nmount-target || status=$?
    test "$status" -ne 0
    status=0
    jexec sony umount /user/data || status=$?
    test "$status" -ne 0
    echo 'nmount: native jailed mount and unmount remain refused'
    mount -p > "$work/mounts"
    # Native devfs_statfs reports only MNT_IGNORE, hiding even nosuid.
    awk '$2 == "/jails/sony/user/data" || $2 == "/jails/sony/mnt/sandbox/NPXS20001_000/app0" {
        if ($3 != "nullfs" || $4 !~ /nosuid/) exit 1; n++ }
        $2 == "/jails/sony/mnt/sandbox/NPXS20001_000/dev" {
        if ($3 != "devfs") exit 1; n++ }
        END { if (n != 3) exit 1 }' "$work/mounts"
}
probes
# Format while admitted as ShellCore; inspect and patch only from prison0,
# before any LVD attachment. fs_clean's byte offset is checked against the
# pinned struct fs in test_mkfs.py's production-formatter host harness.
timeout -k 2 60 jexec sony /system/vsh/SceShellCore.elf pfs-prepare
fsck_ffs -n /jails/sony/user/.s29-nmount-image
dd if=/dev/zero of=/jails/sony/user/.s29-nmount-image bs=1 seek=$((65536 + 209)) count=1 conv=notrunc
check_clean=$(od -An -tu1 -j $((65536 + 209)) -N 1 /jails/sony/user/.s29-nmount-image)
test "$check_clean" -eq 0
timeout -k 2 60 jexec sony /system/vsh/SceShellCore.elf pfs-unclean
timeout -k 2 15 jexec sony /system/vsh/SceShellCore.elf view-refusals
views
timeout -k 2 15 jexec sony /system/sys/SceSysCore.elf nonroot
# A host-created replacement at the same path must never inherit ownership.
umount /jails/sony/user/data
mount -t nullfs /data /jails/sony/user/data
timeout -k 2 15 jexec sony /system/sys/SceSysCore.elf foreign
umount /jails/sony/user/data
# Restore the measured alias (and recreate the separate read-only fixture).
umount /jails/sony/mnt/sandbox/NPXS20001_000/readonly
timeout -k 2 15 jexec sony /system/sys/SceSysCore.elf syscore
# A smaller jail proves that borrowing mount credentials does not change namei's root.
mkdir -p "$work/source/system/sys" "$work/source/data" "$work/source/user/data" "$work/root"
mkdir -p "$work/source/mnt/sandbox/NPXS20001_000/dev" \
    "$work/source/mnt/sandbox/NPXS20001_000/view"
printf 'nmount\n' > "$work/source/mnt/sandbox/NPXS20001_000/view/underlay"
cp -f /root/orbis/nmount "$work/source/system/sys/SceSysCore.elf"
ln -s /tmp/orbis-nmount-outside "$work/source/escape"
ln -s / "$work/source/mnt/sandbox/NPXS20001_000/root-alias"
jail -c name=nmount-confined path="$work/source" persist allow.mount=0
jexec nmount-confined /system/sys/SceSysCore.elf ordinary-root
jail -r nmount-confined
mount -t nullfs "$work/source" "$work/root"
jail -c name=nmount-confined path="$work/root" persist allow.mount=0
jexec nmount-confined /system/sys/SceSysCore.elf confined
jail -r nmount-confined
mkdir -p "$work/source/mnt/sandbox/escape" "$work/source/mnt/sandbox/root"
ln -s /tmp/orbis-nmount-outside "$work/source/mnt/sandbox/escape/dev"
ln -s / "$work/source/mnt/sandbox/root/dev"
jail -c name=nmount-confined path="$work/root" persist allow.mount=0 devfs_ruleset=100
jexec nmount-confined /system/sys/SceSysCore.elf confined-devfs
jail -r nmount-confined
# Refuse symlink components even when their spelling is admitted.
# Targets include backslash, whitespace and newline names.
# Decoding alias\057 would follow its sibling alias into this HOST mount.
mkdir -p "$work/host-source" "$work/host"
printf 'host sentinel\n' > "$work/host-source/marker"
mount -t nullfs "$work/host-source" "$work/host"
: > "$work/host-mounted"
ln -s "$work/host" "$work/alias"
i=0
for name in 'alias\057' 'white space' "$(printf 'line\nname')" "$(printf 'tab\tname')"; do
    mkdir "$work/$name"
    ln -s "$work/$name" "/mnt/sandbox/NPXS20001_000/via-$i"
    timeout -k 2 15 jexec sony /system/sys/SceSysCore.elf hostile-alias "/mnt/sandbox/NPXS20001_000/via-$i"
    i=$((i+1))
done
# Use the real lifecycle wrapper; service jail can hide stop errors after delisting.
timeout -k 2 120 /etc/orbis-jail -r sony
sysctl -q kern.sce.mount_lifecycle=0
# The host mount and its contents survived cleanup, including redirection.
mount -p | awk -v p="$work/host" '$2 == p { n++ } END { exit n != 1 }'
test "$(cat "$work/host/marker")" = 'host sentinel'
echo 'nmount: symlink destinations refused; host mount untouched'
echo 'nmount: jail stop removed all descendant mounts'
test "$(cat /mnt/sandbox/NPXS20001_000/dev/underlay)" = nmount
echo 'nmount: sandbox devfs removed with device filter preserved'
timeout -f -k 2 240 /etc/orbis-jail -c sony
mount -p > "$work/mounts"
awk '$2 ~ /^\/jails\/sony\// && $2 != "/jails/sony/dev" { bad=1 } END { exit bad }' "$work/mounts"
echo 'nmount: jail restart has no stale aliases'
# No mounts survive stop; both measured requests must work again after recreation.
probes
views
timeout -k 2 120 /etc/orbis-jail -r sony
sysctl -q kern.sce.mount_lifecycle=0
timeout -f -k 2 240 /etc/orbis-jail -c sony
rm -f /data/marker /system_ex/app/NPXS20001/marker
rm -f /mnt/sandbox/NPXS20001_000/dev/underlay
rmdir /tmp/nmount-target /mnt/sandbox/NPXS20001_000/readonly
printf 'nmount: measured aliases, refusal and lifecycle PASS\n'
