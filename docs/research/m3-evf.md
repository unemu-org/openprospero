# M3 event flags 538–546 (`op-gf6.17`)

Implementation on `m3/evf`, 2026-10-21. All nine records are **partial**.
The immediate blocker is libSceNpManager's create returning ENOSYS in the VM
([eboot blockers §20](s98-17-eboot-blockers.md#20-part-b-runs-12-and-13)).
This change implements the raw Orbis ABI in `sce_evf.c`; it does not establish
that NpManager, SysCore or ShellCore now completes startup.

## Evidence and the named-open limit

**MEASURED, PS4 11.00:** `s22_sync_all.app.expected` shows create of `OpS22Evf`,
attr `0x21`, initial bits 0 succeeding; public open immediately returns
`0x80020003` (ESRCH), with intact guards; delete succeeds. The run aborts before
any EVF predicate, clear, timeout, cancel, multi-waiter or priority subcase.
See [S22 console results](s22-console-results.md). `s22_evf_sema.expected` is
empty; expected constants in `s22_evf_sema_impl.h` are experiment hypotheses,
not measurements. The delete experiment explicitly joins finite waiters before
deleting and drops the delete-wakes-waiter claim. Neither FIFO nor priority was
measured in these captures.

Accordingly, **open returns ESRCH**, including for a just-created `0x21` object
and in another Sony process. No undocumented attribute publishes a name. Names
are copied labels on private objects, and duplicate labels are allowed
(provisional). A successful two-process named-sharing test would contradict the
available evidence; the guest pair instead verifies the measured failure while
the creator is live. Once a publication rule is established, add name indexing
and per-owner open handles; do not weaken this oracle to accept either result.

## ABI and provenance

The authoritative syscall-number facts remain the orbdata references on records
538–546 in `contracts/orbis/syscalls.toml`, at lock `f35563c2bf5f`. The
`measured/ps4/libkernel/kernel.json#kernel.stub_calls.functions` entries and
`core.json#functions.<NID>` identify the forwarding wrappers. Reading the
PS4 11.00 libkernel code at these anchors resolves the raw register layout;
FreeBSD's same-number syscall prototypes are unrelated.

| Raw call | Arguments in register order | libkernel read anchor / NID |
|---|---|---|
| 538 create | name pointer, uint32 attr, uint64 bits | `0x231c0` / `BpFoboUJoZU` |
| 539 delete | uint32 ID | `0x23210` / `8mql9OcQnd4` |
| 540 open | name pointer | `0x23370` / `1vDaenmJtyA` |
| 541 close | uint32 ID | `0x233b0` / `s9-RaxukuzQ` |
| 542 wait | uint32 ID, uint64 bits, uint32 mode, uint64 result pointer, uint32 timeout pointer | `0x23240` / `JTvBflhYazQ` |
| 543 trywait | ID, bits, mode, result pointer | `0x232b0` / `9lvj5DjHZiA` |
| 544 set | ID, uint64 bits | `0x232e0` / `IOnSvHzqu6A` |
| 545 clear | ID, uint64 keep mask | `0x23310` / `7uhBFWRAS60` |
| 546 cancel | ID, uint64 replacement bits, int32 count pointer | `0x23340` / `PZku4ZrXJqg` |

Create moves public arguments 1/2/3 into raw arguments 0/1/2 at `0x231d3`–`0x231db`.
The public option pointer is checked for NULL at `0x231cb`, never passed to the
kernel. Public create/open sign-extend raw eax and store **eight bytes** into the
public handle output at `0x231e7` / `0x23388`. The raw kernel never accepts that
output pointer. Wait forwards five arguments and retries errno 4 at `0x2327d`.
The unused trailing registers reported by orbital analysis do not add arguments.
There is no EVF wire struct, packed parameter block, or userspace object layout
to add to `types.toml`. Generated `orbis_proto.h`, syscall tables and systrace
arguments come from the contract tooling. Native FreeBSD 538–546 retain their
own implementations; all EVF entry points also reject a non-Orbis sysentvec.

## Provisional state machine and exact implementation errors

The following policy is **DESIGN / ASSUMED**, not a claim of console parity:

| Operation / condition | Current behavior |
|---|---|
| Create | attr 0 defaults FIFO/single; low bits 1 FIFO, 2 priority; `0x10` single, `0x20` multiple; zero selector defaults single. Other bits or conflicting selectors: EINVAL. |
| Named open | ESRCH. This includes the measured `0x21` case. Bad name pointers: EFAULT; names without NUL in 256 bytes: ENAMETOOLONG. |
| ID lookup | Private to image owner and jail-tree domain; missing, foreign, closed/deleted IDs: ESRCH. |
| Set / clear | Set ORs bits; clear ANDs the supplied **keep mask**. Both accept all 64 bits. |
| Wait predicate | Low mode 1 AND, 2 OR; zero bits, other selectors/unknown bits, simultaneous `0x10` and `0x20`: EINVAL. |
| Completion | Return the complete pre-clear bit snapshot. Mode `0x10` clears all, `0x20` clears requested bits. NULL result discards the snapshot. |
| Trywait | EBUSY when unsatisfied; result remains untouched. |
| Single-waiter conflict | EPERM; it does not consume bits. |
| Timeout | Optional uint32 microseconds; NULL infinite, zero checks once; ETIMEDOUT on expiry, remaining time zero. Immediate success takes precedence over zero timeout. |
| Interrupted wait | EINTR, also translating ERESTART; no bit consumption, remaining time copied back. The public wrapper can retry without resetting its budget. |
| Cancel | Replace bits, count and wake currently pending waiters with ECANCELED (85); completed waiters keep their committed result. NULL count accepted. Future waits see new bits. |
| Delete / last private close | Unpublish ID, wake pending waiters with EIDRM (82). Closed IDs cannot be reused. |
| Exit / successful exec | Same removal as delete, before the final `sce_proc` reference disappears. No fork inheritance is introduced. |
| Allocation / waiter limits | ENOSPC. Copy faults: EFAULT. State already committed before a failed output copy stays committed. |

Waits use one absolute monotonic deadline, surviving spurious broadcasts. Time
remaining is written on completion, timeout, cancellation, deletion, interruption
and post-copyin lookup/admission failures; validation/copyin failures return
before changing it. Result bits are written only on success. User accesses are
exclusively `copyinstr`, `copyin`, `copyout`, outside the domain mutex. Cancel
commits its state before copying count; a bad count pointer does not undo wakeup.
Successful waits commit consumption before result copyout; a fault does not
restore bits. Output aliasing is not assigned additional semantics.

Set traverses the explicit waiter queue and commits snapshot/consumption under
the mutex. FIFO is enqueue order; attr 2 sorts by a thread-locked snapshot of
FreeBSD `td_priority`, smaller first, FIFO ties. This is a provisional fallback,
not a measured Sony priority mapping or a promise to track dynamic priority
changes. No scheduler change is needed. Cancel/delete cannot overwrite a result
already committed by set, even before the awakened thread resumes.

## Namespace, locking, lifetime and limits

A jail OSD slot holds an independent EVF domain at the highest jail below
`prison0`. Children share that domain; sibling top-level trees and prison0 are
isolated, as specified by [IPMI design §2/5/6](m3-ipmi-design.md). No daemon,
FreeBSD patch, extra module or global host namespace is added. A prison attach
hook refuses a change of jail-tree root once an image has an owner (EBUSY),
even with no remaining objects. Removal of the jail drops its OSD reference;
image owners and in-flight operations keep the domain alive until their cleanup
finishes. Process teardown removes every live object, so no name or object
survives the jail's last image.

IDs monotonically increase in the positive signed 32-bit range, with no reuse
within a domain lifetime. Exhaustion returns ENOSPC rather than wrapping and
aliasing stale IDs. This is intentionally unrelated to guessed Sony KID bits.
Object lookup is bounded by 8192 live or not-yet-reclaimed objects per domain;
each image may own at most 1024. Create reserves credit **before** M_WAITOK
allocation and revalidates owner/ID exhaustion before publication. Pending
allocations, deleted objects pinned by sleepers, and garbage awaiting final free
remain charged. Each object admits at most 1024 active syscall wait records
(on the threads' kernel stacks). Domain and owner allocation are each bounded
by existing jail/process/thread limits. No variable-size payload allocation.
These limits and their ENOSPC result need console measurement.

Publication owns an object reference. Every sleeper owns another. The object
owns an image-owner reference, and each active syscall pins its owner; the owner
pins the domain. Removing an ID does not free memory underneath sleepers.
Final destructors drain a garbage list outside the mutex and only then return
credits. The process detach hook runs before `sce_proc_release`, independently
of other holders of `sce_proc`. A terminal waiter never dereferences userspace
under a kernel lock. Lock order is credential/OSD or process reference, then
`sp->lock`, release, then domain mutex. No domain mutex is held with prison,
process, thread spin lock, or `sp->lock`, nor across allocation/copy/destruction.

## Validation and remaining console round

Host harness executes production `sce_evf.c` with checked pthread mutex/CV,
OSD, allocator and faulting-copy doubles (`test_evf.py`). It checks predicate
snapshots, high bits, keep mask, both clear modes, FIFO and priority contention,
single/multi waiter admission, timeout/spurious wake, cancel count, delete/close/
image teardown with sleepers, EINTR/ERESTART, bounds, stale IDs, foreign owner,
child/shared and sibling/isolated jail domains, attach denial and native rejection.
The existing process-lifetime host harness also compiles the updated detach hook.

Runner group `evf` includes a libc-free Sony image, kernel-wchan synchronized
worker scenarios for set/cancel/delete/close/EINTR, finite timeout and predicates,
a two-process named-open regression, and post-exit malloc accounting. The native
shell launches both Sony processes using `jexec sony`; no Orbis fork is assumed.
`--only evf`, `--only evf.c`, and syscall number/name selections use the same
packed plan and real contract anchors.

The 2026-10-21 correctness follow-up uses FreeBSD's `ustosbt`/`sbttous` for
microsecond deadlines and remaining-time write-back. The host shim uses FreeBSD's
32.32-second SBT representation and rounding, with a frozen clock to check a
`UINT32_MAX` budget and remaining time after success, EINTR and ERESTART.
Reintroducing either truncated `SBT_1US` conversion fails its regression test.

Cleanup accounting acquires the raw `vmstat -H -m` table and command status,
rejecting missing, malformed or humanized counters. The existing owner scenario
runs first because vmstat omits never-used malloc types. Both the baseline and
final sample must show exactly the one persistent jail domain; owner/object
leaks during setup also fail the check.

Follow-up validation: host suite **227 tests, 3 skipped, no failures**; contract
unit suite **97 tests, 8 skipped, no failures**. A test-runner guard skipped cases
that invoke git, as required by this session's instructions. Logs:
`/tmp/op-evf-review-host.log`, `/tmp/op-evf-review-contracts.log`.
The owner reports the full VM gate passed **188/188** on committed `7276dff`;
the follow-up changes still require the owner's VM gate run.

Next console round must isolate create-handle operations from named-open failure:

1. Establish publication attributes and any authinfo requirements, same-process
   and two-process open, duplicate names, close/delete ownership and creator exit.
2. Measure valid/invalid attr combinations (especially default 0 and 0x21),
   zero/overlong/NULL names, ID errors and quota errno.
3. Measure AND/OR snapshots, keep-mask clear, clear-on-wait modes, zero bits,
   bad modes/pointers and output mutation on all failures.
4. Establish cancel's exact errno/count/bits/output behavior and delete-with-
   queued-waiters errno; the existing delete experiment does not measure this.
5. Establish FIFO/priority order with confirmed kernel entry and competing
   clear-on-wait consumers, priority changes and single-waiter rejection.
6. Measure timeout units/writeback, NULL/zero cases, EINTR and wrapper retry,
   terminal set/cancel/delete/timeout races and bad output pointers.
7. Confirm exit/exec/fork and jail-domain policy against the console's equivalent
   process model; implement open-handle survival only after evidence exists.
