#!/bin/sh
#
# Build the S17 test image: assemble and link a static ELF with the LLVM
# cross toolchain, then set e_type to ET_SCE_EXEC_ASLR (0xFE10). Hand-made
# on purpose: orbsdk's orbis-elf.py expects a PIE with dynlib metadata,
# which the S17 prototype loader does not handle.
#
# Usage: tests/orbis/s17/build.sh <out-file>
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${1:?usage: $0 out-file}
LLVM_VERSION=${LLVM_VERSION:-21}
if [ "$(uname -s)" = Darwin ]; then
	BIN=$(brew --prefix "llvm@$LLVM_VERSION")/bin
	LLD=$(brew --prefix "lld@$LLVM_VERSION")/bin
else
	BIN=/usr/lib/llvm-$LLVM_VERSION/bin
	LLD=$BIN
fi
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
"$BIN/clang" --target=x86_64-unknown-freebsd -c "$HERE/systrace_test.S" -o "$TMP/t.o"
"$LLD/ld.lld" -static -nostdlib -z max-page-size=4096 -z noexecstack \
    -T "$HERE/systrace_test.ld" "$TMP/t.o" -o "$TMP/t.elf"
python3 - "$TMP/t.elf" "$OUT" <<'PY'
import struct, sys
data = bytearray(open(sys.argv[1], "rb").read())
assert data[:4] == b"\x7fELF" and struct.unpack_from("<H", data, 16)[0] == 2
struct.pack_into("<H", data, 16, 0xFE10)      # e_type = ET_SCE_EXEC_ASLR
open(sys.argv[2], "wb").write(data)
PY
chmod 755 "$OUT"
