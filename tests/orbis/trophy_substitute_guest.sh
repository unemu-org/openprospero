#!/bin/sh
# Disposable kernel test image only. All images are independent test doubles.
set -eu
launcher=/system/sys/SceSysCore.elf
system=/system_ex/app/NPXS20001/eboot.bin
title=/system_ex/app/NPXS20002/eboot.bin
root=/mnt/sandbox/trophy-subst_000
lib=/system/common/trophy-subst-lib
for path in "$launcher" "$system" "$title" "$lib"; do
    if [ -e "$path" ] || [ -L "$path" ]; then
        echo "trophy fixture refuses existing input: $path"; exit 1
    fi
done
mounts=$(mount -p)
for dest in "$root/app0" "$root/yqDfRmVrtg/common/lib"; do
    if printf '%s\n' "$mounts" | awk -v p="/jails/sony$dest" \
        '$2 == p { found=1 } END { exit !found }'; then
        echo "trophy fixture refuses existing mount: $dest"; exit 1
    fi
done
work=$(mktemp -d /tmp/orbis-trophy-substitute.XXXXXX)
: > "$work/mounts"
cleanup() {
    for dest in "$root/app0" "$root/yqDfRmVrtg/common/lib"; do
        if grep -qxF "trophy-owned-mount: $dest" "$work/mounts"; then
            umount "/jails/sony$dest" 2>/dev/null || :
        fi
    done
    rm -f "$launcher" "$system" "$title"
    rm -rf "$lib" "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
mkdir -p /system/sys /system_ex/app/NPXS20001 /system_ex/app/NPXS20002 \
    "$lib/negative" "$root/app0" "$root/yqDfRmVrtg/common/lib"
cp -f /root/orbis/trophy_substitute "$launcher"
cp -f /root/orbis/dynlib/trophy_substitute "$system"
cp -f /root/orbis/dynlib/trophy_substitute "$title"
chmod 755 "$system" "$title"
cp -f /root/orbis/dynlib/sandbox-lib/*.sprx "$lib/"
cp -f /system/common/lib/libSceNpTrophy.sprx "$lib/"
cp -f /root/orbis/dynlib/trophy-negative.sprx "$lib/negative/libSceNpTrophy.sprx"
status=0
timeout -k 2 30 jexec sony "$launcher" > "$work/mounts" 2>&1 || status=$?
cat "$work/mounts"
if [ "$status" -ne 0 ]; then
    echo "FAIL launcher: timeout/jexec rc=$status errno=0"
    exit 1
fi
for marker in 'trophy-substitute: title replacement PASS' 'trophy-substitute: system original PASS'; do
    if ! grep -qxF "$marker" "$work/mounts"; then
        echo "FAIL result: missing $marker rc=1 errno=0"
        exit 1
    fi
done
echo 'trophy-substitute: word sandbox load reuse unload reload and identity PASS'
