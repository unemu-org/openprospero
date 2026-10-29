# S27.2 — one-pad HID state, first slice

2026-10-29 · `op-hdt.4` · branch `s27/pad-state`.

This is target personality code extending [T2 HID](t2-hid.md), following task 2
in [S27](s27-virtual-pad.md#proposed-implementation-tasks-and-acceptance-gates).
It supplies exact-jail authored state and the reached idle/privilege controls.
It does **not** establish the full task-2 acceptance gate: the original
`libScePad` raw sample/registration mapping is still unsourced. No report,
physical-device identity, USB transport enum or Mbus event has been guessed.

Changed files:

* State/ABI/lifecycle: `kernel/sys/compat/sce/sce_hid.c`, `sce_hid.h`, and
  `sce_dynlib.c` (image-detach hook); `contracts/orbis/devices.toml`.
* Production-handler tests: `tests/orbis/host/hid.c`, `hid_shim.h`, new
  `hid_state_cases.h`, and `tests/orbis/test_hid.py`. The existing lifecycle
  harness doubles in `test_namedobj.py` and `test_dmem_lifecycle.py` include
  the new detach call.
* Guest tests: `tests/orbis/images/hid.c`, `hid_native.c`, new `hid_pad.c`,
  new `tests/orbis/kmod/hid_state_test.c` and `hid_state_guest.sh`;
  `tests/orbis/build.py` and `run.py` stage and require them.
* Bounded observer: `tests/orbis/pad_trace.py` and `test_pad_trace.py` retain
  command-specific control scalars and copy extents in the JSON summary.
* Evidence, assumptions and proposed architecture text: this research note.

## Evidence and newly admitted transports

The locked OrbAtlas inventory is still
`orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, selected as in S27's
source ledger, especially A-P `kernel.calls.found[at=0x60b1/0x5f7b]`.
It identifies commands/callsites, not a complete nested report. Device contract
records retain `read:` references for the layouts it does not establish.

Read-only local inspection of the supplied **11.00 userspace** wrappers adds
these layout descriptions, in our own words:

| Wrapper / callsite | Established transport | Remaining interpretation |
|---|---|---|
| Pad `+0x6070`, ioctl `+0x60b1` | `0x8010480f`: nested pointer at outer +0, public u32 selector at +8; outer +12 is uninitialized padding. Wrapper initializes and returns an eight-byte result behind the pointer. | Result units and absent-pad behavior on retail remain OPEN. |
| Pad `+0x5f40`, ioctl `+0x5f7b` | `0x80084809`: u32 selector 3 at +0 and zero-extended public byte at +4. No PID, device handle or nested pointer. | Privilege levels and retail authorization remain OPEN. |
| Keyboard `+0x1550`, ioctl `+0x158b` | Same privilege transport, selector 1. | No keyboard device/input is implemented. |

The Pad and Keyboard SHA-256 fingerprints were checked locally and match the
[S27 source ledger](s27-virtual-pad.md#source-ledger) and
[T2 HID fingerprints](t2-hid.md#input-fingerprints), respectively. This was
userspace wrapper inspection only; no retail kernel was read or searched.
No Sony bytes, listings, report data or captures are included here.

**READ caller corroboration:** resolving the verified idle import through its
PLT relocation identifies ShellCore callsites `+0x4477ec`, `+0x447f01`,
`+0x585b91` and ShellUI `+0x8eeff`. Each passes selector 3. ShellCore compares
the returned counter with 999999; ShellUI compares it with 600000001. These
constants constrain callers but do not independently measure counter units.
Only selector 3 is admitted by this slice; other selectors remain unsourced.
ShellUI's verified Pad privilege import is called at `+0x669f` with level 1
and `+0x66d4` with level 0. These establish constructed caller forms, while their
interception meaning and retail authorization remain assumptions.

The owner's 2026-10-29 installed-title observations are scoped by the
[probe's measured-results section](../../tests/experiments/s27_pad_probe/README.md#owner-measurement-and-orbatlas-ingestion-proposal-2026-10-29).
The measured candidate PS/cross/circle/D-pad masks, under the SDK public-layout
hypothesis, name internal authored button state. They are **not** a raw HID
layout. Connected/count 1/1 and public `scePadRead(count=1)` returning current
state after a pause do not establish a raw queue ABI. The battery refusal
(key 0, subtype 1, title errno 1) is reproduced for title profiles; it does not
establish system-caller permissions or valid-key output. These observations
have not been falsely relabelled as ingested OrbAtlas hardware records.

S24 `s27-obs-r3` is VM evidence: repeated idle ENOTTY in ShellCore/ShellUI,
two privilege ENOTTY in ShellUI and successful SysCore focus. It establishes
reachability, not retail success values. No new S24 or console observation
is claimed by this change.

## State and lifecycle policy

`kernel/sys/compat/sce/sce_hid.{c,h}` owns one logical button-only pad per
**exact** prison through the existing jail OSD mechanism. Initial state is
absent, buttons released, sequence/generation zero. `sce_hid_pad_set()` accepts
only the measured button subset. A changed state appends one atomic snapshot
with guest monotonic microseconds, sequence and connection generation.
Unchanged snapshots do not reset idle or consume history. Detach requires
released buttons, publishes neutral absence, and reconnect increments the
generation. Sequence, generation and handle counters fail `EOVERFLOW` before
wrapping. No analog/motion/touch neutral constants, physical key, serial,
battery level, capabilities or wired-transport value are invented.

The exported kernel-only API opens/closes clients, reads latest state or
history, and sets attachment/buttons. Callers hold the exact prison alive for
the entire client lifetime, hold a module dependency/reference, and authorize
their session before calling. It takes kernel buffers only. No host feed,
userspace injection ioctl, sysctl, protocol or service process is added.

**ASSUMED bounds and recovery:** 64 live clients per jail (`EMFILE` beyond it),
64 shared transition records and an independent cursor per client. Late
clients can read current state; consumers never drain each other's edges.
Latest reads do not consume history. Empty history is `EAGAIN`. An overrun
returns `EOVERFLOW` without modifying output, then the next history read
returns the latest state. A subsequent detach/neutral snapshot repairs held
buttons; overflow is explicit, not a promise of lossless PS delivery. Internal
history is not an implementation of `scePadRead`/`scePadReadHistory`.

Handles are kernel-only and unique across all exact jails for the module's
lifetime. A stale or foreign-jail handle is `EBADF`; freed slots never revive
the old handle. A client handle denotes a subscription, not a Sony physical
pad handle: it survives pad detach so it can observe absence and reconnect.
Device-generation handle semantics remain unimplemented until sourced.

Each HID open owns one such client, pins its prison, and records its image's
`sce_proc` identity. Every driver entry still checks the Orbis sysvec and
originating prison (`EPERM` / `EXDEV`, `POLLERR` for poll). A descriptor used
by a different image/process is `EBADF`; a fork child opens its own client.
The `sce_proc_free()` path calls `sce_hid_detach()` before releasing image
state on exit/exec. This invalidates handles/cursors and privileges even when
an fd survives through inheritance, while its cdevpriv still pins the module
and prison until final close. A new image cannot regain authority through PID
reuse. Last close removes its subscription, not the jail's controller state.
Focus lists retain the T2 explicit-replacement/jail-lifetime policy.

The global file/handle mutex precedes devfs iteration and domain locking.
Domain lookup briefly uses the prison mutex; creation allocates before taking
it. A lookup on an existing client's prison never allocates. Sample publication
and read use one domain mutex, all user copies occur outside mutexes, and no process pointer
is retained in jail state. Live files' borrowed owner pointers are cleared
before their image can be freed; a file already unlinked by final close needs
no further owner access in its pending destructor. OSD destruction removes
state without numeric jail-id caches or parent-jail inheritance.

**ADR-010 reuse check:** HID now uses FreeBSD's `devfs_foreach_cdevpriv()` in
`sys/fs/devfs/devfs_vnops.c` for inheritance, privilege propagation and image
detach; the private open-file registry is removed. Registration can allocate
with `M_WAITOK`, so it runs outside our mutex with the file's owner still NULL.
Owner publication and inheritance then run together under `sce_hid_lock`;
other opens/updates skip pending files and compare both owner and exact prison.
Iterator callbacks run under `cdevpriv_mtx` and take only existing domain locks,
with no allocations or user copies. Devfs unlinks a final-close entry and drops
its mutex before invoking the destructor, avoiding the reverse lock order.
An entry already unlinked during image teardown only releases its pinned
client/prison/module references in that destructor; it never dereferences the
borrowed owner. Host regressions interleave privilege updates and sibling opens
with registration, check exact-jail and last-close isolation, and detach the
image between devfs unlink and destruction.

## Ioctl policy and explicit assumptions

The new records and their provenance are in
[`contracts/orbis/devices.toml`](../../contracts/orbis/devices.toml).

* **Idle, `0x8010480f`:** selector 3 only; others `EINVAL`, padding ignored.
  No pad is `ENODEV` with untouched nested memory. With an attached pad, copy
  exactly one u64, returning `EFAULT` on a bad nested pointer. **ASSUMED:**
  elapsed guest monotonic microseconds since attachment or the last changed
  button snapshot, including release. The units/reset rule are chosen to
  supply a bounded, time-dependent idle model, not a measured retail counter.
  Duplicate neutral states do not perpetually reset it. The wrapper's
  initialized zero is not treated as evidence for unconditional zero success.
* **Privilege, `0x80084809`:** sourced selectors 1 and 3; **ASSUMED** boolean
  levels 0/1 only. Other selectors/levels are `EINVAL`, preserving refusal of
  unadmitted forms. Only an existing system authinfo profile may set them
  (title `EPERM`), preventing a title from self-authorizing interception.
  State is shared across the same image's live HID clients, inherited by its
  new opens, and clears on last client close or image detach. It changes no
  credentials, never upgrades a title, and grants no input-routing bypass.
  Actual interception/arbitration is not established while raw input remains
  unsupported; success means the admitted control state was retained.
* **Focus, `0x80184808`:** the sourced T2 layouts/selectors remain, with the
  same bounded atomic lists and validation. **ASSUMED:** only existing system
  profiles may replace/clear global routing state; titles get `EPERM`.
  Malformed nested input still gives `EINVAL`/`EFAULT` before changing state.
  Retail PID cleanup, selector relationships and input arbitration remain OPEN.
* **Battery, `0x8010480c`:** the measured title key-0/subtype-1 refusal is
  `EPERM`, without copying output. Other forms and the other admitted physical
  getters retain **ASSUMED** `ENODEV`, even with an internal pad attached,
  because no valid raw physical key or full metadata layout is admitted.

All other full command identities retain `ENOTTY` and the existing bounded
diagnostics. In particular `0x800c4802`, `0x80084803`, `0x80204829`,
`0x80104823`, `0x8030482e`, information/version/transport queries, outputs and
virtual-device injection remain unsupported. The public 120-byte extent does
not authorize any of their nested writes. Stream reads/poll/mmap keep the T2
empty-stream/refusal behavior; internal state changes do not invent stream
records or readiness events. Mbus discovery/routing is task 3,
and the host input feed is `op-hdt.7`, outside this slice.

## Tests and review

Host tests execute the production driver, shared logger and limiter under
ASan/UBSan, and compile against real FreeBSD headers. They cover no-pad state,
attachment, PS down/up, independent and late clients, exact history-capacity
boundaries and overflow recovery, stale/cross-jail handles, bounded clients,
close/exec invalidation, focus/privilege validation/authorization, idle time
and exact nested output guards, copy faults, jail recreation, load/open failure
unwind, counter exhaustion, concurrent producers/readers, empty stream waits
and diagnostic saturation. The shim rejects user copies and sleeping
allocations while a driver mutex is held.

The shared API cases also compile into **test-only** `hid_state_test.ko`.
`hid_state_guest.sh` creates two temporary test jails for those cases and a
third jail rooted at the existing test Sony tree for actual ioctl/exec tests.
The KLD authors neutral attachment only in that third jail, holds it while
`hid_pad` runs, and neutralizes/detaches on unload. It never binds the real
Sony session and exposes no feed endpoint. The guest checks exact eight-byte
idle writes, nested/outer faults, independent opens, no privilege gain, close
retention, surviving fds across Sony exec and native exec, plus the existing
no-pad, battery, malformed-focus and interruptible-read cases. Build and
runner staging include the KLD, scripts and images; this is part of the `hid`
group, not an optional untracked harness.

Full original-library report consumption, Mbus delivery and the
unchanged setup page transition remain explicit acceptance dependencies.

Validation, with artifacts under `/private/tmp/s27-hid-state`:

* Full Orbis host suite: **770 tests, OK, 10 skipped** (118.8 s),
  `orbis-host-tests.log`. After adding concurrent API readers/producers and
  counter-exhaustion assertions, the focused HID suite passed **6 tests**
  again. The updated runner's own suite passed **38 tests**.
* Contract suite: **117 tests, OK**, `contracts-tests.log`.
  `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls,
  39 structs. `git diff --check`: **PASS**.
* Reused existing real kernel build flags and generated headers to compile
  **all 64 module sources** and link `module/orbis.ko`, entirely in scratch.
  Compile commands are retained in `module/compile.json`. No build wrapper
  or FreeBSD patch application was run; this is not a full kernel build/gate.
* Focused VM: `IMAGE=/private/tmp/s27-hid-state/openprospero.raw
  QEMU=/private/tmp/s27-hid-state/qemu-offline.py TMPDIR=/private/tmp
  python3 tests/orbis/run.py --out /private/tmp/s27-hid-state/run
  --no-build --no-image --only hid`: **10/10 PASS**, exit **5** (intentional
  PARTIAL, not a merge gate), `vm-run.log`, `run/results.log`,
  `run/console.log`, `run/coverage.json`. Private scratch staging reused the
  existing base stage with preserved internal hardlinks, installed the fresh
  module/probes/KLD/dispatch plan, and built a new disk with makefs/mkimg.
  QEMU ran without networking. The real guest KLD/API, nested ioctl copies,
  Sony/native exec, no-pad read waits/EINTR, and cleanup all passed. Clean
  shutdown completed. No Sony service or console run is claimed.

## Review follow-up — 2026-10-29

The bounded observer now decodes the idle pointer at +0, selector at +8 and
successful eight-byte counter copyout, plus privilege selector at +0 and level
byte at +4. `hid_controls` correlates selector/count/level with full commands
and syscall results; absent observations stay `unavailable`. These scalars
remain bounded evidence even when the uncapped aggregation tail is complete.
`copy_counts` retains device, command, direction, outer/nested classification,
individual extent and error, preferring aggregates without adding raw counts.
`copy_attempt_counts` separately preserves entry extents with error unavailable;
an unobserved completion is never treated as success. Equal total bytes no
longer hide eight/eight versus four/twelve-byte idle writes. The devfs reuse
and lifetime reasoning is recorded above.

Offline validation used `/opt/homebrew/bin/python3.14` (the system Python 3.9
lacks `tomllib`), with logs under `/private/tmp/s27-hid-state/`:

* From `tests/orbis`, `-m unittest test_pad_trace.py test_syscore_trace.py
  test_hid.py`: **43 tests, OK**, `review-focused-tests.log`.
* From `tests/orbis`, `-m unittest discover -p 'test_*.py'`: **777 tests,
  OK, 10 skipped**, 113.4 s, `review-orbis-host-tests.log`.
* Direct scratch compile using the existing saved kernel flags and generated
  headers: **all 64 module sources compiled and `module/orbis.ko` linked**,
  `review-module-build.log`, with commands retained in `module/compile.json`.
* `git diff --check`: **PASS**. The supervisor's `tests/experiments/host`
  change is untouched. No new VM/DTrace runtime, console or network observation
  is claimed by this follow-up; the earlier VM result predates the devfs change.

The follow-up `bd update op-hdt.4 --append-notes ...` also failed with the
shared Dolt `openat LOCK: operation not permitted`; no bead update is asserted.

## Proposed chapter 07 amendment

For the supervisor to apply; architecture and ADR files are unchanged:

> The Orbis HID device retains one logical controller's button state within
> each exact jail, initially absent. A kernel-only producer API publishes
> neutral/attach/detach and bounded transition history with independent
> clients; there is no host input feed yet. HID opens are bound to their
> process image and originating prison, with close/exec/exit invalidation.
> Reached idle queries use that state; privilege and focus updates require
> an existing system profile. Transports are READ from 11.00 userspace;
> idle units, authorization, bounds and overflow recovery are documented
> assumptions. Unsupported raw report, metadata and discovery contracts
> remain errors until sourced. The original services retain user routing;
> this slice does not yet make libScePad consume authored button samples.

## Supervisor handoff

Beads `prime`, `show op-hdt.4` and `update op-hdt.4 --claim` were attempted.
The workspace gate and shared Dolt database refused their external lock files
with `operation not permitted` (`openat LOCK` for Dolt). No claim/update/closure
or remote synchronization is asserted. No commit or push was made. No console
or network was contacted; QEMU's network devices are removed for the local run.

Before merge, run the mandatory `tools/check.sh all` in the supervisor's normal
build environment, including the updated `hid` group and required title check.
This worker deliberately does not run the wrapper that can apply patches to
`freebsd-src`; its direct scratch build reuses existing generated headers.
Then run a 300-second bounded S24 observation with the rebuilt module and
`pad_trace.py`. In `pad-ipmi-summary.json`, full command `0x8010480f` with Pad
selector 3 must no longer return `ENOTTY`: the default absent state returns
`ENODEV`; a test-authorized attached pad returns the sourced-width idle result.
Check `0x80084809` separately for admitted selectors/levels, SysCore focus
success, counts/copy results and drops, and any newly reached unsupported
forms. A missing valid selector is an evidence gap, not permission to accept
arbitrary selectors. Remaining Mbus ENOENT belongs to task 3.

Do not mark the full task-2 done-when achieved until the raw registration,
report/selector/count and physical-device contracts are sourced and original
`libScePad` actually consumes authored state. The known console masks and public
extent alone cannot establish that gate. The raw mapping/metadata, PS routing
predicate and Mbus readiness/record questions remain with `op-hdt.3` and the
subsequent implementation slices.
