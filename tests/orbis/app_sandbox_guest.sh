#!/bin/sh
# Disposable kernel VM only; no original firmware is launched or replaced.
set -eu
launcher=/system/sys/SceSysCore.elf
source=/system_ex/app/NPXS20001/eboot.bin
other=/system_ex/app/NPXS20002/eboot.bin
root=/mnt/sandbox/NPXS20001_000
lib=/system/common/sandbox-fixture-lib
for path in "$launcher" "$source" "$other" "$lib" /tmp/app-sandbox-outside; do
    if [ -e "$path" ] || [ -L "$path" ]; then
        echo "sandbox fixture refuses existing input: $path"; exit 1
    fi
done
# Refuse occupied destinations before cleanup can gain authority over them.
mounts=$(mount -p)
for dest in "$root/app0" "$root/yqDfRmVrtg/common/lib" "$root/dev"; do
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
    for dest in "$root/dev" "$root/yqDfRmVrtg/common/lib" "$root/app0"; do
        if grep -qxF "sandbox-owned-mount: $dest" "$work/mounts"; then
            umount "/jails/sony$dest" 2>/dev/null || :
        fi
    done
    rm -f "$launcher" "$source" "$other" /tmp/app-sandbox-outside
    rm -rf "$lib"
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
mkdir -p /system/sys /system_ex/app/NPXS20001 /system_ex/app/NPXS20002 "$lib" \
    "$root/app0" "$root/yqDfRmVrtg/common/lib" "$root/dev"
cp -f /root/orbis/app_sandbox "$launcher"
cp -f /root/orbis/app_sandbox_exec "$source"
cp -f /root/orbis/app_sandbox_exec "$other"
chmod 755 "$source"
cp -f /root/orbis/dynlib/sandbox-lib/*.sprx "$lib/"
printf 'fixture\n' > "$lib/sandbox-marker"
printf 'outside\n' > /tmp/app-sandbox-outside
chmod 755 /tmp/app-sandbox-outside
console_offset=$(wc -c < /var/log/orbis-sony-console.log)
deci_offset=$(wc -c < /var/log/orbis-sony-deci.log)
timeout -k 2 30 jexec sony /root/orbis/app_sandbox
status=0
timeout -k 2 30 jexec sony "$launcher" system > "$work/mounts" 2>&1 || status=$?
cat "$work/mounts"
test "$status" -eq 0
grep -qxF "sandbox-owned-mount: $root/dev" "$work/mounts"
# Compare the actual cdev identities, owners and modes across the two mounts.
# Reapply the policy, then remove only the sandbox console link to prove that
# its covered host console remains hidden. No B-side lookup from prison0.
dev=/jails/sony$root/dev
devfs -m "$dev" rule applyset
for node in console deci_stdin deci_stdout deci_stderr; do
    case $node in console) kind=console; mode=600 ;; *) kind=deci; mode=666 ;; esac
    test "$(readlink "$dev/$node")" = "nmdm-orbis-sony-${kind}A"
    metadata=$(stat -L -f '%r:%Lp:%u:%g' "$dev/$node")
    echo "sandbox-terminal: $node $metadata"
    test "$metadata" = \
        "$(stat -L -f '%r:%Lp:%u:%g' "/jails/sony/dev/$node")"
    test "$(stat -L -f %Lp "$dev/$node")" = "$mode"
    test "$(stat -L -f %r "$dev/$node")" != "$(stat -L -f %r /dev/console)"
done
test ! -e "$dev/nmdm-orbis-sony-consoleB"
test ! -e "$dev/nmdm-orbis-sony-deciB"
rm -f "$dev/console"
test ! -e "$dev/console"
devfs -m "$dev" rule applyset
test ! -e "$dev/console"
ln -s nmdm-orbis-sony-consoleA "$dev/console"
echo 'sandbox: terminal identities, modes and hidden host console PASS'
# The drains are asynchronous. Require all three markers in their own logs.
i=0
while :; do
    tail -c "+$((console_offset + 1))" /var/log/orbis-sony-console.log > "$work/console"
    tail -c "+$((deci_offset + 1))" /var/log/orbis-sony-deci.log > "$work/deci"
    if [ "$(grep -cxF OP-SANDBOX-CONSOLE "$work/console")" -eq 4 ] && \
       [ "$(grep -cxF OP-SANDBOX-STDOUT "$work/deci")" -eq 4 ] && \
       [ "$(grep -cxF OP-SANDBOX-STDERR "$work/deci")" -eq 4 ]; then
        break
    fi
    test "$i" -lt 50
    sleep 0.1; i=$((i + 1))
done
cat "$work/console" "$work/deci"
echo 'sandbox: Sony console and deci markers reached jail drains PASS'
echo 'sandbox: source preparation, native chroot and synthetic exec PASS'
