#!/bin/sh
# Shared A1/S24 serial-queue build recipe. SOURCE must be a private snapshot.
set -eu
SOURCE=$1 OUT=$2
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
export FREEBSD_SRC MAKEOBJDIRPREFIX
# Private test images only; keep the production build's module list unchanged.
export LOCAL_MODULES="orbis systrace_orbis opgpu s24_pad_test"
# bmake interprets an exported MEM as a target.
unset MEM
export CARGO_TARGET_DIR=$OUT/cargo-target
if [ -d "$MAKEOBJDIRPREFIX$FREEBSD_SRC/arm64.aarch64/tmp/legacy/usr/bin" ] &&
   [ -d "$MAKEOBJDIRPREFIX$FREEBSD_SRC/arm64.aarch64/tmp/legacy/usr/include" ]; then
    "$SOURCE/tools/build/build.sh" --arch arm64 kernel > "$OUT/kernel-world.log" 2>&1
else
    "$SOURCE/tools/build/build.sh" --arch arm64 all > "$OUT/kernel-world.log" 2>&1
fi
# kern.pre.mk puts local modules below the kernel object directory, preserving
# the absolute source path. Stage only this arm64 build's modules, never a search
# across stale amd64 objects. S24 later refreshes it from installkernel's copy.
MODULE_OBJ=$MAKEOBJDIRPREFIX$FREEBSD_SRC/arm64.aarch64/sys/OPENPROSPERO_ARM64/modules$SOURCE/kernel/sys/modules
for module in opgpu s24_pad_test; do
    cp -f "$MODULE_OBJ/$module/$module.ko" "$OUT/$module.ko"
done
# Keep the caller's x86jit pin (A1 jobs set X86JIT_DIR without exporting it).
"$SOURCE/runtime/orbis-xlate/build.sh" --arch arm64 --out "$OUT/orbis-xlate" \
    ${X86JIT_DIR:+--x86jit "$X86JIT_DIR"} > "$OUT/runtime.log" 2>&1
