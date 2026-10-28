#!/bin/sh
# Shared-file RAM in both controls; public gates, normal throughput, one GPU trace.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
: "${OPGPU_PRIVATE_DIR:=/Volumes/Dane/orbkit-dev/private}"
: "${OPGPU_BENCH_DIR:=$OPGPU_PRIVATE_DIR/bench}"
: "${OPGPU_CAPTURE_DIR:=$OPGPU_PRIVATE_DIR/t5-capture-r25/runs/capture-r25/opgpu-ibs}"
: "${OPGPU_SEQUENCE_DIR:=$OPGPU_CAPTURE_DIR}"
: "${OPGPU_HOST_IMPORT_PREFIX:=$OPGPU_BENCH_DIR/t5-host-import}"
: "${OPGPU_SEQUENCE_WINDOWS:=5}"
prefix="$OPGPU_HOST_IMPORT_PREFIX"
: "${OPGPU_HOST_IMPORT_SOURCE:=$prefix-source}"
source="$OPGPU_HOST_IMPORT_SOURCE"
export OPGPU_CAPTURE_DIR OPGPU_SEQUENCE_DIR OPGPU_PRIVATE_DIR OPGPU_BENCH_DIR
mkdir -p -- "$(dirname -- "$prefix")" "$(dirname -- "$source")"
python3 - "$root" "$source" <<'PY'
import hashlib,io,pathlib,shutil,subprocess,sys,tarfile
root,out=map(pathlib.Path,sys.argv[1:])
def git(*args):return subprocess.check_output(['git','-C',str(root),*args])
changes=git('diff','--binary','HEAD','--','graphics')
untracked=git('ls-files','--others','--exclude-standard','--','graphics').decode().splitlines()
fingerprint=hashlib.sha256(git('rev-parse','HEAD')+changes)
for name in sorted(untracked):
 src=root/name
 if src.is_file():fingerprint.update(name.encode());fingerprint.update(src.read_bytes())
fingerprint=fingerprint.hexdigest()
if out.exists():
 if not (out/'source-files.sha256').exists():raise SystemExit('Incomplete snapshot: choose another OPGPU_HOST_IMPORT_PREFIX.')
 if not (out/'source-input.sha256').exists() or (out/'source-input.sha256').read_text()!=fingerprint:
  raise SystemExit('Working tree differs from the immutable snapshot. Choose a fresh OPGPU_HOST_IMPORT_PREFIX.')
 print('Reusing immutable snapshot:',out)
else:
 out.mkdir(parents=True)
 with tarfile.open(fileobj=io.BytesIO(git('archive','HEAD','graphics'))) as archive:archive.extractall(out)
 files=git('diff','--name-only','HEAD','--','graphics').decode().splitlines()+git('ls-files','--others','--exclude-standard','--','graphics').decode().splitlines()
 for name in files:
  src,dst=root/name,out/name
  if src.is_file():dst.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(src,dst)
  elif dst.exists():dst.unlink()
 (out/'source-files.sha256').write_text(''.join(hashlib.sha256(p.read_bytes()).hexdigest()+'  '+str(p.relative_to(out))+'\n' for p in sorted((out/'graphics').rglob('*')) if p.is_file()))
 (out/'source-revision.txt').write_bytes(git('rev-parse','HEAD'))
 (out/'source-input.sha256').write_text(fingerprint)
 print('Frozen source:',out)
PY
printf 'Building renderer and compute gates\n'
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/runtime/Cargo.toml" --no-run > "$prefix-build.log" 2>&1
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/vulkan/Cargo.toml" --lib --no-run >> "$prefix-build.log" 2>&1
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/gcn-spirv/Cargo.toml" --lib --test page_walk --no-run >> "$prefix-build.log" 2>&1
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/transport/vhost/Cargo.toml" --no-run >> "$prefix-build.log" 2>&1
if [ "${OPGPU_HOST_IMPORT_BUILD_ONLY:-0}" = 1 ]; then exit 0; fi
printf 'Running all CPU runtime, Vulkan, transport and page-walk gates\n'
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/runtime/Cargo.toml" -- --nocapture > "$prefix-cpu-runtime.log" 2>&1
# Cargo's exit status gates each suite; the summaries are display only.
rg 'sparse_mirror_cpu|sparse_remap_cpu|test result:' "$prefix-cpu-runtime.log" || true
# The cache-path CPU test requires a repository ancestor of CARGO_MANIFEST_DIR.
# The frozen graphics archive has none. Run this crate's CPU tests in the source
# worktree; its GPU tests and the benchmark still use the frozen source below.
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$root/graphics/vulkan/Cargo.toml" --lib > "$prefix-cpu-vulkan.log" 2>&1
rg 'test result:' "$prefix-cpu-vulkan.log" || true
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/gcn-spirv/Cargo.toml" --lib --test page_walk --test errors > "$prefix-cpu-walk.log" 2>&1
rg 'test result:' "$prefix-cpu-walk.log" || true
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/transport/vhost/Cargo.toml" > "$prefix-cpu-transport.log" 2>&1
rg 'test result:' "$prefix-cpu-transport.log" || true
for crate in pm4 tiling drawstate surface gcn; do
 env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path "$source/graphics/$crate/Cargo.toml" > "$prefix-cpu-$crate.log" 2>&1
 rg 'test result:' "$prefix-cpu-$crate.log" || true
