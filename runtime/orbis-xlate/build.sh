#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# S32 prototype: build a static FreeBSD translator; never runs a VM.
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
SYSROOT=
TARGET_ARCH=amd64
CHILD_ATOMICS=
X86JIT=${X86JIT_DIR:-$HOME/src/unemu-org/x86jit-pins/49de806}
OUT=
LINK_ONLY=0
usage() {
    echo "usage: $0 --out FILE [--arch amd64|arm64] [--sysroot DIR] [--x86jit DIR]" >&2
    echo "       $0 --link-only [--x86jit DIR]" >&2
    exit 2
}
while [ "$#" -gt 0 ]; do
    case "$1" in
        --out|--arch|--sysroot|--x86jit)
            [ "$#" -ge 2 ] || usage
            case "$1" in
                --out) OUT=$2 ;;
                --arch) TARGET_ARCH=$2 ;;
                --sysroot) SYSROOT=$2 ;;
                --x86jit) X86JIT=$2 ;;
            esac
            shift 2 ;;
        --link-only) LINK_ONLY=1; shift ;;
        *) usage ;;
    esac
done
case "$TARGET_ARCH" in
    amd64) TARGET=x86_64-unknown-freebsd; OBJ_ARCH=amd64.amd64; IMAGE_BASE=0x70000000 ;;
    arm64)
        TARGET=aarch64-unknown-freebsd; OBJ_ARCH=arm64.aarch64
        CHILD_ATOMICS=-mno-outline-atomics
        # The restricted child must not call CPU-dispatch atomic helpers.
        RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C target-feature=-outline-atomics"
        export RUSTFLAGS
        # A1 host image sits above the 47-bit guest view.
        # Keep these bounds in sce_xi.h and check_elf.py in sync.
        ARM64_IMAGE_BASE=0x800000000000
        IMAGE_BASE=$ARM64_IMAGE_BASE ;;
    *) usage ;;
esac
SYSROOT=${SYSROOT:-$MAKEOBJDIRPREFIX$FREEBSD_SRC/$OBJ_ARCH/tmp}
if [ "$LINK_ONLY" -eq 1 ]; then
    [ -z "$OUT" ] || usage
else
    [ -n "$OUT" ] || usage
fi
X86JIT=$(CDPATH= cd -- "$X86JIT" && pwd)
PIN=$(cat "$HERE/X86JIT_COMMIT")
[ "$(git -C "$X86JIT" rev-parse HEAD)" = "$PIN" ] || {
    echo "build.sh: x86jit must be at $PIN" >&2; exit 1;
}
[ -z "$(git -C "$X86JIT" status --porcelain --untracked-files=all)" ] || {
    echo "build.sh: x86jit tree must be clean" >&2; exit 1;
}
if [ -e "$HERE/x86jit" ] && [ ! -L "$HERE/x86jit" ]; then
    echo "build.sh: refusing to replace a non-symlink x86jit" >&2; exit 1
fi
ln -sfn "$X86JIT" "$HERE/x86jit"
echo "x86jit: $PIN (clean), linked $X86JIT"
[ "$LINK_ONLY" -eq 0 ] || exit 0

if [ -z "${LLVM_BIN:-}" ]; then
    case "$(uname -s)" in Darwin) HOST=macos ;; Linux) HOST=linux ;; *) usage ;; esac
    case "$(uname -m)" in arm64|aarch64) ARCH=arm64 ;; x86_64) ARCH=x64 ;; *) usage ;; esac
    LLVM_BIN=$HOME/.cache/ps4-abi-llvm/22.1.8/$HOST-$ARCH/bin
fi
[ -x "$LLVM_BIN/clang" ] || { echo "build.sh: set LLVM_BIN to the pinned LLVM bin directory" >&2; exit 1; }
SYSROOT=$(CDPATH= cd -- "$SYSROOT" && pwd)
mkdir -p "$(dirname -- "$OUT")"
OUT=$(CDPATH= cd -- "$(dirname -- "$OUT")" && pwd)/$(basename -- "$OUT")
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    mkdir -p "$CARGO_TARGET_DIR"
    CARGO_TARGET_DIR=$(CDPATH= cd -- "$CARGO_TARGET_DIR" && pwd)
    export CARGO_TARGET_DIR
