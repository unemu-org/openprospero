# S28: shared-client synchronous IPMI admission

Date: 2026-10-31. Implementation: `op-hdt.23`; retail correlation probe:
`op-hdt.24` (C8). Scope: `sce_ipmi.c`, operation `0x320`.

## Evidence and limits

The evidence below is reported by the owner's full
`/Volumes/Dane/orbkit-dev/private/wf-pad/brief.md`, sections 1 and 2, read for
this implementation. The captures and userspace analysis were not repeated in
this session. No retail kernel was read or analysed.

| Label | Evidence | Implication |
|---|---|---|
| **MEASURED** | title5: ShellUI's `ScePsP:InputCtrl` consumed 363 single-sample reads for 363 pad steps without errors; home2e: 219/219. Late samples are covered by aggregates after the trace budget ran out. | Delivery to ShellUI works; this is not a missing HID read. |
| **MEASURED** | HID registration operations `0x800c4802`, `0x800c480a`, `0x800c480d`, `0x80084805` occur once at 60.4 seconds. | There is no login re-registration to implement. |
| **READ** | Existing HID focus is stored but is not consulted by the read path. | A focus change does not explain discarded samples. |
| **READ / MEASURED** | `sceMbusBindDeviceWithUserId(2, 0x1dba5865)` is userspace Mbus method `0xce110004`; it returns zero at title5 trace 937037 (home2e 937621). `OWNERCHG` then reaches ShellUI (`terminal.txt:5524–5526`). | SysCore performs the bind and notifies ShellUI. No kernel pad-to-user map is missing. |
| **MEASURED** | CtrlScanner tid 100549 wakes at 937050–937051 and issues method `0xce110028` on ShellUI client KID `0x58`. Tid 100692 still has sync method `0xce11001d`, sequence 43641, in flight. At 937052, `0x320` returns errno 16 (`trace.txt:3985883`); home2e repeats this at 937641. | The connection-wide immediate `EBUSY` prevents the ownership refresh. |
| **READ** | libSceMbus holds one global client per process (`0x100b0`). libSceIpmi's synchronous invoke (`0x8d0`, `0x46c0`, `0x320`) has no lock and retries only `EINTR`. The constructor defaults `sync_count` to one (`0x11b8–0x11c6`). | The kernel must serialize shared-client callers rather than expose ordinary contention as `EBUSY`. |
| **READ** | libScePsm refresh `0x278a0` returns on its `_total=0` error; owner writes occur only on success (`0x282d0–0x28365`, device-info `+0xc8`). Its scanner goes back to waiting for an Mbus event. | A failed refresh leaves the old local device table. |
| **MEASURED / ASSUMED** | No new `ConnectedDeviceStatus` row contains the user ID. The retained owner value `0xffffffff` is **ASSUMED**: the response payload was not captured. | Stale ownership is the explanation, not a directly captured field value. |
| **MEASURED / READ** | ShellUI selects SpecificUser `0x1dba5865` for TopMenu/ContentArea (`terminal.txt:5607,5741,5754`). The mode-1 filter (`0xb6887`) accepts matching owners, owner `0xff`, or type 6. `GamePad::GetDataNative` (`0x147e60`) gates on this filter. | Successful reads can still be discarded by user selection. |
| **ASSUMED** | The scanner record's owner at `+0xb0` reaches the selector slot at `+0x40` through the copy at `0xb68e0`. | This final field-to-field link still needs userspace tracing. |
| **MEASURED** | Retail klog `retail-boot-20261030-1607/after/ps4-klog-20261030-160935.log:83–88,193–198` shows a successful `OWNERCHG` refresh and the user ID row. The brief reports no `0x80020010` in either retail klog versus 37 in the VM terminal. | Retail corroborates the expected refresh, without establishing kernel scheduling/correlation. |

The login Cross is at 936427, followed by UserService event `0x30000` at
936596 and then the bind. The home screen is ready at 950143. Home-screen
Crosses start at 980 seconds and Left/Right presses at 1500 seconds; the
900–932 second presses were still on user selection.

## Implementation policy