done
python3 -m unittest discover -s "$root/tests/orbis" -p test_syscore_explore.py > "$prefix-cpu-s24.log" 2>&1
cat "$prefix-cpu-s24.log"
python3 -m unittest discover -s "$source/graphics/runtime/tests/support" -p test_sequence_report.py > "$prefix-cpu-sequence.log" 2>&1
cat "$prefix-cpu-sequence.log"
printf 'Auditing optional current capture inventory and bounded refresh (CPU only)\n'
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/runtime/Cargo.toml" --test draws \
 -- --ignored --exact --nocapture --test-threads=1 private_capture_inventory_without_gpu \
 private_setup_layouts_validate_without_gpu private_setup_text_lines_have_paired_geometry_without_stencil \
 > "$prefix-cpu-captures.log" 2>&1
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/runtime/Cargo.toml" --lib mirror::tests::private_ \
 -- --ignored --nocapture >> "$prefix-cpu-captures.log" 2>&1
rg 'capture_inventory|SKIP|volatile mirror|test result:' "$prefix-cpu-captures.log" || true
if [ "${OPGPU_HOST_IMPORT_CPU_ONLY:-0}" = 1 ]; then exit 0; fi
printf 'Running all 16 audited heap/residency renderer gates before the full suite\n'
set -- \
 final_review_cached_heap_remap_clears_former_launch_tail \
 resident_draws_preserve_blend_refusal_fault_and_eop_boundaries \
 partial_maps_reach_pixels_and_protected_word_withholds_eop \
 bounded_mirror::bounded_mirror_full_fallback_executes_without_skipping_or_faulting \
 bounded_mirror::bounded_mirror_observes_untracked_guest_writes_between_submits \
 resolved_buffer_ranges_match_page_walk_pixels_and_publication \
 resolved_buffer_range_faults_match_page_walk_and_oob_stays_zero \
 resident_mid_submit_eop_observes_cpu_vertex_writes \
 resident_target_resize_publishes_before_reallocation_and_return \
 resident_feedback_is_retried_before_consuming_stale_target_bytes \
 resident_feedback_partial_pages_and_many_aliases_publish_before_completion \
 resident_texture_alias_is_published_before_sampling \
 resident_target_writeback_updates_admitted_root_commands \
 resident_unchanged_attachment_publication_avoids_guest_stores \
 setup_background_gpu_refresh_erases_previous_frame_content \
 setup_gpu_fault_then_valid_draw_and_flip_recovers
printf '%s\n' "$@" > "$prefix-heap-gates.txt"
if ! env -u CARGO_TARGET_DIR -u OPGPU_GPU_TIMESTAMPS RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/runtime/Cargo.toml" --test draws \
 -- --ignored --exact --nocapture --test-threads=1 "$@" > "$prefix-heap-gpu.log" 2>&1; then
 tail -n 110 "$prefix-heap-gpu.log"; exit 1
fi
rg 'test result:' "$prefix-heap-gpu.log" || true
printf 'Running compute differential and import probe\n'
if ! env -u CARGO_TARGET_DIR -u OPGPU_GPU_TIMESTAMPS RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/vulkan/Cargo.toml" --lib -- --ignored --nocapture > "$prefix-compute-gpu.log" 2>&1; then
 tail -n 90 "$prefix-compute-gpu.log"; exit 1
fi
rg 'host_import|compute differential|compute exact expansion|test result:' "$prefix-compute-gpu.log" || true
printf 'Running imported-RAM visibility, fault and exactness gates\n'
if ! env -u CARGO_TARGET_DIR -u OPGPU_GPU_TIMESTAMPS RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/runtime/Cargo.toml" --test draws host_import::private_ -- --ignored --nocapture --test-threads=1 > "$prefix-import-gpu.log" 2>&1; then
 tail -n 110 "$prefix-import-gpu.log"; exit 1
fi
rg 'host_import_gate|host_import differential|host_import fragmented|host_import_selection|host_import_fallback|test result:' "$prefix-import-gpu.log" || true
printf 'Running all public renderer GPU gates\n'
if ! env -u CARGO_TARGET_DIR -u OPGPU_GPU_TIMESTAMPS RUSTC_WRAPPER= cargo test --offline --release \
 --manifest-path "$source/graphics/runtime/Cargo.toml" --test draws -- --ignored --skip private_ > "$prefix-public-gpu.log" 2>&1; then
 tail -n 90 "$prefix-public-gpu.log"; exit 1
