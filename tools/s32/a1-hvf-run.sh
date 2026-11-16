#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Supervisor-only serial job. This script builds and boots; the A1 worker does not.
# --boot-probe OUT: original-libkernel empty fixture, optional authored public
# variant, then mini-syscore, translated only, 120 seconds each. RETAIL_FIRMWARE
# defaults to the owner's decrypted 11.00 tree. Raw evidence and numeric
# boot-probe-summary.{txt,json} stay in the fresh, mode-0700 OUT directory.
set -eu
PHASE=setup
trap 'status=$?; if [ "$status" -ne 0 ]; then echo "FAIL A1 job: $PHASE (exit $status); inspect private logs" >&2; fi' EXIT
MODE=fixtures
if [ "${1:-}" = --boot-probe ]; then
    MODE=boot-probe
    shift
    # Firmware, console, provider manifests and derived evidence are private.
    umask 077
fi
[ "$#" -ge 1 ] || { echo "usage: $0 PRIVATE_OUTPUT_DIR [FIXTURE ...] | --boot-probe PRIVATE_OUTPUT_DIR" >&2; exit 2; }
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd -P)
OUT=$(python3 -c 'from pathlib import Path; import sys; print(Path(sys.argv[1]).resolve())' "$1")
shift
# A fresh output prevents a stale image/result from being reported as this run.
case "$OUT/" in "$ROOT/"*|"$HOME/src/orbkit-dev/.worktrees/"*|"$HOME/src/orbkit-dev/openprospero/"*|"$HOME/src/orbkit-dev/freebsd-src/"*|"$HOME/src/orbkit-dev/obj/"*|"/Volumes/Dane/orbkit-dev/obj/"*|"${X86JIT_DIR:-$HOME/src/unemu-org/x86jit-pins/979ba53}/"*)
    echo 'a1: output must be a fresh private directory outside source/shared objects' >&2; exit 2 ;;
esac
mkdir -p "$OUT"
[ -z "$(ls -A "$OUT")" ] || { echo 'a1: output directory must be empty' >&2; exit 2; }
if [ "$MODE" = boot-probe ]; then chmod 700 "$OUT"; fi
mkdir -p "$OUT/tmp"
export TMPDIR=$OUT/tmp
[ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = arm64 ] || {
    echo 'a1: this job requires an arm64 Mac with HVF' >&2; exit 2;
}
if [ "$MODE" = boot-probe ]; then
    [ "$#" -eq 0 ] || { echo 'a1: --boot-probe takes only an output directory' >&2; exit 2; }
    export RETAIL_FIRMWARE=${RETAIL_FIRMWARE:-$HOME/src/orbkit-dev/obj/ps4fw-11.00/11.00}
else
    [ "$#" -gt 0 ] || set -- xlate_min xlate_regs xlate_rfork_mem xlate_thr xlate_thr_churn xlate_thr_last xlate_exact_fault xlate_sig_edit \
        xlate_sig_async xlate_sig_wait xlate_sig_nested xlate_sig_shadow xlate_code_signal
    python3 "$ROOT/tools/s32/a1_hvf.py" select "$@" > "$OUT/fixtures.txt"
    unset RETAIL_FIRMWARE
fi
FREEBSD_SOURCE=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
export X86JIT_DIR=${X86JIT_DIR:-$HOME/src/unemu-org/x86jit-pins/979ba53}
export JOBS=${JOBS:-4}
export CARGO_TARGET_DIR=$OUT/cargo-target
# The serial queue job owns the shared FreeBSD source and object tree (the arm64 world
# from M7a-1 is already there); a fresh private tree would rebuild world from scratch.
export MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
export QEMU=${QEMU:-$HOME/src/orbkit-dev/qemu-aarch64/bin/qemu-system-aarch64}
# FullTso covers interpreter, helpers, compiled execution and the child step at 979ba53.
# Plain HVF has no hardware TSO; never silently fall back to TCG.
export ACCEL=${A1_ACCEL:-hvf} CPU=host SMP=8
[ "$ACCEL" = hvf ] || { echo 'a1: requires A1_ACCEL=hvf' >&2; exit 2; }
# MEM is set only for the boot: bmake takes an exported MEM as a target.
GUEST_MEM=${MEM:-8G}
unset MEM
unset RESULTS RESULTS_CONTROL OP_PIN_OVERRIDE
# Snapshot working sources, including uncommitted A1 changes. All generated
# headers, x86jit links, runtime objects, fixtures and images stay in OUT.
python3 "$ROOT/tools/s32/a1_hvf.py" snapshot "$ROOT" "$OUT/source"
# The queue job resets the shared FreeBSD source and applies this branch's patch set
# before calling this script (see the supervisor queue); build.sh checks the tree.
export FREEBSD_SRC=$FREEBSD_SOURCE
SOURCE=$OUT/source
PHASE=kernel-world-runtime
sh "$SOURCE/tools/s32/arm64-build.sh" "$SOURCE" "$OUT"
PHASE=fixtures
if [ "$MODE" = boot-probe ]; then
    python3 "$SOURCE/tools/s32/a1_boot_probe.py" stage "$OUT" > "$OUT/fixtures-build.log" 2>&1
else
    python3 "$SOURCE/tools/s32/a1_hvf.py" stage "$OUT" > "$OUT/fixtures-build.log" 2>&1
fi
export IMAGE_EXTRA=$OUT/extra
PHASE=image
"$SOURCE/tools/build/mkimage.sh" --arch arm64 "$OUT/image" > "$OUT/image.log" 2>&1
export IMAGE=$OUT/image/openprospero.qcow2
# Existing arm64 runner supplies -M virt,highmem=on and -accel hvf,
# private EFI vars, virtio disk, PL011 console, no reboot, snapshot mode.
PHASE=hvf-fixtures
if [ "$MODE" = boot-probe ]; then
    PHASE=hvf-boot-probe
    MEM=$GUEST_MEM python3 "$SOURCE/tools/s32/a1_hvf.py" boot-probe "$OUT" "$SOURCE/tools/qemu/run.sh"
else
    MEM=$GUEST_MEM python3 "$SOURCE/tools/s32/a1_hvf.py" boot "$OUT" "$SOURCE/tools/qemu/run.sh"
fi