**ASSUMED**, authorized model (a): serialize synchronous calls on each
connection. Blocking versus concurrent execution on retail remains unknown
until `op-hdt.24`. In particular, this change does not establish a concurrent
reply token: existing `0x232` selects a delivered request by session. Even a
client configured with `sync_count > 1` executes one sync method at a time.

A connection explicitly counts its sync slot, including the reservation made
before allocation/copyin. It also counts admission sleepers; `sync_count`
bounds those sleepers (exhaustion returns `ENOSPC`). This is a **DESIGN** bound,
not a measured retail exhaustion errno. Zero configured sync capacity retains
its existing `EMSGSIZE` result. The reservation prevents two callers from
passing admission during unlocked copying. Disconnect also sees it as busy.

The waiter pins its connection generation and sleeps interruptibly on the
existing domain CV. It allocates no request, payload, or reply buffers until
admission. Signals return `EINTR` without enqueueing; `ERESTART` is translated
as before. On every wake, admission rechecks connection liveness, both
endpoints, client death, termination and disconnect state. Teardown broadcasts
release waiters with `ECONNRESET`; calls entering an already disconnected or
terminated endpoint retain `ENOTCONN`. A waiter never reconnects implicitly.

Every sync request records its caller TID. Only that TID, with the same kind
and packed wire bytes, may claim a retained request. Pointer addresses and
cookies remain excluded from retry identity. A different thread with identical
bytes waits for a fresh invocation; it cannot consume the original reply.
Same-thread incompatible retries retain `EBUSY`.

**ASSUMED abandonment policy:** an idle retained request starts a one-second
monotonic grace period when its invoke returns after interruption or copy
fault. A competing waiter is released with `ECONNRESET` if that grace expires.
Spurious wakes do not extend the deadline. This also bounds waiters when the
owner exits after leaving a retained request; no native thread pointer, TID
lookup, polling worker or exit hook is needed. This is not a timeout for a
normally executing method. An active same-thread retry can continue waiting
for its actual response.

The retained call is deliberately not recycled after the grace expires. A
late session-only reply could otherwise be attached to a later invocation.
The original owner can still recover its result; endpoint/process teardown
reclaims it. Other callers may continue receiving the bounded error until
recovery or teardown. This safe failure policy and the grace duration are
provisional pending C8; they are not evidence of retail thread-exit behavior.

Async admission, callback and retrieval behavior are unchanged. Disconnect
`0x310` with a pending sync request remains `EBUSY`, as measured by
`t2-ipmi-step7` case 16. No HID/Mbus owner values or harness behavior are
fabricated. The optional LoginMgr HID ioctls are outside this change.

## Validation

Host tests execute production `sce_ipmi.c` with the existing checked mutex,
CV, allocation and copy doubles. Added coverage exercises two TIDs sharing a
client, no request allocation while waiting, signal/retry without duplicate
execution, teardown by session deletion, peer/client exit and termination,
identical wire bytes from another TID, owner retry, retained-owner exit and
abandonment after interruption/copy fault, configured admission bounds, and
reservation rollback. Existing disconnect-pending `EBUSY` and retained retry
checks remain enabled. Host tests are not retail policy measurements or a
FreeBSD VM execution.

Results on 2026-10-31:

- IPMI host suite: **82 passed**, including all new cases and the existing
  disconnect-while-pending regression.
- Complete Orbis host discovery: **914 run, OK, 10 skipped**. The initial run
  exposed a pre-existing EVF fixture error: it injected `bool title` even
  though the shared IPMI shim already supplied that field. Removing that
  duplicate injection allowed all 36 EVF tests and the full rerun to pass;
  no EVF production code changed.
- Contract-generator tests: **123 passed**; experiment-host tests:
  **113 passed**. `git diff --check` passed.
- `tools/check.sh kernel`: **PARTIAL PASS**, expected exit status 5. Pinned
  source, contract checks and the native amd64 kernel/module build passed.
  The log confirms that this worktree's `sce_ipmi.c` was compiled and linked.
  Logs: `/private/tmp/openprospero-s28-cached-build/check/20261031-122536/`.