fi
rg 'test result:' "$prefix-public-gpu.log" || true
for mode in copy import; do
 printf '\nMeasuring %s with shared-file RAM\n' "$mode"
 disabled=0;modes=normal
 if [ "$mode" = copy ]; then disabled=1;else modes='normal timestamps';fi
 # The environment control is presence-based, so explicitly unset it for import.
 if [ "$disabled" = 1 ];then
  env -u CARGO_TARGET_DIR -u OPGPU_SEQUENCE_TRACKED -u OPGPU_CPU_TILING -u OPGPU_SEQUENCE_REQUIRE_HOST_IMPORT \
   OPGPU_DISABLE_HOST_IMPORT=1 OPGPU_SEQUENCE_SHARED_RAM=1 OPGPU_SEQUENCE_SKIP_GPU_GATES=1 \
   OPGPU_SEQUENCE_WINDOWS="$OPGPU_SEQUENCE_WINDOWS" OPGPU_SEQUENCE_MODES="$modes" OPGPU_SEQUENCE_PREFIX="$prefix-$mode" \
   sh "$source/graphics/tools/bench-sequence.sh"
 else
  env -u CARGO_TARGET_DIR -u OPGPU_SEQUENCE_TRACKED -u OPGPU_CPU_TILING -u OPGPU_DISABLE_HOST_IMPORT \
   OPGPU_SEQUENCE_SHARED_RAM=1 OPGPU_SEQUENCE_REQUIRE_HOST_IMPORT=1 OPGPU_SEQUENCE_SKIP_GPU_GATES=1 \
   OPGPU_SEQUENCE_WINDOWS="$OPGPU_SEQUENCE_WINDOWS" OPGPU_SEQUENCE_MODES="$modes" OPGPU_SEQUENCE_PREFIX="$prefix-$mode" \
   sh "$source/graphics/tools/bench-sequence.sh"
 fi
done
python3 - "$prefix" <<'PY'
import pathlib,re,statistics,sys
prefix=sys.argv[1]
def rows(mode,kind):
 return [dict(re.findall(r'(\w+)=([^ ]+)',s)) for s in pathlib.Path(prefix+'-'+mode+'-normal.log').read_text().splitlines() if s.startswith(kind+' ') and 'warmup=false' in s]
submits=sorted({r['submit'] for r in rows('copy','sequence_submit')}, key=int)
if not submits:raise SystemExit('No measured submits in copy benchmark')
if submits != sorted({r['submit'] for r in rows('import','sequence_submit')}, key=int):
 raise SystemExit('Copy/import measured different submits')
for submit in submits:
 print('\nSubmit',submit,'shared-file RAM means (ms):')
 for mode in ['copy','import']:
  data=[r for r in rows(mode,'sequence_submit') if r['submit']==submit]
  if not data:raise SystemExit('Missing measured submit '+submit)
  ms=statistics.mean(float(r['submit_us']) for r in data)/1000
  print(mode,' '.join(k.replace('_us','_ms')+'='+format(statistics.mean(float(r[k]) for r in data)/1000,'.3f') for k in ['submit_us','staging_us','wait_us','tiling_us','refresh_us','writeback_us','other_us']),
   'median_ms='+format(statistics.median(float(r['submit_us']) for r in data)/1000,'.3f'),'replay_submit_fps='+format(1000/ms,'.2f'),
   'upload_MB='+format(statistics.mean(float(r['uploaded_bytes']) for r in data)/1e6,'.3f'))
  selected=[r for r in rows(mode,'sequence_import') if r['submit']==submit]
  print(mode,'import counters:',{k:round(statistics.mean(float(r[k]) for r in selected),2) for k in selected[0] if k not in ['window','submit','warmup']})
  copied=[r for r in rows(mode,'sequence_copy') if r['submit']==submit]
  print(mode,'copy/clear MB:',{k:round(statistics.mean(float(r[k]) for r in copied)/1e6,3) for k in ['staged_bytes','mirror_uploaded_bytes','mirror_cleared_bytes','gpu_cleared_bytes','mirror_refreshed_bytes','native_checked_bytes','cpu_target_written_bytes']})
  failures=[r for r in rows(mode,'sequence_import_fallback') if r['submit']==submit]
  reasons={}
  for r in failures:
   total=reasons.setdefault(r['reason'],[0,0]);total[0]+=int(r['requests']);total[1]+=int(r['bytes'])
  print(mode,'fallback reasons (total requests, bytes):',reasons)
print('\ncopy = current implementation with imports disabled; both use untracked vhost-style shared-file RAM.')
print('Import uses an additional validated GPU publication submission; GPU wait includes those fences.')
print('These replay submit rates are not confirmed live UI fps; phase fidelity is reported against r24b by the sequence report.')
PY
