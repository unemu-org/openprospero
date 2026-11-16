#!/bin/sh
#
# Boot the OpenProspero image in QEMU with the serial console on stdio.
#
# Usage: tools/qemu/run.sh [--arch amd64|arm64] [extra qemu args...]
#   e.g. tools/qemu/run.sh -s -S      # wait for gdb on tcp::1234
# Stock Intel HDA output uses a silent audiodev by default. An explicit
# -audiodev (e.g. syscore_explore --audio wav) supplies its own audio devices.
#
# Environment:
#   IMAGE   disk image (default: $MAKEOBJDIRPREFIX/image/openprospero.qcow2)
#   ACCEL   tcg (default on macOS) or kvm (default on Linux when /dev/kvm exists)
#   CPU     CPU model/features (amd64 default: amd64-cpu.txt beside this script)
#   MEM     guest memory (default: 4G)
#   SMP     guest CPUs (default: 8, like PS4; Sony harnesses require at least 8)
#   QEMU    QEMU binary (default: qemu-system-x86_64 from PATH; S09 needs a vhost-user build)
#   QEMU_VHOST=1  use the vhost-user build from tools/qemu/build-qemu-macos.sh
#           ($QEMU_PREFIX/bin, default ~/src/orbkit-dev/qemu-vhost) unless QEMU is set
#   PERSIST=1  write to the image (default: -snapshot, image stays unchanged)
#   RESULTS host file for a dedicated results port: amd64 COM2 (/dev/cuau1),
#           arm64 virtio serial port 1 (/dev/ttyV0.1), that only the test
#           session writes (tests/orbis/run.py). On amd64 the kernel console stays on COM1:
#           the loader/kernel use only COM1, and /etc/ttys starts no getty on ttyu1 (onifconsole).
#           Unset: no second port. The path must not contain a comma (QEMU option syntax).
#   RESULTS_CONTROL optional stock Unix socket for the S24 persistent dev shell. amd64: the
#           bidirectional results port, with RESULTS retained as QEMU's chardev logfile.
#           arm64: a separate virtio serial port 2 (/dev/ttyV0.2); RESULTS stays a file.
#           QEMU discards guest writes to a virtio serial port while no client is
#           connected to its socket, so the results stream cannot share it there.
#   arm64: defaults to image-arm64, HVF, host CPU and the local qemu-aarch64 prefix.
#           One PL011 console on stdio; RESULTS uses FreeBSD virtio_console.
#   EFI_CODE arm64 UEFI code (default: ../share/qemu/edk2-aarch64-code.fd beside QEMU)
#   EFI_VARS arm64 vars template (default: ../share/qemu/edk2-arm-vars.fd beside QEMU);
#           copied to efi-vars.fd beside IMAGE for each run.
#
set -eu

ARCH=amd64
if [ "${1:-}" = --arch ]; then
	[ "$#" -ge 2 ] || { echo "run.sh: --arch needs amd64 or arm64" >&2; exit 2; }
	ARCH=$2; shift 2
fi
case "$ARCH" in
amd64) IMAGE_DIR=image ;;
arm64) IMAGE_DIR=image-arm64 ;;
*) echo "run.sh: unsupported architecture '$ARCH'" >&2; exit 2 ;;
esac
MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
IMAGE=${IMAGE:-$MAKEOBJDIRPREFIX/$IMAGE_DIR/openprospero.qcow2}
if [ "$ARCH" = arm64 ]; then
	ACCEL=${ACCEL:-hvf}
	CPU=${CPU:-host}
	QEMU=${QEMU:-${QEMU_PREFIX:-$HOME/src/orbkit-dev/qemu-aarch64}/bin/qemu-system-aarch64}
fi
if [ -z "${ACCEL:-}" ]; then
	if [ "$(uname -s)" = Linux ] && [ -w /dev/kvm ]; then ACCEL=kvm; else ACCEL=tcg; fi
fi
# O6 (2026-11-06), chapter 13: share the pinned TCG feature set with KVM,
# S24's retail CPUID override and S19's result labels. CPU replaces it in full.
CPU=${CPU:-$(cat "$(dirname "$0")/amd64-cpu.txt")}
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