The sandbox prevents writing the default shared object tree and Beads
DB/gate lock; `bd show op-hdt.23` and `bd update op-hdt.23 --claim` failed
with `operation not permitted`. No Bead was closed or remotely synced.
The build used an independent copy of cached bootstrap tools and kernel
objects, `MAKEOBJDIRPREFIX=/private/tmp/openprospero-s28-cached-build`,
`JOBS=4`. Git scratch objects for pin validation were redirected with
`GIT_OBJECT_DIRECTORY` to `/private/tmp/openprospero-s28-build/git-objects`
and the original repositories supplied read-only alternates; no pin check
was bypassed and `OP_PIN_OVERRIDE` was not set. A fresh bootstrap attempt
could not run bmake self-tests that create files under the read-only source
checkout, so the existing cached bootstrap was relocated instead. Shared
source, build caches and S24 run files were not modified.

The handoff module is `/private/tmp/openprospero-s28-artifacts/orbis.ko`,
with `orbis.ko.debug` beside it. Its SHA256 is
`3de87efa92b3195c3f64a19392557a8ca3f7913a0bc00b6bd72275bd8156862b`.
The original build location is under the isolated prefix at
`Users/mikolajmikolajczyk/src/orbkit-dev/freebsd-src/amd64.amd64/sys/OPENPROSPERO/modules/Users/mikolajmikolajczyk/src/orbkit-dev/.worktrees/openprospero-s27home/kernel/sys/modules/orbis/orbis.ko`.

No S24 run was started and its artifacts were not changed. The full VM gate
remains outstanding; the task explicitly forbids S24 runs in this session.
The architecture amendment requested by the private brief is proposed below,
not applied, because workers must not edit `docs/architecture/` or ADRs.

## Proposed architecture amendment for the supervisor

For `docs/architecture/08-services-ipc.md`, dated 2026-10-31:

> S28 (`op-hdt.23`): original ShellUI's shared SceMbusIpc client encounters
> overlapping synchronous invokes during OWNERCHG refresh. The observed
> immediate EBUSY prevents libScePsm from refreshing ownership. Serialize
> admission interruptibly per connection and preserve same-thread immutable
> retries; retain pending-disconnect EBUSY. Blocking versus concurrent retail
> scheduling and reply correlation remain ASSUMED pending C8 (`op-hdt.24`).
> Retained requests are not reassigned to other caller TIDs. Competing callers
> receive a bounded failure if a retained request is abandoned; teardown wakes
> admission sleepers. See `docs/research/s28-ipmi-concurrent.md` for evidence,
> configured bounds and the provisional abandonment grace.

## title9 regression: request capacity incorrectly limits admission sleepers

Date: 2026-10-31. Follow-up to commit `353afac9`, `op-hdt.23`.
This section supersedes the admission-sleeper bound described above.

Read-only evidence: `/Volumes/Dane/orbkit-dev/private/s28-title-r9/runs/title9/`
(`trace.txt` and `terminal.txt`). Line numbers below count LF bytes, as `rg -n`
does; universal-newline readers also count two embedded CR bytes before this
interval and report offsets two lines higher. No retail kernel was inspected.

### Trace audit and its limits

**MEASURED:** the five ShellUI PID 2749 failures on operation `0x320`, KID
`0x58`, are errno 28 at trace lines **1741637, 1741642, 1741664, 1741911,
1741914**, times 386789, 386790, 386801, 386855, 386855 ms. There are no
`EINTR`, `EAGAIN`, `ETIMEDOUT` or `EFAULT` failure records for that
PID/operation/KID anywhere in the capture. Do not confuse successful syscalls'
service results, or `0x252` polling `EAGAIN`, with failed synchronous invokes.

A complete count of entries/returns **per TID and KID through the first
failure is unavailable** in this capture. The generic `fail` record has no
TID; `pad-ipmi-enter` has no KID; and raw syscall tracing is capped per CPU.
The last raw ShellUI `0x320` entry is at 52485 ms (`trace.txt:156720`), long
before the first failure. All **42** recorded ShellUI `0x320` entries have
matching successful returns (all KIDs). Only **11** can also be correlated
through their nonzero call ID to a sampled SceMbusIpc request. Later request
records have `call 0`; they must not be interpreted as missing syscall returns
or as retries. Request sampling has its own per-CPU/per-method cap.

