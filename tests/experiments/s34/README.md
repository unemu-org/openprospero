# S34 phase-3 prototype

This branch-only prototype uses physical write tracking scoped to submit ingress,
with harvesting deferred until an existing cache proof is consulted. Read
[the correctness argument](../../../docs/research/s34-write-tracking.md#4-implemented-prototype-and-correctness-argument)
before qualification. All commands below run from the S34 worktree. Nothing
installs over the shared QEMU checkout or production backend.

## Build and host checks

The already built QEMU is `/private/tmp/s34/qemu-build/qemu-system-aarch64`.
`build-qemu.sh` copies the locally patched, pinned QEMU checkout using rsync,
then applies only `qemu-s34.patch` in the isolated copy. Its marker prevents
accidental reuse of a source copy with a different patch. The default local
Python environment supplies QEMU's dependencies without downloads; dtc is read
from Homebrew. `QEMU_BASE`, `S34_PYTHON`, `DTC_PREFIX`, `S34_ROOT` and `JOBS`
can override those paths. S34_ROOT must remain under `/private/tmp/s34` (for
example `/private/tmp/s34/rebuild-01`). Keep the default root for the requested
artifact paths.

```sh
sh tests/experiments/s34/build-qemu.sh
sh tests/experiments/s34/check-host.sh
sh tests/experiments/s34/build-backend.sh
```

The backend script checks `/private/tmp/ddesign/cargo-ok` before **each** Cargo
invocation and every 60 seconds while absent. It runs one Cargo at a time with
`RUSTC_WRAPPER=`, `CARGO_TARGET_DIR=/private/tmp/s34/target`, and macOS
`taskpolicy -c background -d throttle` (sandbox denies nice/setpriority).
It runs transport/runtime host tests and copies the release binary to
`/private/tmp/s34/opgpu-s34`. Ignored GPU suites are the supervisor's next step.

The QEMU patch passes `git apply --check` against the shared source snapshot.
It assumes that checkout's existing vhost-user and TSO patches, not a bare
upstream tarball. `save-qemu-patch.py` is the authoring helper; build users should
apply the retained patch, not regenerate it against another source revision.

## Point the live harness at the binaries

Use a fresh tracker path for **each VM/backend pair**, including each arm and
repetition. QEMU intentionally refuses an existing file and refuses a second
backend connection. Do not reuse the old track file with a restarted process.
Only the supervisor starts the VM/GPU suites; no VM was started during this work.

For the normal arm, leave `OPGPU_TRACK_FILE` and `OPGPU_WRITE_TRACKING` unset
in both processes. Use the same patched QEMU/backend binaries to control the
binary difference. The tracker is inactive without the file environment.

For check/on, put the same absolute tracker path in both process environments:

```sh
# Example values for one fresh run. Choose a new run directory each repetition.
mkdir -p /private/tmp/s34/run-check-01
export OPGPU_TRACK_FILE=/private/tmp/s34/run-check-01/track
export QEMU=/private/tmp/s34/qemu-build/qemu-system-aarch64
export EFI_CODE=$HOME/src/orbkit-dev/qemu-aarch64-tso/share/qemu/edk2-aarch64-code.fd
export EFI_VARS=$HOME/src/orbkit-dev/qemu-aarch64-tso/share/qemu/edk2-arm-vars.fd
```

`tools/qemu/run.sh` honors **`QEMU`** directly. Preserve the existing live
harness's disk, RAM file, chardev, virtio-id, queue, CPU/TSO, firmware and VM
arguments; change its QEMU executable to that path. Explicit firmware paths
are needed because the build-tree binary has no installed firmware beside it.
A direct launch retains the usual form:

```sh
ARCH=arm64 QEMU=/private/tmp/s34/qemu-build/qemu-system-aarch64 \
    tools/qemu/run.sh EXISTING_LIVE_QEMU_ARGUMENTS
```

`EXISTING_LIVE_QEMU_ARGUMENTS` denotes the supervisor's current arguments; it
is not a new harness option. Keep its existing shared `memory-backend-file`
configuration and opgpu vhost-user device. The standard in-process virtio block
and user-net devices are accounted. Additional vhost-user/VFIO/vDPA devices
fail qualification; do not add other processes that map the RAM file.

Launch the replacement backend with its current arguments and Vulkan/GUI
loader environment. Its executable is `/private/tmp/s34/opgpu-s34`; if the
harness takes a backend executable path, use that exact path. For the current
CLI, a concrete backend launch is:

```sh
OPGPU_WRITE_TRACKING=check OPGPU_MODE=resident \
    /private/tmp/s34/opgpu-s34 vhost --draws --socket /private/tmp/s34/run-check-01/opgpu.sock
```

Point the existing QEMU opgpu chardev at that socket. This command listens for
QEMU; it does not use `--connect`. Retain the live harness's optional `--window`,
`--poll`, frames and logging options. For the on arm use `OPGPU_WRITE_TRACKING=on`
(or `1`) and a new pair of socket/tracker paths. Set `OPGPU_MODE=resident` equally
in **all three arms** if measuring retained attachments; the tracker does not
change renderer mode. Set tracking only in the backend; QEMU's enable switch
is the tracker file path.

## Qualification and measurements

First run the supervisor's public GPU differential suites in check mode, then
the authored VM stores described in the research note. Check mode retains the
old compare/conversion/upload decision and disables imported reads for the
byte oracle. It predicts reuse without trusting the prediction for output.
Require `s34_missed_writes=0`; synchronized suites must also have no
`s34_racing_difference` diagnostics. A live dirty bit observed after a differing
comparison is reported as a racing-writer candidate, not silently discarded.
Investigate every unexplained difference; the host model is not an HVF proof.

Confirm qualification after warming caches/subscriptions:

```sh
python3 tests/experiments/s34/inspect-tracker.py "$OPGPU_TRACK_FILE"
```

Require status `1`, growing harvest count, nonzero subscriptions, and faults
when authored guest stores occur. `S34 unknown:` or backend `S34 unknown for
this session:` means faithful fallback; a fallback run cannot establish the
optimization's speed. Topology mutation/reconnect is terminal unknown until a
fresh VM/backend session.

Alternate normal/check/on runs, six repetitions when budget permits. Use the
same workload and renderer settings, discard the same warmup, and report cold
start separately. Check is a correctness arm, not a speed competitor. Compare
normal versus on for actual flip interval/vblank misses and median/p95/p99
whole-frame and submit times. Correlate these with:

- `s34_harvest_us`, `s34_roundtrip_us`, dirty count and cumulative fault deltas;
- subscribed granules and real granule size from the metadata inspector;
- native texture `generation_hits`, Vulkan `write_tracking_image_hits`, texture
  uploaded bytes and GPU conversion/upload time;
- target loads, same-surface reloads, resident hits/materializations and HTILE
  refusals, plus mirror refresh/upload bytes and generation reuse;
- pending-resource joins, publication/readback costs and GPU timestamp buckets.

The tracker accumulates subscriptions. Direct imported GPU destination writes
remain enabled in `on`; checked physical destination leases prevent reuse until
ordered device completion advances the versions. `check` retains its imported-read
disabling policy for the byte oracle, but computes the same revision/history
predictions as `on` before comparing bytes. Writable QEMU MemoryRegionCache
pointers remain leased until destruction, covering delayed invalidation callbacks.

QEMU re-arms only dirty/new subscriptions. Empty re-arm sets need no vCPU barrier
or protection changes. Other re-arms retain the conservative short barrier;
Apple does not document live stale-permission completion. A new private ABI magic
(`0x533334545241434c`) rejects mixed phase-2/phase-3 binaries. Header words 8–10
add last re-arm count, barrier use and the subscription word watermark. Always
use a fresh path and both rebuilt binaries.

Keep `OPGPU_PROFILE_SYNC=1` identical across all arms to obtain per-submit lines.
`phase=submit` now reports `s34_harvests`, `s34_harvest_us` and
`s34_roundtrip_us`. The last includes socket and ledger work. Zero means this
submit did no harvest. Concurrent already admitted submits can share one; the
requesting worker is charged. Per-harvest records include re-armed pages, barrier
use, pending GPU pages and cumulative GPU completion pages. To calculate us per
submit (including skipped submits), feed only metadata matches to the summarizer:

```sh
rg 'opgpu: (phase=submit |s34_)' "$BACKEND_LOG" | \
    python3 tests/experiments/s34/summarize-harvest.py
```

Compare all contexts as well as title context 3. Do not confuse per-harvest cost
with per-submit cost or sum overlapping wait buckets. Expected, unmeasured targets:
no `s34_accounted_publication_required` fallback, writeback near tracking-off,
re-arm count proportional to dirty/new pages, no barrier on empty re-arms, and
mean QEMU harvest below 200 us per submit including skips (previously 576 us per
harvest). First recover title execute toward the old normal 32.4 ms, then require
an actual whole-frame improvement. The previous 68.6 ms minus 15.72 ms writeback
still leaves 52.88 ms: removing that bucket alone is not enough. No fps improvement
is claimed before the supervisor's matched runs. Reject a whole-frame regression.
