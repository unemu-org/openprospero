#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Build the pinned, read-only x86jit suite and bench; never execute target code.
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
X86JIT=${X86JIT_DIR:-$HOME/src/unemu-org/x86jit-pins/49de806}
FREEBSD_SRC=${FREEBSD_SRC:-$HOME/src/orbkit-dev/freebsd-src}
MAKEOBJDIRPREFIX=${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}
SYSROOT=${SYSROOT:-$MAKEOBJDIRPREFIX$FREEBSD_SRC/arm64.aarch64/tmp}
[ "$#" -eq 1 ] || { echo "usage: $0 PRIVATE_OUTPUT_DIR" >&2; exit 2; }
X86JIT=$(CDPATH= cd -- "$X86JIT" && pwd -P)
OUT=$(python3 -c 'from pathlib import Path; import sys; print(Path(sys.argv[1]).resolve())' "$1")
case "$OUT/" in "$X86JIT/"*) echo "output must be outside x86jit" >&2; exit 1 ;; esac
mkdir -p "$OUT"
[ -z "$(ls -A "$OUT")" ] || { echo "output directory must be empty" >&2; exit 1; }
PIN=$(cat "$ROOT/runtime/orbis-xlate/X86JIT_COMMIT")
[ "$(git -C "$X86JIT" rev-parse HEAD)" = "$PIN" ] || {
    echo "x86jit must be at $PIN" >&2; exit 1;
}
[ -z "$(git -C "$X86JIT" status --porcelain --untracked-files=all)" ] || {
    echo "x86jit tree must be clean" >&2; exit 1;
}
if [ -z "${LLVM_BIN:-}" ]; then
    case "$(uname -s)" in Darwin) HOST=macos ;; Linux) HOST=linux ;; *) exit 2 ;; esac
    case "$(uname -m)" in arm64|aarch64) HOST_ARCH=arm64 ;; x86_64) HOST_ARCH=x64 ;; *) exit 2 ;; esac
    LLVM_BIN=$HOME/.cache/ps4-abi-llvm/22.1.8/$HOST-$HOST_ARCH/bin
fi
[ -x "$LLVM_BIN/clang" ] && [ -x "$LLVM_BIN/ld.lld" ]
SYSROOT=$(CDPATH= cd -- "$SYSROOT" && pwd -P)
export LLVM_BIN SYSROOT
export CARGO_TARGET_DIR=$OUT/target
export CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15
export CARGO_TARGET_AARCH64_UNKNOWN_FREEBSD_LINKER=$HERE/freebsd-arm64-linker.sh
# READ: research note 3.3/3.16: same fixed upper-half base as orbis-xlate.
export CARGO_TARGET_AARCH64_UNKNOWN_FREEBSD_RUSTFLAGS='-C target-feature=+crt-static -C link-arg=-Wl,--image-base=0x800000000000 -C link-arg=-Wl,-z,noexecstack -C link-arg=-Wl,--build-id=none'
cd "$X86JIT"
cargo test --offline --locked --release --target aarch64-unknown-freebsd \
    --workspace --no-run --message-format=json > "$OUT/test-artifacts.jsonl"
cargo build --offline --locked --release --target aarch64-unknown-freebsd \
    -p x86jit-bench --bin x86jit-bench
python3 "$HERE/package-x86jit.py" "$OUT" "$X86JIT"
for binary in "$OUT"/tests/* "$OUT/x86jit-bench"; do
    "$LLVM_BIN/llvm-readelf" -hW -lW "$binary" > "$binary.readelf"
    "$LLVM_BIN/llvm-readelf" -sW "$binary" | awk '$7 == "UND" && $1 != "0:"' > "$binary.undefined"
    # Same weak/crt exceptions as runtime/orbis-xlate/build.sh.
    UNDEFINED=$(awk '$5 != "WEAK" && !($5 == "LOCAL" && $6 == "HIDDEN" &&
        ($8 == ".startof..ctors" || $8 == ".startof..dtors" || $8 == ".sizeof..dtors"))' "$binary.undefined")
    [ -z "$UNDEFINED" ] || { echo "$binary: undefined symbols: $UNDEFINED" >&2; exit 1; }
    python3 "$ROOT/runtime/orbis-xlate/check_elf.py" "$binary"
    file "$binary"
done
# Prove the build did not change the upstream tree, including its lockfile.
[ -z "$(git -C "$X86JIT" status --porcelain --untracked-files=all)" ]
echo "Built suite and bench in $OUT; run ./run-suite.sh and ./run-bench.sh in the guest."