The observable per-TID counts before the first ENOSPC are:

| ShellUI TID | Correlated Mbus syscall entries / successful returns | Sampled Mbus sync enqueues | Matching finishes before ENOSPC |
|---|---:|---:|---:|
| 100485 | 2 / 2 | 8 | 8 |
| 100547 | 2 / 2 | 2 | 2 |
| 100549 | 5 / 5 | 12 | 11 |
| 100550 | 2 / 2 | 4 | 4 |
| 100610 | unavailable | 10 | 10 |
| 100611 | unavailable | 1 | 1 |
| 100622 | unavailable | 1 | 1 |
| 100634 | unavailable | 1 | 1 |
| 100646 | unavailable | 3 | 3 |
| 100781 | unavailable | 20 | 20 |
| 100815 | unavailable | 2 | 2 |
| **Total** | **11 / 11** | **64** | **63** |

The outstanding sampled request is current work, not an abandoned request:

- Bind `0xce110004`, sequence 13577, tid 100610: enqueue at 386745 ms,
  line **1741414**; finish error 0 at 386753 ms, line **1741492**.
- `0xce11001d`, sequence 13583, tid 100781: enqueue at 386771 ms,
  line **1741568**; finish error 0 at 386784 ms, line **1741624**.
- Refresh `0xce110028`, sequence 13588, tid 100549: enqueue at 386785 ms,
  line **1741626**; first ENOSPC occurs four milliseconds later; finish
  error 0 at 386795 ms, line **1741655**.
- The same client continues: sequence 13592, tid 100781, enqueues at
  386800 ms, line **1741663**, and finishes at 386809 ms, line **1741695**.
  Sequence 13603, tid 100634, enqueues at 386860 ms, line **1741945**, and
  finishes at 386865 ms, line **1741961**. There are no later `0x320/0x58`
  failures after 386855 ms in this capture.

`terminal.txt:5354` records OWNERCHG; **5361** reports
`sceMbusGetDeviceInfoByCondition: 0x8002001c, remaining=3, _total=0`;
**5374–5375** report LoginMgr's failed device-info lookup. A transient
transport failure can therefore leave the application table stale after
the transport itself recovers.

### Cause and correction

**READ / HOST-REPRODUCED:** `ipmi_invoke` compared `c->sync_waiters` with
`client->config.client.sync_count` before sleeping. With the default count
one, one active invocation plus one admission sleeper made the **third
caller return ENOSPC**, even with an empty history, no signal/copy fault,
and ample byte credit. The previous host test explicitly expected this
incorrect behavior for a larger count. Request capacity was applied to
threads that have not allocated a request. This is an admission-policy
regression; no leaking cleanup path was demonstrated.

**INFERENCE:** this premature admission rejection explains title9's brief
ENOSPC burst during otherwise successful Mbus traffic. The trace does not
instrument the rejection branch or live waiter depth, so it cannot prove
the failing callers' TIDs or distinguish this branch from a byte-credit
rejection at those exact instants. A persistent slot leak or an unmatched
EINTR/resume sequence must not be claimed from the capped records.

Remove `sync_waiters` and its request-count limit. Admission sleepers hold
only the existing connection-generation reference and their caller-owned
stack state; they allocate no transport request or payload/reply storage.
The existing kernel-thread population bounds these sleepers. Keep the
single active sync reservation, configured zero-capacity/size checks,
owner/domain byte limits, same-TID retained retry, abandonment deadline,
interrupt handling, and teardown revalidation. Cleanup now goes directly
to the common connection/reservation release label. No new timeout or
reply-correlation policy is introduced.

### Regression coverage and build

Replace the test that expected waiter ENOSPC with **128 contention cycles
for each `sync_count` of 1 and 2**, alternating simple and descriptor modes.
Each cycle holds one delivered invocation and four admission sleepers,
checks unchanged byte credit and exactly one request, then completes every
method once in whichever order admission selects. Each cycle returns to
zero requests and baseline byte credit; a subsequent normal call succeeds.
The original `353afac9` production source fails this regression before any
interruption; the corrected source passes.

