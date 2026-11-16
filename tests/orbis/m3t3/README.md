# S32 M3t-3 packet H: observer and verdict

2026-11-07; base `f4cf97f4`, branch `spike/s32-m3t3`. Changes stay in
`tests/orbis`. No commit, kernel/runtime edit, pin/base-patch edit, kernel or
guest build, VM, D compilation, or live measurement was performed. Host tests
use Python 3.14.7 first on PATH. The kernel/runtime reviewer can continue
independently. Beads `prime`/`ready` failed with `openat LOCK: operation not
permitted`; attach this handoff to the existing packet from a writable session.

Validation: all **134 host tests passed** in the command below under Python
3.14.7; the **15 observer tests** also passed after the final seal checks.
`git diff --check` and shell syntax validation passed. The installed SDK now
satisfies the public rung's actual import prerequisites. This does not establish
original-library or FreeBSD D/VM acceptance.

## Capture and verdict

`m3t3_observer.py` consumes a new `m3t3` v1 stream. Existing `m3` and `m3t2`
grammars, captures, decoders and their versions remain unchanged. A capture
contains `M3T3-CAPTURE 1 <JSON>`, `m3t3 1 <JSON>` event rows, fixed metric
`M3T3-AGG 1 <JSON>` rows, and one `M3T3-END 1 <JSON>` seal. Duplicate JSON
fields, unknown fields, wrong identities, diagnostics, drops, missing rows,
ordinal holes, missing aggregate metrics, missing deaths, and partial trailers
are errors. Fixture output is hex-encoded ASCII in the seal and cannot supply
causal evidence. No byte/address payload enters public verdicts.

Each event has PID, process birth, exec-image generation, TID, per-thread
ordinal, measurement timestamp, kind, payload and explicit predecessor IDs.
Graph ordering uses only those edges and ordinals. Child creation captures an
edge in the parent; every descendant event carries that creation edge. Actual
`proc:::exec-success` seals the old image and enters a new image namespace.
Old-image publication after replacement, inherited approvals, token reuse and
duplicate child/results are rejected. PID, TID, kernel image epoch,
registration generation, runtime slot and saved-continuation ID are distinct.
K's CHILD_BOOTSTRAP constructor probe executes in the parent before native
`proc:::create`. It is captured as a distinct `bootstrap` record and linked
to that creation, rather than attributed to the parent's kernel-image epoch.

`observer.py` generates checked-in `observer.d`. Persistent scalar, associative,
thread-local and clause-local variables are declared before their uses, with
typed associative keys. Host tests verify generation, declarations and the
kernel provider allowlist. Producers are K's `lifecycle-state/native`, N's
`m3t3-notify`, existing validated/gated `m3-runtime` REPORT12–17, and native
`proc` events. No pid provider, USDT, symbol attachment, libproc, or ungated
runtime pointer reading is used. Authored companion captures retain complete
1280-byte immutable634 observations with admission/ready/copy causal edges.
The original full stress leg uses fixed-cardinality count aggregates for
suspend/checkpoint/host/report/LWP events rather than per-event context dumps.
Aggregates cannot prove a particular wait, guard, worker or held request.

The decoder also defines rich lifecycle records for the reviewed future gated
REPORT bridge. Synthetic tests check member snapshots/lease release,
guard release, join/product disposal, zero owners/tokens/builds before ARM,
one-use approval/consume, independent reconstruction before FINISH, and one
completion import. These records are **not produced by the current capture**.
R's `orbis_xlate_m3t3_runtime` function is a private Rust symbol site, not a
kernel SDT/gated REPORT channel. Attaching a forbidden userspace provider does
not fill that gap. No new REPORT number or production behavior is introduced.

At pin `5a04b74`, `Vm::shutdown` (**xj-ir6.3**) and explicit vCPU IDs /
allocator seed-forward (**xj-ir6.20**) are available through R's real adapter.
Shutdown/join, interpreter reset, independent parent/child reconstruction,
secondary-caller identity and renewed thread creation after repeated reset are
**required** cells, with no pin exemption. Missing causal evidence remains
**NOT EXERCISED**, and cannot earn PASS from API availability or host tests.
Actual compiled/chain/region/helper/REP, guard/background-worker, host
libthr/jemalloc and original wait/debugger evidence also remain required.
Invalid captures/assertions/cleanup are FAIL; missing staging/identity
prerequisites are BLOCKED. Replay success is host decoder validation only.

