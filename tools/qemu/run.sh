#!/bin/sh
#
# Boot the OpenProspero image in QEMU with the serial console on stdio.
#
# Usage: tools/qemu/run.sh [extra qemu args...]
#   e.g. tools/qemu/run.sh -s -S      # wait for gdb on tcp::1234
# Stock Intel HDA output uses a silent audiodev by default. An explicit
# -audiodev (e.g. syscore_explore --audio wav) supplies its own audio devices.
#
# Environment:
#   IMAGE   disk image (default: $MAKEOBJDIRPREFIX/image/openprospero.qcow2)
#   ACCEL   tcg (default on macOS) or kvm (default on Linux when /dev/kvm exists)
#   CPU     CPU model (default: EPYC-Rome)
#   MEM     guest memory (default: 4G)
#   SMP     guest CPUs (default: 8, like PS4; Sony harnesses require at least 8)
#   QEMU    QEMU binary (default: qemu-system-x86_64 from PATH; S09 needs a vhost-user build)
#   QEMU_VHOST=1  use the vhost-user build from tools/qemu/build-qemu-macos.sh
#           ($QEMU_PREFIX/bin, default ~/src/orbkit-dev/qemu-vhost) unless QEMU is set
#   PERSIST=1  write to the image (default: -snapshot, image stays unchanged)
#   RESULTS host file for a second serial port, COM2 (-serial, index 1) (guest /dev/cuau1), that only the test
#           session writes (tests/orbis/run.py). The kernel console stays on COM1: the loader and
#           the kernel use port 0x3F8 only, and /etc/ttys starts no getty on ttyu1 (onifconsole).
#           Unset: no second port. The path must not contain a comma (QEMU option syntax).
#   RESULTS_CONTROL optional stock Unix socket for bidirectional COM2, with
#           RESULTS retained as QEMU's chardev logfile (S24 persistent dev shell).
#
set -eu

MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
IMAGE=${IMAGE:-$MAKEOBJDIRPREFIX/image/openprospero.qcow2}
if [ -z "${ACCEL:-}" ]; then
	if [ "$(uname -s)" = Linux ] && [ -w /dev/kvm ]; then ACCEL=kvm; else ACCEL=tcg; fi
fi
CPU=${CPU:-EPYC-Rome}
MEM=${MEM:-4G}
SMP=${SMP:-8}

case "$IMAGE" in
*.qcow2) FMT=qcow2 ;;
*)       FMT=raw ;;
esac

if [ -z "${QEMU:-}" ] && [ "${QEMU_VHOST:-0}" = 1 ]; then
	QEMU=${QEMU_PREFIX:-$HOME/src/orbkit-dev/qemu-vhost}/bin/qemu-system-x86_64
	[ -x "$QEMU" ] || { echo "run.sh: $QEMU missing; run tools/qemu/build-qemu-macos.sh" >&2; exit 1; }
fi

if [ -n "${RESULTS:-}" ]; then
	case "$RESULTS" in *,*) echo "run.sh: RESULTS must not contain a comma" >&2; exit 1 ;; esac
	# Name both ports: any explicit serial port drops -nographic's default mon:stdio serial.
	result_backend=file,id=results,path="$RESULTS"
	if [ -n "${RESULTS_CONTROL:-}" ]; then
		case "$RESULTS_CONTROL" in *,*) echo "run.sh: RESULTS_CONTROL must not contain a comma" >&2; exit 1 ;; esac
		result_backend=socket,id=results,path="$RESULTS_CONTROL",server=on,wait=off,logfile="$RESULTS"
	fi
	set -- -serial mon:stdio -chardev "$result_backend" \
	    -serial chardev:results "$@"
fi

# Exercise native sound(4) in the gate without host playback or a capture.
# Preserve explicit audio configurations supplied by development runners.
default_audio=1
for arg do
	case "$arg" in -audiodev|-audiodev=*) default_audio=0 ;; esac
done
if [ "$default_audio" = 1 ]; then
	set -- -audiodev driver=none,id=gateaudio -device intel-hda \
	    -device hda-output,audiodev=gateaudio "$@"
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
