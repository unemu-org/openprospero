#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# rustc ends its arguments with -Wl,-Bdynamic; lld then emits PT_DYNAMIC even in a
# -static link. The trailing -Bstatic keeps the test binaries fully static.
set -eu
exec "$LLVM_BIN/clang" --target=aarch64-unknown-freebsd --sysroot="$SYSROOT" \
    -B"$LLVM_BIN" -fuse-ld=lld -static -no-pie -pthread "$@" \
    -Wl,-Bstatic -lm
