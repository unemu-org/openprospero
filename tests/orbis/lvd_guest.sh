#!/bin/sh
# Disposable test image only: a private probe takes mini's admitted pathname.
# Back up and restore the existing launcher; never launch original Sony code.
set -eu
test ! -e /jails/sony/user/.s29-lvd-image
test ! -e /jails/sony/user/.s29-lvd-unit
work=$(mktemp -d /tmp/orbis-lvd.XXXXXX)
cleanup() {
    status=0
    jail -r lvd-foreign 2>/dev/null || :
    if [ -f /jails/sony/user/.s29-lvd-unit ]; then
        timeout -k 2 15 jexec sony /mini-syscore.elf cleanup || status=1
    fi
    if [ -f "$work/mini" ]; then
        cp -p -f "$work/mini" /mini-syscore.elf
    else
        rm -f /mini-syscore.elf
    fi
    rm -rf "$work"
    return "$status"
}
[ ! -e /mini-syscore.elf ] || cp -p -f /mini-syscore.elf "$work/mini"
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
cp -f /root/orbis/lvd /mini-syscore.elf
# Same filtered devfs and image tree, distinct owner prison.
jail -c name=lvd-foreign path=/jails/sony persist devfs_ruleset=100 allow.mount=0
timeout -k 2 30 jexec sony /mini-syscore.elf roundtrip
timeout -k 2 15 jexec lvd-foreign /mini-syscore.elf foreign
timeout -k 2 15 jexec sony /mini-syscore.elf cleanup
timeout -k 2 15 jexec sony /root/orbis/lvd title
# Neither the md control node nor any native unit may leak through devfs.
jexec sony sh -c 'test ! -e /dev/mdctl; for n in /dev/md[0-9]*; do test ! -e "$n" || exit 1; done'
echo 'lvd: attachment, bytes, busy, ownership and devfs PASS'
