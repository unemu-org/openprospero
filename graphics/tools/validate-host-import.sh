#!/bin/sh
# Durable entry point after the r26 consecutive capture. All inputs configurable.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
: "${OPGPU_PRIVATE_DIR:=/Volumes/Dane/orbkit-dev/private}"
: "${OPGPU_BENCH_DIR:=$OPGPU_PRIVATE_DIR/bench}"
: "${OPGPU_CAPTURE_DIR:=$OPGPU_PRIVATE_DIR/t5-capture-r26/runs/capture-r26/opgpu-ibs}"
: "${OPGPU_HOST_IMPORT_PREFIX:=$OPGPU_BENCH_DIR/t5-r26-host-import}"
export OPGPU_PRIVATE_DIR OPGPU_BENCH_DIR OPGPU_CAPTURE_DIR OPGPU_HOST_IMPORT_PREFIX
mkdir -p -- "$OPGPU_BENCH_DIR" "$(dirname -- "$OPGPU_HOST_IMPORT_PREFIX")"
printf 'Validation and benchmark log: %s-out.txt\n' "$OPGPU_HOST_IMPORT_PREFIX"
exec sh "$root/graphics/tools/bench-host-import.sh" > "$OPGPU_HOST_IMPORT_PREFIX-out.txt" 2>&1
