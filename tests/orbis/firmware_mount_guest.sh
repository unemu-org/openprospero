#!/bin/sh
# Focused disposable VM with private retail providers and the probe on /mnt.
# Replays mini's mount requests without launching any original Sony program.
set -eu
work=$(mktemp -d /tmp/firmware-mount.XXXXXX)
cleanup() {
    timeout -k 2 120 /etc/orbis-jail -r sony || :
    sysctl -q kern.sce.mount_lifecycle=1
    if [ -f "$work/mini" ]; then
        cp -p -f "$work/mini" /mini-syscore.elf
    else
        rm -f /mini-syscore.elf
    fi
    rm -rf "$work"
}
[ ! -e /mini-syscore.elf ] || cp -p -f /mini-syscore.elf "$work/mini"
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
cp -f /mnt/nmount /mini-syscore.elf
sh /mnt/retail-storage.sh
for pair in system:4 system_ex:5 preinst:0 preinst2:1; do
    dest=${pair%:*}
    provider=${pair#*:}
    echo "firmware-mount: /$dest /dev/da0x$provider.crypt"
    timeout -k 2 30 jexec sony /mini-syscore.elf firmware "/$dest" "/dev/da0x$provider.crypt"
done
timeout -k 2 120 /etc/orbis-jail -r sony
sysctl -q kern.sce.mount_lifecycle=0
echo 'firmware-mount: immutable firmware and mini requests PASS'
