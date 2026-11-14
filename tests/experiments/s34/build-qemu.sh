#!/bin/sh
# Isolated S34 build. Never writes the source checkout supplied by QEMU_BASE.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=${S34_ROOT:-/private/tmp/s34}
case "$ROOT" in
    /private/tmp/s34|/private/tmp/s34/*) ;;
    *) echo "S34_ROOT must be /private/tmp/s34 or a temporary directory below it" >&2; exit 1 ;;
esac
case "$ROOT" in *'/../'*|*'/..') echo "S34_ROOT must not contain .." >&2; exit 1 ;; esac
BASE=${QEMU_BASE:-$HOME/src/orbkit-dev/qemu-src-arm64}
SRC=$ROOT/qemu-src
BUILD=$ROOT/qemu-build
PATCH=$HERE/qemu-s34.patch
DIGEST=$(shasum -a 256 "$PATCH" | cut -d ' ' -f 1)
PYTHON=${S34_PYTHON:-$BASE/build-qemu-aarch64-tso/pyvenv/bin/python3}
DTC=${DTC_PREFIX:-/opt/homebrew/opt/dtc}
test ! -L "$SRC" && test ! -L "$BUILD" || {
    echo "S34: refusing symlinked source/build directories" >&2; exit 1
}
mkdir -p "$ROOT" "$BUILD"
if [ ! -d "$SRC" ]; then
    mkdir -p "$SRC"
    rsync -a --exclude=.git --exclude='build*' "$BASE/" "$SRC/"
    (cd "$SRC" && patch --batch -p1 < "$PATCH")
    echo "$DIGEST" > "$SRC/.s34-patch-sha"
else
    test -f "$SRC/.s34-patch-sha" && test "$(cat "$SRC/.s34-patch-sha")" = "$DIGEST" || {
        echo "S34: existing isolated source has a different/unrecorded patch; use a fresh S34_ROOT" >&2
        exit 1
    }
fi
cd "$BUILD"
if [ ! -f build.ninja ]; then
    "$SRC/configure" --python="$PYTHON" --target-list=aarch64-softmmu \
        --enable-hvf --enable-vhost-user --disable-vhost-net --enable-slirp \
        --disable-docs --disable-werror --disable-pvg --disable-download \
        --enable-fdt=system --extra-cflags="-I$DTC/include" --extra-ldflags="-L$DTC/lib" \
        --prefix="$ROOT/qemu-install"
fi
taskpolicy -c background -d throttle make -j"${JOBS:-4}" qemu-system-aarch64
"$BUILD/qemu-system-aarch64" --version
