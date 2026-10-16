#!/bin/sh
#
# Attach gdb to a guest started with `tools/qemu/run.sh -s -S` (QEMU gdbstub
# on tcp::1234). Kernel sources are built with -ffile-prefix-map to /usr/src,
# so map that back to the local checkout.
#
# Usage: tools/qemu/gdb.sh [extra gdb args...]
#
set -eu
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
KERNEL=${KERNEL:-$MAKEOBJDIRPREFIX$FREEBSD_SRC/amd64.amd64/sys/OPENPROSPERO/kernel.full}
GDBPORT=${GDBPORT:-1234}

exec gdb -nx "$KERNEL" \
    -ex "set substitute-path /usr/src $FREEBSD_SRC" \
    -ex "target remote :$GDBPORT" \
    "$@"
