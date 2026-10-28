#!/bin/sh
# Authored compute gates and an immutable committed-R6 / copy-control / GPU trial.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
: "${OPGPU_GPU_TILING_PREFIX:=/private/tmp/t5-perf-r7}"
: "${OPGPU_SEQUENCE_WINDOWS:=5}"
prefix="$OPGPU_GPU_TILING_PREFIX"
python3 - "$root" "$prefix" <<'PY'
import hashlib,io,pathlib,shutil,subprocess,sys,tarfile
root=pathlib.Path(sys.argv[1]);prefix=sys.argv[2]
def git(*args):return subprocess.check_output(['git','-C',str(root),*args])
for stage in ['base','gpu']:
 out=pathlib.Path(prefix+'-'+stage+'-source')
 if out.exists():
  if not (out/'source-files.sha256').exists():raise SystemExit('Incomplete snapshot; choose another OPGPU_GPU_TILING_PREFIX.')
  print('Reusing immutable source snapshot:',out);continue
 out.mkdir(parents=True)
 with tarfile.open(fileobj=io.BytesIO(git('archive','HEAD','graphics'))) as archive:archive.extractall(out)
 if stage=='gpu':
  files=git('diff','--name-only','--','graphics').decode().splitlines()+git('ls-files','--others','--exclude-standard','--','graphics').decode().splitlines()
  for name in files:
   src,dst=root/name,out/name
   if src.is_file():dst.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(src,dst)
   elif dst.exists():dst.unlink()
 manifest=''.join(hashlib.sha256(p.read_bytes()).hexdigest()+'  '+str(p.relative_to(out))+'\n' for p in sorted((out/'graphics').rglob('*')) if p.is_file())
 (out/'source-files.sha256').write_text(manifest);(out/'source-revision.txt').write_bytes(git('rev-parse','HEAD'))
 print('Frozen',stage,'source:',out)
PY
for stage in base gpu; do
  printf 'Building %s\n' "$stage"
  env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
    --manifest-path "$prefix-$stage-source/graphics/runtime/Cargo.toml" --test draws --no-run \
    > "$prefix-$stage-build.log" 2>&1
done
candidate="$prefix-gpu-source"
printf 'Running compute differential gates and shared host-memory import probe\n'
if ! env -u CARGO_TARGET_DIR -u OPGPU_GPU_TIMESTAMPS RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path "$candidate/graphics/vulkan/Cargo.toml" --lib -- --ignored --nocapture \
  > "$prefix-compute-gpu.log" 2>&1; then
  tail -n 90 "$prefix-compute-gpu.log"; exit 1
fi
rg 'host_import|compute differential|compute exact expansion|test result:' "$prefix-compute-gpu.log"
printf 'Running all 56 public renderer GPU gates\n'
if ! env -u CARGO_TARGET_DIR -u OPGPU_CPU_TILING -u OPGPU_GPU_TIMESTAMPS RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path "$candidate/graphics/runtime/Cargo.toml" --test draws -- --ignored --skip private_ \
  > "$prefix-public-gpu.log" 2>&1; then
  tail -n 90 "$prefix-public-gpu.log"; exit 1
fi
rg 'test result: ok. 56 passed; 0 failed' "$prefix-public-gpu.log"
for stage in base copy_control gpu; do
 printf '\nMeasuring %s\n' "$stage"
 source="$candidate";modes=normal
 if [ "$stage" = base ]; then source="$prefix-base-source"; fi
 if [ "$stage" = gpu ]; then modes='normal timestamps'; fi
 if [ "$stage" = copy_control ]; then
  env -u CARGO_TARGET_DIR OPGPU_CPU_TILING=1 OPGPU_SEQUENCE_SKIP_GPU_GATES=1 \
   OPGPU_SEQUENCE_WINDOWS="$OPGPU_SEQUENCE_WINDOWS" OPGPU_SEQUENCE_MODES="$modes" OPGPU_SEQUENCE_PREFIX="$prefix-$stage" \
   sh "$source/graphics/tools/bench-sequence.sh"
 else
  env -u CARGO_TARGET_DIR -u OPGPU_CPU_TILING OPGPU_SEQUENCE_SKIP_GPU_GATES=1 \
   OPGPU_SEQUENCE_WINDOWS="$OPGPU_SEQUENCE_WINDOWS" OPGPU_SEQUENCE_MODES="$modes" OPGPU_SEQUENCE_PREFIX="$prefix-$stage" \
   sh "$source/graphics/tools/bench-sequence.sh"
 fi
done
python3 - "$prefix" <<'PY'
import collections,pathlib,re,statistics,sys
prefix=sys.argv[1]
def rows(stage,mode,kind):
 return [dict(re.findall(r'(\w+)=([^ ]+)',s)) for s in pathlib.Path(prefix+'-'+stage+'-'+mode+'.log').read_text().splitlines() if s.startswith(kind+' ') and 'warmup=false' in s]
for submit in ['563','564']:
 print('\nSubmit',submit,'normal means (ms):')
 for stage in ['base','copy_control','gpu']:
  data=[r for r in rows(stage,'normal','sequence_submit') if r['submit']==submit]
  if not data:continue
  print(stage,' '.join(k.replace('_us','_ms')+'='+format(statistics.mean(float(r[k]) for r in data)/1000,'.3f') for k in ['submit_us','staging_us','wait_us','tiling_us','refresh_us','writeback_us','other_us']),
        'upload_MB='+format(statistics.mean(float(r['uploaded_bytes']) for r in data)/1e6,'.3f'))
 data=[r for r in rows('gpu','timestamps','sequence_surface') if r['submit']==submit]
 if data:
  total=statistics.mean(float(r['gpu_surface_ns']) for r in data)/1e6
  print('gpu surface transforms ms='+format(total,'.3f'),'under_5ms='+str(total<5),
        ' '.join(k+'='+format(statistics.mean(float(r[k]) for r in data),'.1f') for k in ['detile_dispatches','tile_dispatches','expansion_dispatches']))
 active=None;ops=collections.defaultdict(list)
 for line in pathlib.Path(prefix+'-gpu-timestamps.log').read_text().splitlines():
  r=dict(re.findall(r'(\w+)=([^ ]+)',line))
  if line.startswith('sequence_begin '):active=r
  if r.get('phase')=='gpu_surface' and active and active.get('warmup')=='false' and active.get('submit')==submit:
   ops[r['operation']].append(float(r['gpu_ns'])/1e6)
 print('GPU transform operation totals ms:',{k:round(sum(v),3) for k,v in ops.items()})
print('\nCPU copy control uses the same compare-before-copy RAM implementation as the GPU trial.')
print('Baseline is the committed R6 source; all snapshots and raw logs are outside the repository.')
PY