A second **128-cycle** regression exercises admission EINTR/ERESTART,
queued cancellation, delivered EINTR with a late reply, retry snapshot
EFAULT, completed-reply copyout EFAULT, and owner recovery. It checks
zero requests and baseline credit after every cycle, followed by a normal
successful call. Existing retained-abandonment, teardown, allocation-credit,
and pending-disconnect regressions remain enabled.

Results:

- `python3 -m unittest discover -s tests/orbis -p 'test_ipmi*.py' -v`:
  **97 passed** (83 production-transport host tests and 14 guest-runner
  oracle tests). Log: `/private/tmp/openprospero-s28-ipmi-regression-final.log`.
- `python3 -m unittest discover -s tests/experiments/host -p '*ipmi*.py' -v`:
  **15 passed**. Log: `/private/tmp/openprospero-s28-ipmi-experiment-host.log`.
- Complete Orbis host discovery: **917 run, OK, 10 skipped**, 126 seconds.
  Log: `/private/tmp/openprospero-s28-orbis-host-regression.log`.
- `git diff --check`: passed.
- `tools/check.sh kernel`: **PARTIAL PASS**, expected exit status 5;
  pins, contracts and native amd64 kernel/module build all passed.
  Final logs: `/private/tmp/openprospero-s28-cached-build/check/20261031-150514/`.
  `build.log:2305` confirms compilation of this worktree's `sce_ipmi.c`.
  Used `MAKEOBJDIRPREFIX=/private/tmp/openprospero-s28-cached-build`,
  `JOBS=4`, the existing cached bootstrap, writable scratch
  `GIT_OBJECT_DIRECTORY=/private/tmp/openprospero-s28-build/git-objects`,
  and read-only Git object alternates for FreeBSD, OpenProspero, orbdata and
  orbsdk. No pin override or source/pin/patch changes. The first attempt's
  contract check lacked the orbsdk alternate; adding that object path let
  the unmodified check pass.

Final module: **`/private/tmp/openprospero-s28-ipmi-r9-artifacts/orbis.ko`**,
with matching `orbis.ko.debug` beside it. Module SHA256:
`d8a138c5c4500914c6e131dc574fd9b5f8acc4108effad9de06d5fe60b4575ad`.

Beads remained unavailable: `bd prime`, `bd show op-hdt.23` and
`bd update op-hdt.23 --claim` could not acquire the shared DB/gate lock
(`operation not permitted`). No issue was closed. The sandbox also refused
`kill -TERM 15955 17278` for two preliminary host-test processes stuck in
a retry while debugging the new test's fault injection: the shim's
`fault_at` hook applies only to copyout, so the corrected input-fault test
uses address 1. Both final test runs above completed normally.

No commit, push, S24 execution, architecture/ADR edit, or S24 artifact
modification was made. Host evidence and the module build do not validate
the resulting home-screen behavior in a VM.

## Review follow-up: thread lifetime (2026-10-31)

Retained sync ownership now includes a reference-counted per-thread OSD identity.
Requests pin that identity past thread destruction, preventing reuse of either
the numeric TID or thread address from matching the old reply. A reused TID
revokes the old resume ownership: completed replies are discarded, while an
outstanding session-only reply must drain before the fresh request is admitted.
The host regression reuses the same TID, thread address and wire bytes, with
both pending and already completed replies, and verifies a new server execution.

**MEASURED (HOST):** `python3 -m unittest discover -s tests/orbis -p test_ipmi.py`
passes all 84 tests. The pinned-flags module build passes at
`/private/tmp/openprospero-s28-review-build/orbis/orbis.ko`.
`tools/check.sh kernel` returns 3: `check: could not take
/Users/mikolajmikolajczyk/src/orbkit-dev/obj/image.lock` (sandbox permissions).
This is not a passed kernel gate. Beads database/gate access is also denied;
no commit or S24 run was made.