if [ -n "${RESULTS_CONTROL:-}" ] && [ -z "${RESULTS:-}" ]; then
	echo "run.sh: RESULTS_CONTROL requires RESULTS" >&2
	exit 2
fi
if [ -n "${RESULTS:-}" ]; then
	case "$RESULTS" in *,*) echo "run.sh: RESULTS must not contain a comma" >&2; exit 1 ;; esac
	# Name both ports: any explicit serial port drops -nographic's default mon:stdio serial.
	result_backend=file,id=results,path="$RESULTS"
	if [ -n "${RESULTS_CONTROL:-}" ]; then
		case "$RESULTS_CONTROL" in *,*) echo "run.sh: RESULTS_CONTROL must not contain a comma" >&2; exit 1 ;; esac
		[ "$ARCH" = arm64 ] ||
			result_backend=socket,id=results,path="$RESULTS_CONTROL",server=on,wait=off,logfile="$RESULTS"
	fi
	if [ "$ARCH" = arm64 ]; then
		# Port 0 is reserved for virtconsole. Use a non-console port so
		# firmware/kernel/getty output cannot enter the results stream.
		if [ -n "${RESULTS_CONTROL:-}" ]; then
			# The guest side of each command session is kept for diagnostics beside the socket.
			set -- -chardev socket,id=control,path="$RESULTS_CONTROL",server=on,wait=off,logfile="${RESULTS_CONTROL%.sock}.log",logappend=on \
			    -device virtserialport,bus=resultbus.0,nr=2,chardev=control,name=org.openprospero.control \
			    "$@"
		fi
		set -- -serial mon:stdio -chardev "$result_backend" \
		    -device virtio-serial-pci,id=resultbus \
		    -device virtserialport,bus=resultbus.0,nr=1,chardev=results,name=org.openprospero.results \
		    "$@"
	else
		set -- -serial mon:stdio -chardev "$result_backend" \
		    -serial chardev:results "$@"
	fi
fi

# Exercise native sound(4) in the gate without host playback or a capture.
# Preserve explicit audio configurations supplied by development runners.
default_audio=1
for arg do
	case "$arg" in -audiodev|-audiodev=*) default_audio=0 ;; esac
done
if [ "$default_audio" = 1 ] && [ "$ARCH" = amd64 ]; then
	set -- -audiodev driver=none,id=gateaudio -device intel-hda \
	    -device hda-output,audiodev=gateaudio "$@"
fi

SNAP=-snapshot
[ "${PERSIST:-0}" = 1 ] && SNAP=

if [ "$ARCH" = arm64 ]; then
	EFI_CODE=${EFI_CODE:-$(dirname "$QEMU")/../share/qemu/edk2-aarch64-code.fd}
	EFI_VARS=${EFI_VARS:-$(dirname "$QEMU")/../share/qemu/edk2-arm-vars.fd}
	EFI_VARS_COPY=$(dirname "$IMAGE")/efi-vars.fd
	cp -f "$EFI_VARS" "$EFI_VARS_COPY"
	exec "$QEMU" \
	    -M virt,highmem=on -accel "$ACCEL" -cpu "$CPU" -m "$MEM" -smp "$SMP" \
	    -drive if=pflash,format=raw,readonly=on,file="$EFI_CODE" \
	    -drive if=pflash,format=raw,file="$EFI_VARS_COPY" \
	    -nographic -no-reboot \
	    -drive file="$IMAGE",format="$FMT",if=none,id=root $SNAP \
	    -device virtio-blk-pci,drive=root,bootindex=0 \
	    -netdev user,id=net0 -device virtio-net-pci,netdev=net0 \
	    "$@"
fi

exec "${QEMU:-qemu-system-x86_64}" \
    -accel "$ACCEL" -cpu "$CPU" -m "$MEM" -smp "$SMP" \
    -machine pc-q35-11.1 -nographic -no-reboot \
    -drive file="$IMAGE",format="$FMT",if=none,id=root $SNAP \
    -device virtio-blk-pci,drive=root,bootindex=0 \
    -netdev user,id=net0 -device virtio-net-pci,netdev=net0 \
    "$@"
