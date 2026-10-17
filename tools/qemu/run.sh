#!/bin/sh
#
# Boot the OpenProspero image in QEMU with the serial console on stdio.
#
# Usage: tools/qemu/run.sh [extra qemu args...]
#   e.g. tools/qemu/run.sh -s -S      # wait for gdb on tcp::1234
#
# Environment:
#   IMAGE   disk image (default: $MAKEOBJDIRPREFIX/image/openprospero.qcow2)
#   ACCEL   tcg (default on macOS) or kvm (default on Linux when /dev/kvm exists)
#   CPU     CPU model (default: EPYC-Rome)
#   MEM     guest memory (default: 4G)
#   SMP     guest CPUs (default: 4)
#   QEMU    QEMU binary (default: qemu-system-x86_64 from PATH; S09 needs a vhost-user build)
#   QEMU_VHOST=1  use the vhost-user build from tools/qemu/build-qemu-macos.sh
#           ($QEMU_PREFIX/bin, default ~/src/orbkit-dev/qemu-vhost) unless QEMU is set
#   PERSIST=1  write to the image (default: -snapshot, image stays unchanged)
#
set -eu

MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
IMAGE=${IMAGE:-$MAKEOBJDIRPREFIX/image/openprospero.qcow2}
if [ -z "${ACCEL:-}" ]; then
	if [ "$(uname -s)" = Linux ] && [ -w /dev/kvm ]; then ACCEL=kvm; else ACCEL=tcg; fi
fi
CPU=${CPU:-EPYC-Rome}
MEM=${MEM:-4G}
SMP=${SMP:-4}

case "$IMAGE" in
*.qcow2) FMT=qcow2 ;;
*)       FMT=raw ;;
esac

if [ -z "${QEMU:-}" ] && [ "${QEMU_VHOST:-0}" = 1 ]; then
	QEMU=${QEMU_PREFIX:-$HOME/src/orbkit-dev/qemu-vhost}/bin/qemu-system-x86_64
	[ -x "$QEMU" ] || { echo "run.sh: $QEMU missing; run tools/qemu/build-qemu-macos.sh" >&2; exit 1; }
fi

SNAP=-snapshot
[ "${PERSIST:-0}" = 1 ] && SNAP=

exec "${QEMU:-qemu-system-x86_64}" \
    -accel "$ACCEL" -cpu "$CPU" -m "$MEM" -smp "$SMP" \
    -machine q35 -nographic -no-reboot \
    -drive file="$IMAGE",format="$FMT",if=none,id=root $SNAP \
    -device virtio-blk-pci,drive=root,bootindex=0 \
    -netdev user,id=net0 -device virtio-net-pci,netdev=net0 \
    "$@"
