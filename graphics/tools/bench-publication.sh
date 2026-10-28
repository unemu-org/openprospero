#!/bin/sh
# R6: kept vector fetch + exact UNORM weighting in both arms. Normal semantics.
# Source/captures/logs stay outside the repository; never changes the worktree.
set -eu
bench_root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
: "${OPGPU_PUBLICATION_PREFIX:=/private/tmp/t5-perf-r6}"
: "${OPGPU_SEQUENCE_WINDOWS:=5}"
snapshot="$OPGPU_PUBLICATION_PREFIX-source"
python3 - "$bench_root" "$snapshot" <<'PY'
import hashlib, io, pathlib, shutil, subprocess, sys, tarfile
root, out = map(pathlib.Path, sys.argv[1:])
if out.exists():
    if not (out / 'source-files.sha256').exists():
        raise SystemExit('Incomplete source snapshot; choose another OPGPU_PUBLICATION_PREFIX.')
    print('Reusing immutable source snapshot:', out)
    raise SystemExit(0)
out.mkdir(parents=True)
def git(*args):
    return subprocess.check_output(['git', '-C', str(root), *args])
with tarfile.open(fileobj=io.BytesIO(git('archive', 'HEAD', 'graphics'))) as archive:
    archive.extractall(out)
files = git('diff', '--name-only', '--', 'graphics').decode().splitlines()
files += git('ls-files', '--others', '--exclude-standard', '--', 'graphics').decode().splitlines()
for name in files:
    source, dest = root / name, out / name
    if source.is_file():
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, dest)
    elif dest.exists():
        dest.unlink()
manifest = ''.join(hashlib.sha256(p.read_bytes()).hexdigest() + '  ' + str(p.relative_to(out)) + '\n'
                   for p in sorted((out / 'graphics').rglob('*')) if p.is_file())
(out / 'source-files.sha256').write_text(manifest)
(out / 'source-revision.txt').write_bytes(git('rev-parse', 'HEAD'))
print('Frozen current committed + kept + candidate sources:', out)
PY
manifest="$snapshot/graphics/runtime/Cargo.toml"
printf 'Building the common comparison binary\n'
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path "$manifest" --test draws --no-run > "$OPGPU_PUBLICATION_PREFIX-build.log" 2>&1
printf 'Running all 56 public GPU tests, including cropped depth/label and unaligned vector cases\n'
if ! env -u CARGO_TARGET_DIR -u OPGPU_EAGER_DEPTH_PUBLICATION -u OPGPU_GPU_TIMESTAMPS \
  RUSTC_WRAPPER= cargo test --offline --release --manifest-path "$manifest" \
  --test draws -- --ignored --skip private_ > "$OPGPU_PUBLICATION_PREFIX-public-gpu.log" 2>&1; then
  tail -n 80 "$OPGPU_PUBLICATION_PREFIX-public-gpu.log"
  exit 1
fi
rg 'test result: ok. 56 passed; 0 failed' "$OPGPU_PUBLICATION_PREFIX-public-gpu.log"
for stage in base handoff; do
  printf '\nMeasuring %s\n' "$stage"
  if [ "$stage" = base ]; then
    env -u CARGO_TARGET_DIR OPGPU_EAGER_DEPTH_PUBLICATION=1 \
      OPGPU_SEQUENCE_WINDOWS="$OPGPU_SEQUENCE_WINDOWS" OPGPU_SEQUENCE_SKIP_GPU_GATES=1 \
      OPGPU_SEQUENCE_MODES=normal OPGPU_SEQUENCE_PREFIX="$OPGPU_PUBLICATION_PREFIX-$stage" \
      sh "$snapshot/graphics/tools/bench-sequence.sh"
  else
    env -u CARGO_TARGET_DIR -u OPGPU_EAGER_DEPTH_PUBLICATION \
      OPGPU_SEQUENCE_WINDOWS="$OPGPU_SEQUENCE_WINDOWS" OPGPU_SEQUENCE_SKIP_GPU_GATES=1 \
      OPGPU_SEQUENCE_MODES='normal timestamps' OPGPU_SEQUENCE_PREFIX="$OPGPU_PUBLICATION_PREFIX-$stage" \
      sh "$snapshot/graphics/tools/bench-sequence.sh"
  fi
done
python3 - "$OPGPU_PUBLICATION_PREFIX" <<'PY'
import collections, pathlib, re, statistics, sys
prefix = sys.argv[1]
def rows(stage, kind):
    return [dict(re.findall(r'(\w+)=([^ ]+)', line))
            for line in pathlib.Path(prefix + '-' + stage + '-normal.log').read_text().splitlines()
            if line.startswith(kind + ' ') and 'warmup=false' in line]
for submit in ['563', '564']:
    print('\nSubmit', submit, 'normal throughput (ms):')
    means = []
    for stage in ['base', 'handoff']:
        records = [r for r in rows(stage, 'sequence_submit') if r['submit'] == submit]
        if not records:
            continue
        keys = ['submit_us', 'staging_us', 'wait_us', 'tiling_us', 'refresh_us', 'writeback_us', 'other_us']
        vals = {k: statistics.mean(float(r[k]) for r in records) / 1000 for k in keys}
        means.append(vals['submit_us'])
        print(stage, ' '.join(k.replace('_us', '_ms') + '=' + format(v, '.3f') for k, v in vals.items()))
        for kind in ['sequence_tiling', 'sequence_other']:
            details = [r for r in rows(stage, kind) if r['submit'] == submit]
            print(' ', kind, ' '.join(k.replace('_us', '_ms') + '=' + format(statistics.mean(float(r[k]) for r in details) / 1000, '.3f')
                                    for k in details[0] if k.endswith('_us')),
                  'handoffs=' + format(statistics.mean(float(r.get('depth_handoffs', 0)) for r in details), '.1f'))
    if len(means) == 2:
        print('change_ms=' + format(means[1] - means[0], '.3f'),
              'change_percent=' + format((means[1] / means[0] - 1) * 100, '.2f'))
print('\nBaseline keeps both R5 shader optimizations. Candidate only defers the depth-only -> read-only handoff.')
print('Both arms include the same vector alignment guard and named CPU timers.')
print('One timestamp window follows the candidate throughput pass; it is excluded from throughput means.')
print('Gate and publication details:', prefix + '-public-gpu.log', prefix + '-handoff-timestamps.log')
PY