`run.py --only m3t3` plans raw fixtures before the public rung and the original
`thread_suspend full`, each native before interpreter. Separate `busy`,
translated `refusals` and `unselected` legs retain F's argument contract. The
wrapper explicitly sets `debug.sce_xlate.exec_strict=1` and restores the previous
value, so refusal checks do not depend on amd64's native default.
With a bound private manifest, translated interpreter copying/reset legs now
launch alongside native calibration and refusal legs. They remain failing
required checks until their runtime causal evidence is captured.
Required controlled injection cells are explicitly NOT EXERCISED, not executed
without their stimulus. All original source assertions and repetition counts
remain untouched. The required full matrix stays red until its producer gaps
are resolved; optional daemon entry is outside the automatic matrix.

## Native ownership and resources

`m3t3_reaper.c` is a native prison0 fixture. It acquires
`PROC_REAP_ACQUIRE` before creating the root, writes its PID, waits for observer
readiness, then launches `jexec`. Native WNOHANG wait observes the real root
status, including child reconstruction exit70 and signal death. On cancellation,
timeout or root exit with survivors it uses `PROC_REAP_KILL` and reaps adopted
descendants, including stopped/detached children. Forced cleanup, residual
descendants, a watchdog, failed knob restoration or failed tracer flush is
FAIL. No translated signal handler, translated cleanup helper or translated
fork can authorize or enforce cleanup. A native FreeBSD `timeout` additionally
bounds the owner and capture shell. Sampler and flush timers kill and wait for
their own sleep children.

Sampling records tree-summed RSS KiB, native LWP and descriptor peaks, sample
count, reaped count and residual descendants. These are sampled maxima, not
exact peaks, a memory-leak proof, or a new retail performance threshold. Real
old-engine/slot/worker resource conservation still needs the missing R bridge.
Capture source/pin/fixture/observer/artifact identities are bound before VM
execution; guest commands verify staged fixture and observer/reaper hashes.
Headers record actual guest kernel/module/runtime file hashes. V must bind
these to its loaded build provenance; hashing a module file alone does not
prove which bytes an earlier boot loaded. All raw capture/ABI metadata stays
in the existing private result channel and mode0600 xlate detail log.

## Public fork export finding

Read only orbdata metadata, not Sony binaries or retail kernel material.
Pinned facts are `contracts/orbdata.lock` (`f35563c2bf5f`),
`contracts/orbis/syscalls.toml` syscall2, and orbdata
`measured/ps4/libkernel/{core,kernel}.json`. Export names/history are the already
cited `external/ps4libdoc/system/common/lib/libkernel{,_sys,_web}.sprx.json`.
The supplementary `measured/ps4/libkernel/identity.json` inventory at orbdata
`69c9082c4bf10111e34c7a49dd13c5b01fd28f71` identifies the exact same title
library image as the pinned stub facts. `m3t3_orbdata.py` checks that equality
and the atfork anchor before deriving a private relocation delta. Identity
inventory did not yet exist at the older contracts pin; its separate revision
and every input hash are retained, rather than attributed to that older pin.

| Interface | PS4 11.00 title libkernel finding |
|---|---|
| `fork` (`cjt-4ySmYTs`) | Not a title export; pinned core marks `only_in: libkernel_sys.sprx`. Historical title ps4libdoc row ends at 3.70. |
| `vfork` (`9jJTRrWCWK0`) | Same system-only finding; title historical row ends at 3.70. |
| `rfork` | No public title entry under that name. |
| `rfork_thread` (`bSDxEpGzmUE`) | Public title entry reaching251; distinct stack/function interface, not a copying-fork wrapper. Unsupported RFMEM stays refused. |
| `pthread_atfork` (`U9t5kJAWPnA`), `scePthreadAtfork` (`i1kREW2pchs`) | Both public title entries. Registration is distinct from fork dispatch. |
| Generic `syscall` (`W0Aa+HAwN6U`) | No current title export; historical title row ends at3.70. |
| Syscall2 stub | Exists in title libkernel, without a public export, as the contract already states. |