fi
cd "$HERE"
# Seed once, before the first cargo invocation, preserving upstream versions.
[ -f Cargo.lock ] || cp -f "$X86JIT/Cargo.lock" Cargo.lock
# X1: reviewed 00400e9..979ba53; 49de806 is the public commit with the same tree
# (2026-11-23). See docs/research/s32-m3t4-child.md.
# ExitRequest::request_exit is unchanged: just fetch_or(EXIT_REQUESTED, Release)
# on its retained lock-free atomic word. No allocation, lock, refcount or libc
# call; cloning/dropping remain outside the handler. Code-map readers use
# SeqCst counters and immutable roots; only writers/cold sampling reclaim.
# Child recovery still uses child::classify, not this handle. Store journals
# use only preallocated atomics/fences; retirement and view Drop are parent-only.
# Keep the per-pin confirmation literal: signals.rs rejects a different pin.
env RUSTC_WRAPPER= CARGO_BUILD_JOBS=4 \
    RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15 XLATE_X86JIT_COMMIT="$PIN" \
    XLATE_SIGNAL_SAFE_EXIT_CONFIRMED=49de8067b1bac56fd2aa581a5a8bb762a58049de \
    cargo build --offline --release --locked --target "$TARGET" -p orbis-xlate
BUILD_TARGET=${CARGO_TARGET_DIR:-$HERE/target}
ARCHIVE=$BUILD_TARGET/$TARGET/release/liborbis_xlate.a
set --
{
    "$LLVM_BIN/clang" --target="$TARGET" --sysroot="$SYSROOT" -O2 -Wall -Wextra -Werror \
        -c "$HERE/xlate/main.c" -o "$BUILD_TARGET/$TARGET/release/main.o"
    set -- "$BUILD_TARGET/$TARGET/release/main.o"
    "$LLVM_BIN/clang" --target="$TARGET" --sysroot="$SYSROOT" -O2 -Wall -Wextra -Werror \
        -ffreestanding -fno-stack-protector -mgeneral-regs-only $CHILD_ATOMICS \
        -I"$HERE/../../kernel/sys" -c "$HERE/xlate/host_signal.c" \
        -o "$BUILD_TARGET/$TARGET/release/host_signal.o"
    "$LLVM_BIN/clang" --target="$TARGET" --sysroot="$SYSROOT" \
        -c "$HERE/xlate/host_signal.S" -o "$BUILD_TARGET/$TARGET/release/host_signal_entry.o"
    set -- "$@" "$BUILD_TARGET/$TARGET/release/host_signal.o" \
        "$BUILD_TARGET/$TARGET/release/host_signal_entry.o"
}
# Try clang's FreeBSD driver first; preserve diagnostics if a fallback is needed.
if "$LLVM_BIN/clang" --target="$TARGET" --sysroot="$SYSROOT" \
    -B"$LLVM_BIN" -fuse-ld=lld -static -no-pie -pthread \
    -Wl,--image-base="$IMAGE_BASE" -Wl,-z,noexecstack -Wl,--build-id=none \
    "$ARCHIVE" "$@" -lutil -lexecinfo -lm -o "$OUT"; then
    echo "link: clang driver succeeded"
else
    echo "link: clang driver failed; trying explicit ld.lld fallback" >&2
    "$LLVM_BIN/ld.lld" -static --image-base="$IMAGE_BASE" -z noexecstack --build-id=none \
        -L"$SYSROOT/usr/lib" -L"$SYSROOT/lib" \
        "$SYSROOT/usr/lib/crt1.o" "$SYSROOT/usr/lib/crti.o" "$SYSROOT/usr/lib/crtbeginT.o" \
        "$ARCHIVE" "$@" -lthr -lc -lsys -lm -lutil -lexecinfo -lgcc_eh -lgcc \
        "$SYSROOT/usr/lib/crtend.o" "$SYSROOT/usr/lib/crtn.o" -o "$OUT"
    echo "link: ld.lld fallback succeeded"
fi
"$LLVM_BIN/llvm-readelf" -hW -lW "$OUT"
# A static FreeBSD link keeps weak undefined references (they resolve to 0 and their users test
# for that) and three LOCAL HIDDEN undefined crt symbols: lib/csu/common/crtbegin.c and crtend.c
# declare .startof..ctors, .startof..dtors and .sizeof..dtors weak and hidden and treat 0 as
# "absent". A stock FreeBSD static binary (rescue) has the same three. Any other undefined
# symbol fails the build.
UNDEFINED=$("$LLVM_BIN/llvm-readelf" -sW "$OUT" | awk '$7 == "UND" && $1 != "0:" && $5 != "WEAK" &&
    !($5 == "LOCAL" && $6 == "HIDDEN" &&
      ($8 == ".startof..ctors" || $8 == ".startof..dtors" || $8 == ".sizeof..dtors"))')
[ -z "$UNDEFINED" ] || { echo "build.sh: undefined symbols:" >&2; echo "$UNDEFINED" >&2; exit 1; }
python3 "$HERE/check_elf.py" "$OUT"
wc -c "$ARCHIVE" "$OUT"
