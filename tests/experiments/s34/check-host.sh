#!/bin/sh
# Run from the worktree root after applying/building the isolated QEMU patch.
set -eu
SRC=${S34_QEMU_SRC:-/private/tmp/s34/qemu-src}
python3 tests/experiments/s34/test-patch.py
cc -Wall -Wextra -Werror -I"$SRC/accel/hvf" tests/experiments/s34/test-core.c -o /private/tmp/s34/test-core
/private/tmp/s34/test-core
python3 tests/experiments/s34/test-qemu.py "$SRC"
rustc --edition=2021 --test graphics/transport/vhost/src/write_ledger.rs -o /private/tmp/s34/test-ledger
/private/tmp/s34/test-ledger
