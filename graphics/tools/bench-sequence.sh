#!/bin/sh
# One entry point: continuity audit, public GPU tests, ordered throughput,
# then three timestamp modes. Captures/logs remain outside the repository.
set -eu
bench_root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
: "${OPGPU_PRIVATE_DIR:=/Volumes/Dane/orbkit-dev/private}"
: "${OPGPU_BENCH_DIR:=$OPGPU_PRIVATE_DIR/bench}"
: "${OPGPU_SEQUENCE_DIR:=${OPGPU_CAPTURE_DIR:-$OPGPU_PRIVATE_DIR/t5-capture-r25/runs/capture-r25/opgpu-ibs}}"
: "${OPGPU_SEQUENCE_PREFIX:=$OPGPU_BENCH_DIR/t5-sequence}"
: "${OPGPU_SEQUENCE_WINDOWS:=5}"
: "${OPGPU_SEQUENCE_MODES:=normal timestamps trivial_fs discard}"
manifest="$bench_root/graphics/runtime/Cargo.toml"
report="$bench_root/graphics/runtime/tests/support/sequence_report.py"
list="$OPGPU_SEQUENCE_PREFIX-files.txt"
mkdir -p -- "$(dirname -- "$OPGPU_SEQUENCE_PREFIX")"
python3 "$report" select "$OPGPU_SEQUENCE_DIR" "$list"
run_test() {
  env -u OPGPU_BENCH_VOLATILE -u OPGPU_BENCH_SOFTWARE -u OPGPU_BENCH_VERTEX_ONLY \
      -u OPGPU_GPU_TIMESTAMPS -u OPGPU_SEQUENCE_AUDIT -u OPGPU_PROFILE_HOST -u OPGPU_PROFILE_SYNC \
      RUSTC_WRAPPER= OPGPU_SEQUENCE_LIST="$list" "$@" \
      cargo test --offline --release --manifest-path "$manifest" --test draws \
      private_ordered_submit_benchmark -- --ignored --exact --nocapture
}
printf 'Checking captured state continuity without a GPU\n'
if ! run_test OPGPU_SEQUENCE_AUDIT=1 > "$OPGPU_SEQUENCE_PREFIX-audit.log" 2>&1; then
  python3 "$report" trim "$list" "$OPGPU_SEQUENCE_PREFIX-audit.log"
  run_test OPGPU_SEQUENCE_AUDIT=1 > "$OPGPU_SEQUENCE_PREFIX-audit-trimmed.log" 2>&1
  python3 "$report" verify-window "$OPGPU_SEQUENCE_PREFIX-audit-trimmed.log"
else
  python3 "$report" verify-window "$OPGPU_SEQUENCE_PREFIX-audit.log"
fi
# Normal semantics only. None of these gates enables diagnostic substitutions.
if [ "${OPGPU_SEQUENCE_SKIP_GPU_GATES:-0}" = 1 ]; then
  printf 'Using the GPU gate already verified by the enclosing comparison script\n'
else
  printf 'Running the 56 public GPU tests\n'
  env -u OPGPU_GPU_TIMESTAMPS RUSTC_WRAPPER= cargo test --offline --release \
    --manifest-path "$manifest" --test draws -- --ignored --skip private_ \
    > "$OPGPU_SEQUENCE_PREFIX-public-gpu.log" 2>&1
fi
for mode in $OPGPU_SEQUENCE_MODES; do
  log="$OPGPU_SEQUENCE_PREFIX-$mode.log"
  printf 'Running %s -> %s\n' "$mode" "$log"
  if [ "$mode" = normal ]; then
    run_test OPGPU_SEQUENCE_MODE=normal OPGPU_SEQUENCE_WINDOWS="$OPGPU_SEQUENCE_WINDOWS" > "$log" 2>&1
  else
    shader_mode="$mode"
    if [ "$mode" = timestamps ]; then shader_mode=normal; fi
    run_test OPGPU_SEQUENCE_MODE="$shader_mode" OPGPU_SEQUENCE_WINDOWS=1 OPGPU_GPU_TIMESTAMPS=1 OPGPU_PROFILE_SYNC=1 > "$log" 2>&1
  fi
  rg 'sequence_summary' "$log"
done
python3 "$report" report "$OPGPU_SEQUENCE_PREFIX" | tee "$OPGPU_SEQUENCE_PREFIX-summary.txt"
