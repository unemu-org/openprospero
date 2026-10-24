# T2 IPMI steps 4 and 6 — evidence gate (op-gf6.16)

2026-10-24; `t2/ipmi46`, base `ac9e469`.

**Current implementation update, 2026-10-24:** the supplied C46 retail summary
now establishes the subset in [Reference results](#reference-results-2026-10-24).
That section supersedes the historical STOP/NOT RUN statements below for
seq 1–87 only. Full queues, zero lengths, queue waits and fault retention were
not reached. No new console run or S24 integration is claimed.

**Follow-up owner decision, 2026-10-24:** an ACTIVE experiment using only
payload-owned endpoints is now approved. The new
[t2_ipmi_c46.c](../../tests/experiments/t2_ipmi_c46.c) is delivered and
build-verified with `--no-send`; **it has not run on the console**. The active
probe/outcome table below supersedes the earlier passive-only measurement
proposal. Production implementation remains stopped pending actual results.

**STOPPED for both implementation parts, as instructed.** The permitted
measurements and userspace READ establish operation layouts, callers and
producer paths, but do not establish the required flag predicate/consume
contract or queue admission/failed-receive retention contract. No functional
step-4/6 implementation or acceptance is claimed. Production `sce_ipmi.c/.h`
remain unchanged; the families still return explicit ENOSYS. No bits or
messages are seeded, and no server method is answered by the kernel.

Evidence labels follow [the plan](t2-ipmi-plan.md): **RETAIL** is an existing
console observation; **READ** is original userspace or repository inspection;
**VM** is OpenProspero behavior; **INFERRED** is a conclusion from those
inputs; **ASSUMED** is an unmeasured policy, never a measurement.

## Why the plan requires stopping here

**READ:** plan section 5, rows 4/6 and C4/C6, requires the predicate, consume,
index, full/empty, timeout, capacity and failed-copy rules. C4 and C6 did not
run. `s22-console-results.md` explicitly preserves that absence; neither
`s22_ipmi_all.app.expected` nor step-2/3 records supply a flags/queue result.
The old experiment's expected EAGAIN/timeout/clear assertions are hypotheses
in source, not captured outputs. Ordinary EVF 538–546 behavior cannot fill
this IPMI gap.

Section 10's provisional 8/1 packing is **ASSUMED**, and explicitly forbids
inventing flag side effects in that slice. It supplies no default predicate,
consume or queue rollback policy for steps 4/6. The named fallback for
unresolved operations/modes is **ENOSYS**. Existing provisional sync EMSGSIZE,
connect EAGAIN and teardown ECONNRESET cannot be silently promoted to measured
queue/flag contracts. The user's STOP instruction therefore applies before
adding transport state, rather than after constructing a successful demo.

## r49: encountered operations, not fabricated request blocks

**VM:** source R is
`obj/s24/runs/r49-main-300s/trace.txt` in the parent workspace. Counts use only
explicit entry records `ipmi op 0x... kid ...`, excluding the generic failure
lines, return lines and final aggregates. Each recorded return in these
families is errno 78/ENOSYS, result32 −1. The original wrapper initializes
its local result to −1; this does not prove an unsupported syscall wrote −1.

| Caller/KID | Operation | Entries | First trace line | Evidence of identity |
|---|---|---:|---:|---|
| SysCore session `0xd` | 493 | 1 | 2861 | Session 4/212 at 2516–2535, server `2`; named SceMbusIpc publication at 1231–1234 |
| ShellCore client `0xc` | 252 | 17,167 | 3208 | Peer of session `0xd`; Mbus READ receive paths below |
| ShellCore client `0xe` | 252 | 3,032 | 3231 | AV accepts at 2807–2814, server `1`; named SceAvSettingIpc at 123–126 |
| ShellCore client `0x22` | 491 | 84 | 3524 | NetCtl publication at 3482 onward; **INFERRED** match to the exact 7 × 12 READ initialization pattern |
| ShellCore client `0x3e` | 252 | 1 | 5912 | UserService publication at 5859 onward, session `0x3f`; **INFERRED** initializer association, supported by READ 8-byte drain |
| ShellCore client `0x1f` | 252 | 2,804 | 7506 | Session `0x20` accepted by dispatcher 100322/server `0x19` at 3432–3446; **INFERRED** SceAppMessaging association from publication/dispatcher history |

Total 252 entries: **23,004**. There are **no entries** for
251/253/254/255/456/457/490/492. In particular, no successful or attempted
queue producer operation is observed in this run. AV's earlier client-`0xe`
320 ENOTCONN (3228–3230) remains a separate failure. Clearing queue ENOSYS
would not repair that connection state or establish AV readiness.

R captures pointer, size, cookie and TID, but **not the contents** of the
491/493/252 blocks or nested outputs. READ candidates below must not be
presented as measured r49 argument values. The earlier r43/r44/r45 diagnoses
establish the same missing families and expanded consumers; their polling
counts are not independent successful ABI observations.

## READ: callers and real producers

Offsets I/M/V/N/U/S/A refer to original 11.00 libSceIpmi, libSceMbus,
libSceAvSetting, libSceNetCtl, libSceUserService, SceSysCore and
SceSysAvControl. A offsets subtract ET_EXEC base `0x400000`.

* **Flags:** I+`e40/e60/3c50` and `5570/5640/5750` forward client wait/poll
  and session set blocks unchanged. N+`1c90..1d69` polls indices **0..6**, each
  with twelve one-bit masks **1<<0 .. 1<<11**, mode **0x22**, explaining 84
  calls. V+`12bf..13f9` waits with **0x21** and 10,000,000-us budgets. These
  wrappers contain no predicate or consume implementation. S+`7bc1d..7bc30`
  sets index **0**, bits **1** on stored sessions via session slot +0x40;
  its relation to the reached Mbus set is **INFERRED**, not a captured block.
  Initial/reset state and concurrent waiter ordering remain UNKNOWN.
* **Queue configuration:** I+`12c0` computes `(payload+16)*count`.
  I+`3c0..5b9` rounds each public queue allocation **up to 16 KiB** before
  copying it to raw client config (add `0x3fff`, mask `~0x3fff`). This resolves
  public rounding, **not** kernel per-record overhead, wrap/admission or
  failed-receive retention. M+`333f..3398` configures two queues from
  `(128,4)` and `(128,16)` estimates: 576/2304 public bytes, each 16384 raw
  bytes after the wrapper. V+`44f..48d` configures one from `(128,4)`.
* **Receivers:** M+`4f56..4f8d` uses client tryGetMsg queue **1**, capacity
  **48**, treating public `0x80020023` specially; M+`58eb..5915` uses queue
  **0**, capacity **20**. V+`5f67..5f91` uses queue **0**, capacity **32**;
  V+`5ee7..5f1c` has its blocking counterpart. U+`1dd7..1dfd` drains queue
  **0** with **8-byte** events. I+`f10..f56` rejects public getMsg finite
  budgets below 100,000 us; raw syscall behavior is a separate question.
* **Producers:** session virtual table I+`c308` relocations resolve +0x48 to
  sendMsg (`253`) and +0x50 to trySendMsg (`254`). S+`5ba87..5baae` sends
  a **20-byte queue-0** record from its stored session; S+`667ed..66805`,
  `669db..66a03`, `674b5..674df` send **48-byte queue-1** records from
  per-client sessions. These match the Mbus receiver shapes; endpoint
  association is **INFERRED** and must be confirmed in a future real send
  trace. A+`3ab7..3b16` selects subscribed session records and passes an
  actual **32-byte** notification to A+`f6a0..f6b9`, which calls session
  trySendMsg on **queue 0**. This matches AvSetting's receiver. Device,
  subscription and service paths decide when to send; the kernel cannot
  substitute a synthetic producer to compensate for `/dev/mbus`/AV failures.
* **Direction limits:** session get/tryGet use 456/457 (I+`3ce0/3d80`),
  but no established producer makes them the reverse of 253/254. Op 255's
  name does not establish its direction, scope or accounting. 492 and
  newly reached 463 retain the plan's UNKNOWN status and ENOSYS.

An expected public empty code supports a hypothesis, but does not determine
raw errno versus result32, timeout writeback, dequeue on short output, or
dequeue after an EFAULT. Multiple kernel models fit all supplied observations.
Likewise the NetCtl loop is consistent with clearing requested bits or all
bits; silently selecting one can lose notifications for another waiter.

## Historical read-only proposal and implementation acceptance status

[C4/C6 passive probe specification](../../tests/experiments/t2_ipmi_c46_readonly.md)
records exact bounded entry/return fields and the smallest useful natural
producer/consumer sequence. It is **written, never run**. There is no supplied
retail passive-observer interface; that earlier delivery contained no runnable
payload. Queue receive and consume-mode flag polling are not literally
read-only. The specification explicitly records which remaining distinctions
would require a separately authorized active own-endpoint experiment.

The owner has since authorized that active experiment; see the new delivery
below. This acceptance table still describes the **implementation** gate.

| Plan acceptance row | Delivered validation / remaining gate |
|---|---|
| 4: before/after set, predicates/consume, index isolation, simultaneous waiters, two sessions | **STOP:** C4 initial/reset/predicate/consume and index contract missing; no seeded state or successful flag test |
| 4: poll failure, finite timeout, remaining time, peer exit | **STOP:** no op-specific successful/timeout capture; ENOSYS boundary checked instead |
| 6: 8-byte initial drain, two indices, FIFO, actual producer | **STOP:** receiver/producer READ shapes documented; no fabricated empty/success/message |
| 6: full/empty, blocking wake, timeout, failed-copy/short-buffer retained head | **STOP:** C6 accounting/result/retention contract missing; not borrowed from sync or EVF |
| 6: client isolation and peer/full-queue teardown | **STOP:** no queue state allocated; existing connection cleanup and genuine sync regression tests retained |

## Preservation tests and validation

The contract remains **partial**, with a comment identifying C4/C6 STOP and
the probe. No layout fact, pin or generated assertion is changed.

**HOST:** `test_step46_unresolved_does_not_mutate_live_connection` invokes all
eleven unresolved operations on an accepted own connection, with five index
values, verifies untouched result/payload/actual/bits/timeout canaries and
unchanged credit/request counts, then requires a real peer's `-37` sync reply
and complete destruction. These are ENOSYS boundary checks, **not acceptance
tests for functioning flags/queues**.

**VM:** `ipmi_step46_boundary.h` runs inside the existing independently exec'd
step-3 server/client pair. Both raw and original-library variants check all
eleven raw calls; the public pair additionally calls the original client
poll/wait/get/tryGet and session set/send/trySend wrappers. All seven public
calls must return `0x8002004e`, preserve output canaries, and leave the
connection able to perform the complete genuine peer-reply matrix afterward.
The host oracle requires every marker and both exit statuses; firmware
absence stays a visible SKIP. No original Sony service is invoked by these
own-endpoint fixtures.

Validation results:

* Focused host IPMI/runner suite: **50 passed**. Full Orbis host suite:
  **548 tests, five skipped, otherwise passed**. Contract tests: **112 passed**.
  `python3 tools/contracts/contracts.py check`: **passed**, 365 syscalls,
  34 structs, unchanged pins. ResourceWarnings from existing test file/pipe
  handling do not represent test failures.
* Recompiled and linked **39 current-worktree module translation units** with
  real FreeBSD module flags and `-Werror`, output in
  `/private/tmp/ipmi46-kernel`. Shared FreeBSD headers/source read only.
  Own raw/public guests built with pinned **LLVM 22.1.8**, warning errors.
* `IMAGE=/private/tmp/ipmi46-vm/openprospero.raw python3 tests/orbis/run.py
  --no-build --no-image --only ipmi --out /private/tmp/ipmi46-vm`:
  **23/23 checks passed, exit 5**, expected partial pass, not a merge gate.
  Includes raw/public preservation checks and all existing IPMI death,
  interruption, callback, reply, fault and disconnect cases. Clean poweroff;
  no reported panic. This proves OpenProspero's explicit unsupported behavior,
  not new retail ABI semantics or step-4/6 functionality.
* One scratch VM disk was constructed using a cloned existing kernel/world
  stage, the complete freshly compiled module, current guests/command table,
  jail lifecycle/configuration and devfs rules. The temporary rootfs image
  was deleted after disk assembly; no obsolete disk was retained.

Logs, hashes and outputs are in `/private/tmp/ipmi46-{kernel,guest,vm}` and
`/private/tmp/ipmi46-{host-focused,host-all,contract-tests,contract-check}.log`.
`git diff --check`, separate no-index whitespace checks of all new files,
and new local document link checks **passed**. Changes remain uncommitted.
No bd/Beads, console contact, retail kernel, architecture/ADR edits,
tools/pins, build-patch, shared FreeBSD or parent logs access was used.

| VM artifact | SHA-256 |
|---|---|
| Base kernel | `1b503d3dd93acd14ff3991c6ff7cb100b957e75fc3cc2be66e8e3aa59c1e5fe1` |
| Complete `orbis.ko.full` | `d5b151c5af79e8e6ec3089f2f79c566775d48d5c2428fe0abdc13cbdf6865c3f` |
| `ipmi_step3` with raw boundary checks | `be1d135b9a4d66de4835f692a48062272e769ec11811a071df1750b6d0b6f53e` |
| `ipmi_step3_public` with original wrapper checks | `3abde2a2ab225ff0958232e507cb9644f5016fea7fd9ad3c8bc6cdcb45ff36c4` |

## READ provenance

Original userspace files were read from the parent workspace's
`obj/ps4fw-11.00/11.00`; no Sony bytes/disassembly were added to the repository.
Navigation used existing private userspace annotations; focused ranges were
rechecked with pinned LLVM, with new inspection output only in
`/private/tmp/ipmi46-read`. Export names use the unchanged orbdata pin
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`,
`external/ps4libdoc/known-names.json#names`; symbols are navigation, not kernel
behavior measurements.

| Image | SHA-256 |
|---|---|
| I | `e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743` |
| M | `eaf76f448f5475f9babffc197da72b9b8ac0558c6bc6ed4014cd7bc58c1bb61b` |
| V | `97be2b6d5e4c95edb4d4b6e560866e4558970370297d3a5196037866309e8a38` |
| N | `8b918e5049a5b54eb82c7a170b94dc64956021de0f8b582944b3a3c360756c3a` |
| U | `b1d01f207b402ec5fb5fbff5a69be51385f7e5136a1b6499281760da52432143` |
| S | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| A | `dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7` |

## Reference results (2026-10-24)

Source: owner-supplied `/private/tmp/op-ipmi-c46-retail-summary.txt`, paired with
[t2_ipmi_c46.c](../../tests/experiments/t2_ipmi_c46.c). Only seq **1–87** are
in scope. Hexadecimal output fields (including `actual_after`) are interpreted
as hex; requested sizes and errno are decimal. The exception header and the
attempted call after seq 87 establish no return behavior. Seq 86 repeats the
same failed drain observation as seq 85; it is a second report, not a second
syscall. Dynamic KIDs and elapsed microseconds are not portable constants.

| Status | Behavior | Seq | Observed values / contract |
|---|---|---|---|
| MEASURED | Owned setup and isolation | 1–11 | Server 1024/1024, dispatcher scratch 1280, two clients, each config parameter 7 and two 16384-byte queues; 201 kind 1, bytes `0x154`; 4/212 accepted, connect result/handshake 0; remaining 467930/468210 of 500000 us |
| MEASURED | Initial words, set and complete snapshot | 12–16, 18–22, 24–28, 30–34 | Initial poll writes 0 and fails; set index to bits 3 succeeds with result32 0; poll mask 1 returns **3**, not masked 1; set has no bits-output argument |
| MEASURED | Persistent modes 1 and 2 | 14–16, 20–22 | First/repeated mask-1 and subsequent mask-2 polls succeed, snapshot 3; polls do not clear bits |
| MEASURED | Consume modes `0x21` and `0x22` | 26–28, 32–34 | First mask-1 poll succeeds, snapshot 3; repeated poll fails with snapshot 2; mask-2 mode-1 poll still succeeds with 2: clear requested bits only on satisfaction |
| MEASURED | AND predicate / failed partial match retains bits | 36–38, 42–44 | Set 1; request 3 in mode 1 or `0x21` fails twice, snapshot 1 both times |
| MEASURED | OR predicate / partial consume | 39–41, 45–47 | Set 1; request 3 in mode 2 succeeds twice, snapshot 1; mode `0x22` succeeds once with 1, then fails with 0 |
| MEASURED | Flag index/client isolation | 17, 23, 29, 35, 48 | Other client/index polls fail and write snapshot 0; seven indices 0–6 used successfully across two sessions |
| MEASURED | Poll error channels | 12, 17, 24, 27, 37–38, 43–44, 48, 53, 56, 59 | Raw RAX/errno **16 (EBUSY)**, carry 1; result32 remains `0xa5a5a5a5`; bits still copied. Public miss is `0x80020010` (18, 30, 33, 47) |
| MEASURED | Finite flag wait timeout | 49–50, 62 | Raw 490 RAX/errno **35 (EAGAIN)**, carry 1, result32 sentinel, bits 0; 100000-us remaining 0/500, 200000-us remaining 107; public maps to `0x8002003c` |
| MEASURED | Set before finite wait | 51–53 | Set `0x200`; wait mode `0x21` succeeds with snapshot `0x200`, remaining 199997/200000; next mode-1 poll fails with 0 |
| MEASURED | Delayed set wakes consuming wait | 54–59 | Modes `0x21/0x22` succeed with `0x100`, remaining 182417/184306 of 200000; subsequent polls fail, bits 0 |
| MEASURED | Two consuming waiters | 60–62 | Single set of 8 yields one success/snapshot 8 and one EAGAIN/snapshot 0; no thread-arrival ordering proved |
| MEASURED | Empty tryReceive 252 | 63, 72–73, 85–86 | RAX/errno **35 (EAGAIN)**, carry 1; result32 and actual remain sentinels; initial 8-byte drain is empty, as are other index/client |
| MEASURED | trySend 254 and immediate send 253 | 64–71, 82, 87 | All succeed, result32 0; 253 sends of 16/17 leave 100000-us timeout **unchanged**; public 254/253 success 0 |
| MEASURED | FIFO byte records / actual sizes | 64–81 | Ordered sends/receives of **8,20,32,48,1,15,16,17** bytes; each receive succeeds with exact bytes (`match 1`) and exact actual (hex `8,14,20,30,1,f,10,11`); no truncation or padding exposed |
| MEASURED | Short receive and retained head | 82–85 | Send 17; receive capacity 16 fails RAX/errno **89 (EBADMSG)**, carry 1, result32/actual untouched; retry capacity 17 succeeds with same payload and actual `0x11`; residual empty |
| MEASURED | Raw/public success channels | 13–16, 19–22, 25–26, 31–32, 40–41, 46, 51–52, 54–58, 60–61, 64–71, 74–84, 87 | Raw success RAX 0/carry 0/result32 0; public success 0 leaves errno snapshot `0x5a5a`. Public internal RAX/carry/result32 are unobservable |
| OPEN | Full queue and record admission | Not reached | No capacity counts, full errno, record overhead/alignment/wrap or full-send timeout/wakeup measured; eight small records fitting 16384 bytes do not establish them |
| OPEN | Receive 251 / queue waits | Not reached | Empty finite receive, delayed producer wake, receive timeout writeback and null waits unmeasured; retain ENOSYS for 251 |
| OPEN | Zero-length send / zero-capacity receive | Not reached | Neither empty records nor zero-capacity behavior measured; explicit ENOSYS |
| OPEN | Copy-fault retention | After 87, excluded | Seq 87 only sends 17; the next call has no in-scope return. Neither EFAULT nor consumption/retention can be inferred |
| OPEN | Flag bounds/reset/other modes | Not reached | One-past index, zero mask, repeated/overlapping sets, reconnect reset, null timeout, 492 and other modes unmeasured |
| OPEN | Queue direction / metadata | Not reached | 255, session 456/457, reverse producer, invalid indices and other diagnostic operations remain unsupported |
| OPEN | Disconnect/exit results for flag/queue calls | Not reached | No retail cancellation/error/writeback observation; kernel cleanup is a DESIGN requirement |

Implementation scope: 490/491/493 implement the four measured modes and finite
waits; 252/253/254 implement the measured nonempty records and immediate sends.
Raw copies are bounded by the existing 1-MiB payload cap. Connection storage
and record allocations are charged to the existing owner/domain quotas;
per-queue storage (including private record metadata and in-flight send
reservations) is bounded by configured bytes. This is a **DESIGN safety cap**,
not measured retail admission. Encountering that cap returns traced ENOSYS,
not a guessed full-queue error. 251, zero lengths, infinite flag waits,
492/255/456/457, zero flag masks (490/491/493) and unmeasured modes return
traced ENOSYS before state or output changes. Config parameter is used
as a flag count with a 1024-word safety bound; only parameter 7 / indices 0–6
are measured here. OR accumulation on set, copy-fault rollback/retention,
concurrent-copy EBUSY, invalid-index EINVAL and teardown ECONNRESET remain
**DESIGN**, never promoted to MEASURED. State belongs to a connection generation
and is freed after disconnect/exit and outstanding copy references finish.

The guest `ipmi_step46.c` replays all 87 **observations** in order and shapes,
including the duplicated seq-85 drain report as seq 86, using two independently
exec'd Orbis processes. Raw and original-library variants assert the channels
that are observable for each. Finite remaining budgets are asserted as bounded
ranges, since scheduler-dependent microseconds are not stable ABI values.
The guest delayed-set competition accepts either winning thread and checks
one success plus one timeout; thread creation and a 20-ms delay do not prove
simultaneous kernel waiting, waiter order or priority. Only the host double
confirms both waiters are enrolled before setting. Host tests exercise the
same matrix and separately label resource/fault/lifecycle checks as DESIGN.

### Implementation validation

* `python3 -m unittest discover -s tests/orbis`: **552 tests, five skipped,
  otherwise passed**, exit 0. Separate retries of the previously interrupted
  sandbox-path and scanin subsets: **10/10 and 4/4 passed**. The initial exit
  120 was disk exhaustion (`OSError: [Errno 28] No space left on device`), not
  an IPMI assertion failure. Existing ResourceWarnings remain non-fatal.
* `python3 tools/contracts/contracts.py check`: **passed**, 365 syscalls,
  34 structs, unchanged pins. `git diff --check`: **passed**.
* **39** current-worktree module translation units compiled and linked with
  real FreeBSD module flags and `-Werror`; raw/public guests built with pinned
  LLVM 22.1.8. Shared FreeBSD sources and build patches were read only.
* `IMAGE=/private/tmp/ipmi46-sol-vm/openprospero.qcow2 python3
  tests/orbis/run.py --no-build --no-image --only ipmi --out
  /private/tmp/ipmi46-sol-vm`: **25/25 checks passed**, exit **5** (expected
  partial-run status). Includes all prior IPMI groups and both 87-observation
  replays, with public errno snapshots, separate process exits and teardown.
  Clean poweroff, no panic. This is own-endpoint transport validation, not S24
  original-service acceptance.

The original full image assembly failed for the same disk-space reason.
Preparation instead used a small private qcow2 overlay over an existing,
read-only base image and a 32-MiB scratch UFS payload disk. The fresh module,
guests, jail configuration and packed runner commands were installed into
that overlay in a preparation boot. No shared image or source was modified.
Both scratch VM images were deleted after validation. Logs, build outputs and
hashes remain under `/private/tmp/ipmi46-sol-{vm,kernel,guest}` and
`/private/tmp/ipmi46-sol-{host-all,sandbox-retry,scanin-retry,contract-check}.log`.
All repository changes remain uncommitted; no bd, network-device contact,
architecture/ADR, pins or shared FreeBSD writes were used.

| Validated artifact | SHA-256 |
|---|---|
| Base kernel | `627b5e727578c7541fe4e43b945bfc311cdfb2bae348740bb5cb809d206a223a` |
| Complete orbis.ko.full | `ae62e33f9fe197743639cc533c5445e4830ccf4d1ffd99b1a94e8f81303d05a9` |
| Raw C46 guest | `73ffba581b96334edee8fd9f4d4e3054bf035d7060b1b4425405cce2293b80ea` |
| Original-library C46 guest | `328f0352c3d2fb82c4ec006ee71513e51349315b820662b8dad0d64b37f3c54d` |

### Review-fix validation (2026-10-24)

Zero masks for 490/491/493 remain OPEN retail behavior and now take traced
ENOSYS before timeout reads, flag changes or output writes. Host and raw guest
checks preserve guarded result/bits/timeout buffers for all supported wait/poll
modes and set, and verify existing nonzero flag state survives rejection.
These extra DESIGN checks are separate from the 87-observation replay.

New guest DESIGN cases observe the client sleeping in the kernel `ipmi` wait
channel before SIGUSR1 or SIGKILL. Signal interruption checks EINTR in mcontext,
output guards and subsequent flag/message use. Client and server exit cases
retain a queued message alongside the pending flag wait: server exit wakes the
wait with ECONNRESET, subsequent peer operations return ENOTCONN, and live
`sce_ipmi` malloc allocations return to the same one-allocation domain baseline
after each case. Host lifecycle checks also verify exact storage reclamation.

* Full host suite: **555 tests, five skipped, otherwise passed** (exit 0).
* Contracts check and `git diff --check`: **passed**.
* Fresh module: **39 translation units** compiled/linked with real kernel flags;
  raw/public guests built with pinned LLVM 22.1.8.
* Focused VM: **28/28 passed**, exit **5** (expected partial-run status), including
  both original-library replays. Clean poweroff, no panic. Logs/builds remain in
  `/private/tmp/ipmi46-review-{vm,kernel,guest}` and
  `/private/tmp/ipmi46-review-{host-all,contracts}.log`; both scratch VM images
  were deleted. Changes remain uncommitted; no bd or protected-path edits.

## S24 re-run — supervisor to fill

Not performed. r49 is an input baseline, not a re-run of these changes.
The measured subset above is implemented and replayed on own endpoints; the
OPEN rows remain unresolved. No claim of removing the Mbus/AvSetting errors,
changing readiness or T2 completion. A future integration must retain exact
flag/queue blocks, actual producer sends and matching receives, and separately
account for AV ENOTCONN and device/subscription prerequisites.

## Proposed chapter 08 amendment text (supervisor review; not applied)

> **IPMI steps 4/6 evidence gate (op-gf6.16):** r49 reaches 84 connection-flag
> polls, one session flag set and 23,004 queue try-receives. Original userspace
> identifies NetCtl's 0x22 polls, AvSetting's 0x21 waits, public 16-KiB queue
> allocation rounding and real session-send paths for Mbus/AV notifications.
> Existing console captures do not establish IPMI predicate/consume rules,
> queue record admission or failed-receive retention. Both implementation
> slices are stopped under the owner instruction; these families retain
> visible ENOSYS. Host and two-process raw/original-library VM checks verify
> rejection preserves outputs and later real sync replies. They are not
> functional flags/queue acceptance. The remaining observation boundary and
> never-run passive probe specification are in t2-ipmi-step46.md.

## Active C4/C6 payload — owner-approved delivery, not a console result

**BUILD/READ, 2026-10-24:**
[t2_ipmi_c46.c](../../tests/experiments/t2_ipmi_c46.c) uses normal
`sceKernelLoadStartModule` and `sceKernelDlsym` (NID then name), as in
`t2_regmgr_initval.c`. It resolves the original ClientImpl/SessionImpl
constructors, non-deleting D1 destructors, client poll/wait/get/tryGet and
session set/send/trySend wrappers. All function pointers and mutable data
are invocation-local; there are no import patches or synthetic vtables.
Public result/copy behavior is observable; the public wrappers' internal
carry/result32 channels are explicitly **unobservable**. The corresponding
raw calls independently record RAX, carry, errno and guarded result32.

The raw lifecycle creates exactly one unique `SceOpC46` + twelve-hex-digit
nonce server name (20 characters), then two clients using that exact name.
**No client is created or connected unless our server publication succeeded.**
A name collision aborts setup; there is no discovery fallback, existing Sony
endpoint, service method, device access, identity change or foreign KID.
Raw create/session/config/handshake/disconnect allow exact blocks and avoid
public factory failure paths. Each raw KID is installed at +8 of an original
constructed local object; after raw destruction it is reset to −1 before D1.
This measures original public **methods**, not the public factory lifecycle.

Configuration is explicit: two queues, **16384 raw bytes each**, seven event
flag indices, one sync slot with 256-byte input/output capacities and no async
slots. It models the r49 READ queue/flag shapes without claiming to reconstruct
r49's unrecorded blocks. Public queue allocation rounds the original Mbus/AV
estimates to this same 16-KiB value. Server input/output are 1024/1024 and the
raw dispatcher's scratch capacity is **1280**, the READ library envelope,
instead of the 1024 capacity in the earlier fatal C1/C2 runs. This envelope
choice does not claim the old retail fatal's cause has been proved.

Flags use modes **1, 2, 0x21 and 0x22** as candidates, without naming them as
measured AND/OR/clear policies. Queues exercise 251–254, the UserService-shaped
8-byte empty drain, Mbus-shaped 20/48-byte messages, AvSetting-shaped 32-byte
messages and 1/15/16/17-byte boundaries. No 492/255/456/457 semantics are
guessed. The real producers are own session send/trySend calls, including
delayed worker sends; the kernel is never asked for a synthetic message.

Summary lines contain operation, role, unique observation sequence, result
channels, relative entry time/duration, requested sizes/masks/modes, guarded
actual/result-bits and timeout before/after values. Pointer values and Sony
service values are omitted. `output_bits_before` is the output-buffer sentinel,
**not a claimed peek at kernel state**. Own message bytes appear only in
`ipmic46_private` snapshots, at most 48 bytes, keyed by the same sequence/role.
Messages of at least four bytes carry a full u32 sequence; one-byte ordering
can only be checked modulo 256. Admission/drain batches retain first samples,
success counts/result ranges, first non-success and order/size mismatch counts.
Neither a loop cap nor an unexpected status is turned into a successful
empty/full observation.

### Outcome decision table — every console outcome is currently NOT RUN

Interpret a later capture per row. No table cell is an expected fixture.
Malformed guards, partial logs, unresolved exports or missing lifecycle markers
invalidate the affected interpretation. Public errors must not be substituted
for raw errors, or vice versa.

| Capture labels / controlled input | Result that decides the semantic |
|---|---|
| `flag.initial`, four untouched own indices | Distinguishes observed initial satisfaction/error and returned-bit writeback for each mode; no initial bits are assumed |
| `flag.set3` → `flag.first-bit1` → `flag.repeat-bit1` → `flag.remaining-bit2` | First poll succeeds then repeat fails while bit 2 survives: requested-bit consumption. If bit 2 also disappears: whole-word consumption is supported. Repeated success supports persistence. Require successful set/first poll and all channels before distinguishing policies |
| `flag.partial-set1` → `flag.partial-request3` / `flag.partial-repeat`, separately for 1/2/21/22 | With only bit 1 set, success requesting mask 3 supports an any-bit predicate; an unmatched result supports an all-bit predicate only after controls establish mode validity. Repetition measures consume behavior independently |
| `flag.other-client`, `flag.other-index` | A peer's set must not explain a success on a fresh word of the other client/index; compare initial controls rather than assuming zero |
| `flag.before-wait-set`, `flag.set-before-wait`, `flag.set-before-wait-after` | Already-set satisfaction of finite 490 and subsequent state, separate from poll behavior |
| `flag.raw-timeout`, `flag.public-timeout` | Op-specific raw/public unmatched error, result-bits writeback, elapsed time and remaining-time behavior; do not import ordinary EVF errors |
| `flag.delayed-wait` / `worker.flag` / `flag.after-wait` | A successful own set followed by actual wait completion and repeat poll separates publication, wait satisfaction and consumption; relative start/duration shows the observed ordering |
| Two role-2/3 `worker.flag` waits and `flag.two-waiters-set` | One vs two successes/remaining time distinguishes observed competition/consumption. User entry and a 20-ms sleep do **not** prove kernel waiter order or establish priority policy |
| `queue.initial8` | Raw empty-poll channels/actual-size writeback for the UserService shape; error is preserved, not assumed EAGAIN |
| Eight `queue.fifo-send` / `queue.fifo-receive` pairs | Own sends via raw/public 253/254 must correspond to the numbered 8/20/32/48/1/15/16/17-byte receives; actual sizes/private bytes decide FIFO and record boundaries |
| `queue.other-index`, `queue.other-client` | Queue-0 messages must not become queue-1 or other-client messages; status remains independently observed |
| `queue.short-receive` → `queue.retention-retry17` | Error followed by the same numbered 17-byte message supports retained head. Empty/other-message retry distinguishes consumption/loss; short success/private bytes distinguish truncation. Check residual drain too |
| `queue.fault-receive` with fault **1** and **2**, each on a fresh own message | Address 1 deliberately faults respectively data and actual-size output. Valid retry and own bytes decide retention, copy order and output changes after failed receive; no invalid pointer reaches a public C++ wrapper |
| `queue.public-short-get` / `queue.public-short-retry` | Same controlled short-buffer question through the original public wrapper, preserving its error translation independently of raw results |
| `queue.zero-cap-get` with a nonempty 17-byte head, then retry | Zero-capacity rejection/truncation/dequeue behavior with a real head; a later empty queue is not manufactured |
| `queue.zero-send`, `queue.zero-receive`, raw and public | Distinguishes zero-length admission, delivered zero-length records, empty behavior and remaining residual messages using valid local pointers |
| `queue.raw-empty-timeout`, `queue.public-empty-timeout` | Empty blocking 251 channels, actual-size sentinel, timeout writeback and elapsed budget |
| `queue.delayed-get` / `worker.queue` | Bounded raw/public 251 must receive the delayed own queue-1 send's actual 32-byte sequence; logs distinguish a failed producer from a failed receiver |
| `admission.begin`, `admission size`, first non-success, FIFO drain for 1/15/16/17 | Accepted counts at fixed 16384 raw bytes constrain per-record accounting/alignment. Counts alone cannot uniquely prove an internal header or wrap policy. `cap_hit 1` means **censored**, never full |
| `full.raw-send-timeout`, `full.public-send-timeout` | Only after successful admission and first non-success, distinguishes finite 253 backpressure/timeouts and raw/public mappings. Any additional successful sends are counted in the subsequent drain |
| `full.public-send-after-drain` / delayed own receiver / `admission.fifo-after-wake` | Actual removal of the first record plus real new send and ordered remaining records establishes progress after releasing space; a timed-out producer remains a failed observation |
| `flag.one-past-index` **7**, `queue.one-past-index` **2**, last | Compare one-past rejection/acceptance against successful configured indices. A successful call means the proposed index/count interpretation needs revision; no arbitrary-index or KID scan |
| `cleanup.flag-wait`, `cleanup.queue-wait`, own 310/222 | Finite waits on client 1 overlap its own disconnect; returned error/timeouts show observed wake/lifetime behavior. This is **not process exit/exec or cross-process ownership acceptance** |

### Bounds, cleanup and completeness

Connect/disconnect use non-NULL **500000-us** budgets; flag/queue blocking
calls use non-NULL **100000/200000-us** budgets (including the public getMsg
minimum found by READ). There is no NULL or zero-budget blocking call. Fill
and drain loops each stop after **2048** attempts. A zero-length record cannot
cause an unbounded loop. Unsupported/error outcomes are recorded rather than
silently retried. Two clients/sessions and fixed local buffers bound allocation.

201 has **no established timeout field**. Only the owned dispatcher thread
calls it; it is woken with owned-server 202, joined with a one-second absolute
deadline, and never left using reused stack storage. A dedicated no-I/O
watchdog covers the matrix with a **50-second** budget; other calls have
two-second watchdog limits. The source declares a **60-second** title-host
budget. These are configured safety bounds, not new console timing evidence.
On normal/error setup paths cleanup attempts finite 310/222, joins all workers,
destroys every created session/client/server, clears constructor KIDs and runs
D1, then releases only this invocation's normal module-load reference.
Guard corruption, an unjoinable thread or failed object cleanup uses own-host
`_exit` as the last-resort lifetime boundary; it cannot claim orderly cleanup,
and the old SIGSYS-on-exit limitation remains explicit.

Require `cleanup.end clean 1`, successful destruction of all created objects,
module-reference release, watchdog join and `matrix.end complete 1 anomalies 0
cleanup 1` plus each row's actual records. `complete` means the planned
observations ran within bounds, **not that any proposed ABI policy passed**.
`run.end` by itself is insufficient. Preserve any fatal/partial capture; do
not retry with Sony endpoints, a privilege change or a guessed manager bypass.

### Build verification and exact supervisor commands

Only `--no-send` was executed by this worker. From this worktree root, a fresh
private build/capture root can be prepared as follows; it contains symlinks to
the local sources/runtime, not copied Sony binaries:

```sh
umask 077
ABI="$HOME/src/orbis-ports/ps4-abi-console-run"
RUNROOT="$(mktemp -d /private/tmp/t2-ipmi-c46.XXXXXX)"
mkdir -p "$RUNROOT/hardware"
ln -s "$PWD/tests/experiments" "$RUNROOT/hardware/experiments"
ln -s "$ABI/abi-core" "$RUNROOT/abi-core"
ln -s "$ABI/pins.toml" "$RUNROOT/pins.toml"
shasum -a 256 tests/experiments/t2_ipmi_c46.c > "$RUNROOT/source.sha256"
"$ABI/target/release/ps4-abi" run t2_ipmi_c46 --no-send \
  --root "$RUNROOT" --out "$RUNROOT/build"
# SUPERVISOR ONLY: this next command contacts the configured console.
"$ABI/target/release/ps4-abi" run t2_ipmi_c46 \
  --root "$RUNROOT" --out "$RUNROOT/build" --timeout 75 \
  --hardware "$RUNROOT/records" --captures "$RUNROOT/captures"
```

The prepared, verified root for this delivery is
`/private/tmp/t2-ipmi-c46.Bo8U8h`. The exact supervisor invocation reusing it is:

```sh
"$HOME/src/orbis-ports/ps4-abi-console-run/target/release/ps4-abi" run t2_ipmi_c46 --root /private/tmp/t2-ipmi-c46.Bo8U8h --out /private/tmp/t2-ipmi-c46.Bo8U8h/build --timeout 75 --hardware /private/tmp/t2-ipmi-c46.Bo8U8h/records --captures /private/tmp/t2-ipmi-c46.Bo8U8h/captures
```

This uses the supervisor's existing configured console settings; no target
address or credentials are invented. The 75-second recorder timeout is a
capture limit, not kernel cancellation. The scratch root's provenance stamp
is `unknown`; preserve `source.sha256` and the printed payload SHA-256 with
the private capture. No `.expected` output, ABI fact or implementation result
is manufactured in advance.

Delivery validation (**HOST/BUILD only**, not retail evidence):

* Exact `ps4-abi run t2_ipmi_c46 --no-send` passed with pinned **LLVM 22.1.8**
  and the normal `-Wall -Wextra -Werror` freestanding build. ELF entry is
  **0**, no relocation section contains entries, and no allocated writable
  section contains bytes; only `.text`/`.rodata` contain allocated bytes.
  The independent `tests/orbis/build.py` payload checker also passed.
* Clang static analysis completed with **no findings**. ASan/UBSan offline
  doubles ran the payload's control flow with both retained-head/requested-bit
  and consumed-head/whole-word policies, plus server-name collision, dispatcher
  thread-create failure and helper thread-create failure. All five reclaimed
  their fake objects/threads and balanced constructors/destructors; collision
  and dispatcher failure created **no client**. The first two produced complete
  observations with different outcomes; failure paths remained incomplete.
  These artificial policies test the **probe**, not console semantics. The
  scratch adapter replaces all syscall/module/thread entry points; none of
  these executions can contact a console or load Sony code.
* `git diff --check`, no-index whitespace checking of the new source and
  updated document links passed. No production kernel/contract, architecture,
  ADR, pin, build patch or shared FreeBSD file changed. No bd, console run,
  commit, push or parent logs operation was performed.

Artifacts: `/private/tmp/t2-ipmi-c46.Bo8U8h/{build,no-send.log,analyze.log,source.sha256}`;
offline adapter/model logs: `/private/tmp/ipmi-c46-offline/`.

| Delivered artifact | SHA-256 |
|---|---|
| `tests/experiments/t2_ipmi_c46.c` | `44d6436394f37f56dea2a5920c36b5cebd6bb1668af763876a287f93fa790a0e` |
| `build/t2_ipmi_c46.elf` (30768 bytes) | `d360e7fedb3ee3f534d39311e3de2c4b4ad09ea80ea8b34067c8c8785a316fe2` |
