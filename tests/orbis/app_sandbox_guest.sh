#!/bin/sh
# Disposable kernel VM only; no original firmware is launched or replaced.
set -eu
launcher=/system/sys/SceSysCore.elf
source=/system_ex/app/NPXS20001/eboot.bin
root=/mnt/sandbox/NPXS20001_000
lib=/system/common/sandbox-fixture-lib
for path in "$launcher" "$source" "$lib" /tmp/app-sandbox-outside; do
    if [ -e "$path" ] || [ -L "$path" ]; then
        echo "sandbox fixture refuses existing input: $path"; exit 1
    fi
done
# Refuse occupied destinations before cleanup can gain authority over them.
mounts=$(mount -p)
for dest in "$root/app0" "$root/yqDfRmVrtg/common/lib"; do
    if printf '%s\n' "$mounts" | awk -v p="/jails/sony$dest" \
        '$2 == p { found=1 } END { exit !found }'; then
        echo "sandbox fixture refuses existing mount: $dest"; exit 1
    fi
done
work=$(mktemp -d /tmp/orbis-app-sandbox.XXXXXX)
: > "$work/mounts"
cleanup() {
    # Unmount before unlinking sources; do not traverse surviving views.
    # Only successful mounts journaled by this run's probe belong to us.
    for dest in "$root/yqDfRmVrtg/common/lib" "$root/app0"; do
        if grep -qxF "sandbox-owned-mount: $dest" "$work/mounts"; then
            umount "/jails/sony$dest" 2>/dev/null || :
        fi
    done
    rm -f "$launcher" "$source" /tmp/app-sandbox-outside
    rm -rf "$lib"
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
mkdir -p /system/sys /system_ex/app/NPXS20001 "$lib" \
    "$root/app0" "$root/yqDfRmVrtg/common/lib"
cp -f /root/orbis/app_sandbox "$launcher"
cp -f /root/orbis/app_sandbox_exec "$source"
chmod 755 "$source"
cp -f /root/orbis/dynlib/sandbox-lib/*.sprx "$lib/"
printf 'fixture\n' > "$lib/sandbox-marker"
printf 'outside\n' > /tmp/app-sandbox-outside
chmod 755 /tmp/app-sandbox-outside
timeout -k 2 30 jexec sony /root/orbis/app_sandbox
status=0
timeout -k 2 30 jexec sony "$launcher" system > "$work/mounts" 2>&1 || status=$?
cat "$work/mounts"
test "$status" -eq 0
echo 'sandbox: source preparation, native chroot and synthetic exec PASS'
