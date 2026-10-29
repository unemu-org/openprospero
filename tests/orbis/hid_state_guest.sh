#!/bin/sh
# Test-only KLD exercises production APIs without a guest-visible input feed.
set -eu
a= b= c= loaded=
cleanup() {
    if [ -n "$loaded" ]; then kldunload hid_state_test || :; fi
    if [ -n "$c" ]; then jail -r hid-state-ioctl || :; fi
    if [ -n "$b" ]; then jail -r hid-state-test-b || :; fi
    if [ -n "$a" ]; then jail -r hid-state-test-a || :; fi
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
jail -c name=hid-state-test-a path=/ persist
a=yes
jail -c name=hid-state-test-b path=/ persist
b=yes
jail -c name=hid-state-ioctl path=/jails/sony persist
c=yes
kldload ./hid_state_test.ko
loaded=yes
jexec hid-state-ioctl /root/orbis/hid_pad
jexec hid-state-ioctl sh -c '
set -eu
s=/system/sys/SceSysCore.elf
if [ -e "$s" ] || [ -L "$s" ]; then echo FAIL-hid-system-fixture-path-exists; exit 1; fi
trap '\''rm -f "$s"'\'' EXIT
trap '\''exit 1'\'' HUP INT TERM
mkdir -p /system/sys
cp -f /root/orbis/hid_pad "$s"
"$s" controls
'
kldunload hid_state_test
loaded=
jail -r hid-state-ioctl
c=
jail -r hid-state-test-b
b=
jail -r hid-state-test-a
a=
echo 'ok   HID kernel API no-pad one-pad PS edges clients stale handles jail isolation bounded history'