The public fixture now imports only actual title APIs. `sceKernelGetModuleList`
and `sceKernelDlsym` locate the original `pthread_atfork` implementation; the
image-bound private delta locates libkernel's own fork stub. Authored assembly
calls that stub and preserves its carry result. No offset, Sony instruction,
stub bytes or binary is added to the repository, and no export is invented.
The private plan validates the exact staged title `libkernel.sprx`, never a
replacement `libkernel_sys`. The SDK prerequisite no longer demands an
unavailable public `fork` import.

The route is explicitly `RAW_LIBKERNEL_STUB_NO_PUBLIC_FORK`. It tests original
library atfork registration, allocation/TLS/thread activity and twelve copying
fork rounds. Registered callbacks must remain uninvoked on this raw route;
they are never dispatched by the fixture. **Public wrapper callback dispatch
remains NOT EXERCISED**. This corrects F's assumption of a public fork wrapper;
host callback mocks cannot substitute for that missing public entry.

## Supervisor V commands (not executed by H)

Run serially from the repository root, using the supervisor's existing pinned
SDK, firmware, backend and build environment. Keep the private directory
outside the checkout. Resolve kernel/runtime review first, and retain the
two-repair-cycle ledger. This sequence intentionally exposes red required cells.

```sh
export PATH="/Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin:$PATH"
export PYTHONDONTWRITEBYTECODE=1
python3 --version
(cd tests/orbis && python3 -m unittest -v \
  test_m3t3_observer test_m3t3_fixtures test_m3t2_fixtures test_m3t1_fixtures \
  test_m3t2_observer test_xi_decode test_selection test_run)

umask 077
export V=/Volumes/Dane/orbkit-dev/private/s32/m3t3-V
mkdir -p "$V"
git rev-parse HEAD > "$V/revision.txt"
git diff --binary HEAD > "$V/worktree.patch"
shasum -a 256 tests/orbis/m3t3/* tests/orbis/m3t3_*.py \
  tests/orbis/images/m3t3_reaper.c tests/orbis/images/xlate_fork_public* \
  tests/orbis/build.py tests/orbis/run.py > "$V/hashes.txt"
python3 tests/orbis/m3t3_orbdata.py \
  /Users/mikolajmikolajczyk/src/orbkit-dev/orbdata --out "$V/public.json"

# Supervisor build and staging, one heavy job at a time. Kernel/runtime
# build provenance must match the just-reviewed integration and accepted pin.
tools/check.sh kernel
OP_TITLE_REQUIRED=1 python3 tests/orbis/run.py --out "$V" --only m3t3 --prepare-only
python3 tests/orbis/m3t3_observer.py --out "$V" --public-plan "$V/public.json"
OP_TITLE_REQUIRED=1 python3 tests/orbis/run.py --out "$V" --only m3t3 \
  --no-build --m3t3-manifest "$V/m3t3-evidence.json"

# Retained regressions and final gate; required NOT EXERCISED cells stay red.
OP_TITLE_REQUIRED=1 tools/check.sh orbis --only thread_suspend --only xlate --only m3t2
M3T3_MANIFEST="$V/m3t3-evidence.json" OP_TITLE_REQUIRED=1 tools/check.sh all
```

`tools/check.sh kernel` normally returns5 for a successful partial gate; inspect
the report before continuing. Re-run `prepare` after changing sources or
artifacts. Do not use an old image via `--no-image` for a newly staged private
delta. Validate D/CTF/probe availability in FreeBSD before interpreting a
capture; `-Z` is not evidence that a missing probe fired. Final acceptance also
requires the exact native/interpreter/compiled original matrix, live path and
guard/worker witnesses, controlled failure/kill/STOP+KILL cases, and all existing
regressions. There is no native fallback for a missing translated witness.
