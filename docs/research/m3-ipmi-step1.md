# M3 IPMI 622 — step 1

`op-gf6.16`, branch `m3/ipmi-step1`, updated 2026-10-21. Implements §8.1 of
[m3-ipmi-design](m3-ipmi-design.md), with the requested early wake/teardown work.
The syscall contract remains **partial**. The owner reports that the preceding
full gate passed, including all IPMI guest cases. The earlier review revision
addressed two P1 findings and a P2 EINTR finding; this follow-up fixes completed
reply ownership during teardown. This follow-up runs host/contract checks only;
the local build evidence below belongs to the earlier revision. No VM, console,
network, external FreeBSD tree change, commit, git, bd, or remote operation was
used in this follow-up.

## Review fixes (2026-10-21)

**Completed reply ownership.** Previously `ipmi_close()` and the server-request
sweep in `ipmi_remove()` finished every registered request with `ECONNRESET`
and result zero, including an already completed reply. An active `320` could
then copy that overwritten result after dropping the domain mutex. Terminal
DONE/CANCELLED state, errno and result are now immutable in `ipmi_finish()`,
which asserts that the domain mutex is held. Completion gives the reply to the
client; teardown may unpublish it and release the registry reference, but must
not replace its outcome. The active invoke snapshots the method result and
each actual length under that mutex before unlocking. Its existing syscall
request reference pins the immutable reply bytes through copyout and cleanup.
No extra payload allocation, lock, VM reference or foreign-memory access is
needed. Interrupted calls without an active waiter remain retained for retry
until teardown releases their registry reference.

The teardown audit includes client/session destruction through `ipmi_remove()`
and `ipmi_close()`, server removal and its remaining-request sweep, and image
exec/exit through `sce_ipmi_detach()`. Explicit server destruction still returns
`EBUSY` while a connection is live; forced image detach removes it. `520`
termination also finishes/unpublishes sync requests and shares the same terminal
immutability rule. Incomplete requests still cancel and wake with `ECONNRESET`.
Connect already snapshots its handshake result under the mutex; handshake
completion unpublishes its request. Disconnect and notifications copy only
local results after request release. Reply commit writes bytes/lengths only
while DELIVERED under the mutex, so no producer can rewrite a DONE reply.

The new host regression uses the existing copy gate to enforce completed reply
→ paused client copyout → teardown → resumed client copyout, with no timed
race. It covers session destroy, client destroy, server exit, client exit and
termination at payload, actual-length and method-result copyout, plus a reply
with no output descriptors (20 cases). Server destruction is checked for
`EBUSY` before close and succeeds after endpoint close while client copyout is
still paused. Assertions check signed method result `-7`, syscall success,
multiple reply buffers including binary data, actual lengths, unchanged
descriptor pointers/capacities, untouched output tails and request unpublication.
The harness teardown checks allocation/credit return. Before the fix, all 16
original destroy/exit cases deterministically returned result zero instead of
`-7`; the termination cases were added after the audit. Follow-up files changed:
`sce_ipmi.c`, `test_ipmi.py`, and this report.

**Admission and dispatcher progress.** Connect now checks `0x154 + data_size`
before allocating a connection or enqueueing. Invoke checks
`24 + 4*(input_count + output_count) + input_bytes + reserved_output_bytes`
before allocating/enqueueing. The endpoint envelope is
`max(server.input_size, server.output_size) + 0x100`: this follows the library
scratch allocation read in [S22 §3](s22-ipmi.md), rather than a measured kernel
admission rule. Both configured capacities participate. A server configured
with 768-byte capacities therefore has a 1024-byte envelope. `EMSGSIZE` is the
provisional choice closest to step 1's documented short-receive/oversize-reply
size error; neither S22's errno captures nor the console results measure
oversize connect/invoke admission.
This is **DESIGN**, not MEASURED, and requires the next console round below.

A dispatcher's smaller local `201.capacity` skips requests it cannot receive,
without consuming them, and selects the oldest eligible request. If none fits,
it returns `EMSGSIZE`; a capable dispatcher can still take the older request.
This provisional eligibility rule permits progress past a locally oversized
head while preserving ordering among requests that fit. Payload/control/result
copyout faults restore the complete request to QUEUED and broadcast under the
domain mutex, so an already sleeping second dispatcher receives it.

**Rollback audit.** Delivery commit/rollback, request unpublication, reply-copy
reservation release (including EFAULT), retry reservation release (including
snapshot failure/mismatch), and credit release all broadcast under the domain
mutex. Wake-copy rollback already did so. Finish/cancel, endpoint removal,
connection close and enqueue retain their broadcasts. No new lock or VM access
mechanism was added.

**Interrupted sync continuation.** A never-delivered queued call interrupted
by a signal is removed. Once delivery starts, interruption returns `EINTR` but
keeps the request registered and charged, in DELIVERING/DELIVERED (or QUEUED
again if the dispatcher subsequently faults). The connection owns it until a
matching retry consumes its reply or connection teardown cancels it. `232`
accepts a late reply normally and retains the completed reply even when no
client syscall is currently waiting. There is no permanent poisoned state.

Only one active invoke/retry may own the call, including its unlocked input
snapshot and output copy phases. A retry matches on the same connection,
method, input/output counts, each input length and bytes, and every output
capacity. Comparison uses the immutable packed request; pointers, descriptor
`actual` values, cookie and padding are excluded. The retry supplies fresh
local destination addresses, waits for the original reply if needed, and never
enqueues another request. A well-formed different request gets `EBUSY` until
the retained reply is consumed; so does an identical concurrent active retry.
A second signal retains the same call. Snapshot failure/mismatch releases only
the retry reservation. Client reply-copy faults retain the completed result
for another matching retry. A retry comparison snapshot reserves its input and
metadata, not a second maximum-reply allocation.

Successful client copyout consumes the reply and releases single-flight
admission. Thereafter any invoke, including identical bytes representing a new
call, executes normally. There is no measured transaction token to identify
retries after successful consumption. A client that abandons an interrupted
call must destroy its connection/client to release it; disconnect remains
`EBUSY` while a call is retained. These matching/error/lifetime rules are
**DESIGN**, not a claim about measured Sony restart semantics.

**Regression evidence.** Host tests execute production C with checked locks,
copies and CVs. They cover 2 KiB invoke/connect rejection at a 1024-byte endpoint,
framing-only and reserved-output overflow, exact-fit connect/invoke boundaries,
and subsequent work from a normal client. Separate tests prove that a smaller
dispatcher skips an ineligible head without losing it and that a second actual
sleeping dispatcher wakes after each of payload/control/result copyout faults.
The latter uses distinct thread identities, counted CV sleepers and a paused
copy; no spurious domain wake is injected to make it pass. EINTR tests cover
before/during/after delivery, retry before/after a late reply, different logical
requests, concurrent/repeated retries, retry snapshot/output faults, untouched
abandoned output buffers, and a subsequent different successful method.
All teardown paths check allocation and credit return.

The revised guest signal-invoke case keeps the client alive, retries the same
call, completes the rest of the normal matrix and disconnects. Its server must
observe exactly the normal 13 records, so an extra invoke delivery fails the
oracle. The runner releases the delayed reply only after the client reports
its interruption. Since general Orbis sigreturn 417 remains outside this
slice, the fixture checks EINTR/carry in the signal mcontext then uses compiler
setjmp/longjmp builtins to resume an active client frame. Only one SIGUSR1 is
sent; its blocked mask remains until process exit. This tests post-signal IPMI
continuation, not sigreturn or repeated guest signal-mask restoration.

Changed in this revision: `sce_ipmi.c`, host `ipmi_shim.h`/`ipmi_api.h`,
`test_ipmi.py`, `test_ipmi_guest.py`, `ipmi_guest.py`, guest
`ipmi_test.h`/`ipmi_client.c`/`ipmi_server.c`, and this report. Registration,
contracts, syscall tables, FreeBSD behavior and Prospero behavior are unchanged.

## Files

| Area | Files |
|---|---|
| Transport, ABI | `kernel/sys/compat/sce/sce_ipmi.c`, `sce_ipmi.h`, generated `sce_ipmi_layout.h` |
| Image lifetime | `kernel/sys/compat/sce/sce_dynlib.c`, `sce_dynlib.h` |
| Registration/build | `kernel/sys/modules/orbis/Makefile`; generated `kernel/sys/compat/orbis/{syscalls.master,orbis_proto.h,orbis_syscall.h,orbis_syscalls.c,orbis_sysent.c,orbis_systrace_args.c}` |
| Contracts | `contracts/orbis/{syscalls,types}.toml` |
| Guest | `tests/orbis/images/{ipmi_server.c,ipmi_client.c,ipmi_native.c,ipmi_test.h}`, `tests/orbis/{build.py,run.py,ipmi_guest.py}` |
| Host | `tests/orbis/{test_ipmi.py,test_ipmi_guest.py,test_namedobj.py}`, `tests/orbis/host/{ipmi_shim.h,ipmi_api.h}` |
| Evidence/KPIs | This note; new dependency row in `docs/adr/ADR-011-hooks-and-patches.md` |

## Implemented behavior and measured bytes

Operation numbers here are hexadecimal; syscall **622** is decimal.

- `0/1`, `2/3`, `4/5`: server/client/session create/destroy, copied names/config,
  opaque object/userData values. The complete 24-byte create block is copied
  even for the measured outer size **23**. Other short blocks are rejected.
- `400 → 201(kind 1) → 4 → 212`: connect with separate signed handshake result,
  including rejected `-7`; success requires a bound server-owned session.
- `320 → 201(kind 8041) → 232`: descriptor **mode 1**, input and output arrays
  snapshotted once, independent method result, and per-buffer actual lengths.
  `320.mode` is at +40; **232.count is at +4 and mode at +16**.
- `310 → 201(kind 3) → 222`: disconnect and wake the waiting client.
- `202 {1,0,0}`: persistent, allocation-free `b0` wake, including before 201;
  `520`: `a0` notification while retaining the connection until disconnect or
  destruction. Repeated pending wakes coalesce (DESIGN).
- Small getters `302`, `465–468`: captured client PID, server-local object and
  owner-local userData. No foreign process lookup or pointer dereference.
- Every other op, descriptor mode, receive optional mode, or wake mode returns
  `ENOSYS` with `sce_unsupported`; async, queues, session flags and evf/sema
  remain outside this slice. Native FreeBSD's syscall table is unchanged.

**MEASURED sources:** [s22-console-results](s22-console-results.md) and
`tests/experiments/s22_ipmi_{all,wake,lnc,err_name,err_kid,err_size}.app.expected`.
The host replay compares the complete captured 256-byte control and 1024-byte
payload windows in `s22_ipmi_all`, normalizing only KID, PID and the previously
supplied session identity. It discards incomplete windows from the documented
single-descriptor capture gap. Guest fixtures check complete windows, including
A5 tails, for the corresponding two-process sequences.

| Kind | Wire writes reproduced from complete captures |
|---|---|
| all | 24-byte control: u64 size, u32 kind, u32 dispatch KID, u64 zero; control tail untouched |
| `1` | `0x154` bytes plus connect data: captured PID at +0; sync/async counts and capacities at +8..+0x37; zero +0x38..+0x3f; queue count +0x40, capacities +0x48; zero trailing fields and connect length +0x150 in the empty-handshake fixture. Client object/userData addresses are absent. |
| `8041` | session identity u64, PID u32, method u32, input/output counts u32, then each input's u32 length and bytes **without padding**, then u32 output capacities. Control size includes reserved output bytes, which are **not written** to the receive payload window. |
| `3` | 8 bytes: server-local session identity; client KID in control |
| `a0` | 8 bytes: server-local session identity; session KID in control |
| `b0` | size 0, KID `ffffffff`, no payload write |

The client matrix covers one/two descriptors and lengths 0/1/15/16/17. The
server's `0x30013` test response is the measured opaque 12-byte blob
`0e2c00600125006005000000`, with method result 0. **Only the own test server**
supplies it; the kernel does not interpret any method or service name. This is
not an app-status implementation or a replacement for SceShellCore/SceSysCore.

## Decisions relative to the design note

**Namespace and ownership (DESIGN):** jail OSD anchors one domain in the highest
jail below prison0; descendants share it, independent roots and prison0 are
isolated. Names publish servers only. KIDs are monotonic `1..INT32_MAX`, never
reused or wrapped during a domain's lifetime. Lookup checks owner/type; 212/222
additionally permit only the server owning the peer client's connection. PID
is captured identity, not a reference to a reusable process slot. UID 0 gets no
ownership bypass. Title-created endpoints are allowed, as measured. Additional
Sony authinfo-based endpoint admission/privilege rules are unknown; this slice
does not invent capability bits or expose guessed privileged metadata.

An image that selected a domain cannot attach to a different jail tree even
with zero published KIDs: an outstanding operation or credit reservation may
still exist. This is deliberately stronger than the note's live-object-only
attach restriction. Same-tree attach remains allowed. Jail behavior is covered
by host OSD doubles, not by a running-jail test.

**Lifetime/locking (DESIGN):** image owner references are independent of
`sce_proc`. Publication holds objects; a domain's connection list holds
connections; connections hold endpoints; requests hold their endpoints,
connection and payer. Weak backlinks do not form ownership cycles. Exec/exit
clears `sp->ipmi` under its sx, then closes it **before** final `sce_proc_release`.
Tests hold an extra process-state reference and verify immediate IPMI detach.
The existing sysvec exec/exit hooks provide both paths. No fork state is copied.

The domain mutex protects state/indexes/accounting; CV waits release it.
PROC/prison/sx locks are released before acquiring it. Copyin/copyout,
M_WAITOK allocations, and final destructors occur outside it. Garbage remains
charged until its storage has actually been freed. Every lookup/copy reservation
holds references across unlocked phases. No syscall stores another process's VM,
proc or thread pointer, or touches its p_emuldata.
Terminal outcomes are immutable even when still registered. Client reply
metadata is snapshotted while locked, and its syscall reference retains the
immutable payload until copyout finishes, including after teardown unpublishes
the request.

**Credits/limits (DESIGN, not Sony limits):** reserve metadata, packed inputs,
maximum reply and a second reply-copy buffer before allocation/enqueue; recheck
liveness and single-flight admission afterwards. Limits are 255 name bytes,
64 descriptors, 1 MiB per input aggregate/output aggregate, 4096 allocated objects
per image, 65536 per domain, 16 MiB per image and 64 MiB per domain. Retired objects,
DELIVERED requests, retained interrupted calls/replies and temporary copies
remain charged.
Client config may lower byte limits; endpoint envelope admission additionally
bounds complete packed receive sizes. This step admits one sync request per
connection even if sync_count is larger. Wake storage is embedded in the server,
so payload saturation cannot prevent `202`. Replies never expand reservations.

**Correlation/concurrency restriction (DESIGN):** no measured transaction token
exists in 232. A connection therefore admits one sync request, returning EBUSY
for another. Session creation requires exactly one unbound, delivered connect
on that image's current dispatcher TID; multiple candidates return EBUSY, no
candidate ENOENT. Reply 212 still names the actual client KID. Same-dispatcher
binding is the measured fixture sequence, not proof of Sony's general thread
rules; arbitrary cross-thread session construction remains unsupported.

**Wait/error policy (DESIGN except listed measured errors):** timeout pointers
are uint32 microseconds, NULL infinite, zero poll. A single absolute monotonic
deadline survives broadcasts. Missing-name timeout is EAGAIN (MEASURED);
successful disconnect writes remaining timeout zero (MEASURED). Other timeout
writeback behavior is provisional. 320 has no timeout or hidden deadline.

CV ERESTART is translated to EINTR. A never-delivered queued interrupted sync
is removed. Interruption during/after delivery retains the call and its late
reply for a matching retry, as specified above. Late replies never access client
output addresses, which exist only in the active client syscall.

Peer death cancels incomplete requests with ECONNRESET and wakes predicates;
an already completed reply remains the active client's result. Destroy server with a live
connection remains EBUSY, also after A0; stale KID is ENOENT (both MEASURED).
Malformed layouts/counts use EINVAL, copy faults EFAULT, short receive/oversize
reply EMSGSIZE, ownership EPERM, duplicate server EEXIST and exhausted credits or
KIDs ENOSPC (DESIGN). Syscall errno, result32, handshake result and method result
are separate. Deterministic errors preserve result32; cancellation before reply
completion never publishes invoke success. Teardown after completion allows the
client's pinned reply copyout to finish successfully. Receive commits
DELIVERED only after payload, control and result32 copyout; copy faults restore
QUEUED. Reply faults permit retry. Failed create result32 copyout removes the
publication/name, without reusing its consumed KID.

## Validation and evidence levels

**HOST EXECUTION:** production `sce_ipmi.c` is compiled with checked pthread
mutex/CV, OSD and copy doubles, rather than reimplemented as a Python state
machine. Checks include complete console windows; descriptor round trips;
separate results; EBUSY/EAGAIN/ENOENT; owner and jail-tree isolation; no KID reuse
or overflow; config/result/receive/reply faults; object and byte limits; credit
return; persisted wake; spurious wake deadlines; EINTR before/after delivery;
paused-copy cancellation; death during reply copy; and both peer-death cases.
Every teardown checks that all tracked allocations and domain credits return.
`test_ipmi_guest.py` checks runner syntax, marker counts, failure rejection and
independent image launch commands. `test_namedobj.py` covers actual process-table
detach-before-final-release code with an IPMI lifetime double.

**BUILD:** all three own freestanding guest executables build. The earlier
implementation compiled all 19 translation units in orbis/Makefile against local
FreeBSD stable/15 headers and linked one relocatable object, using temporary
output directories. This revision recompiles IPMI normally and with
INVARIANTS/INVARIANT_SUPPORT/WITNESS defines. This is not a booted kernel,
loadable-module runtime check, or runtime WITNESS result.

**GUEST FIXTURES (revised signal case built, not run here):** `run.py` starts the two Orbis images from the
native shell, with bounded waits and kill/reap cleanup. Scenarios are normal,
rejected handshake, terminate/A0, kill server during 320, kill client holding a
delivered request, SIGUSR1 during delivered 320, blocked 201, and missing-name
connect. The SA_SIGINFO handler checks EINTR/carry in the saved native amd64
mcontext. Receive/connect handlers exit directly; invoke resumes through a
nonlocal continuation and completes further calls, as described above.
The native image ignores SIGSYS and verifies native 622 rejection. No guest
execution was performed in this revision.

Host commands (no VM or network):

```sh
python3 -m unittest discover -s tests/orbis -p 'test_*.py'
python3 -m unittest discover -s tools/contracts -p 'test_*.py'
python3 tools/contracts/contracts.py check
```

Earlier review revision result: 177 Orbis host tests, 3 skipped; 97 contract tests passed;
`contracts.py check` passed. All three guest images built with pinned LLVM
22.1.8. Production `sce_ipmi.c` compiled against the local FreeBSD stable/15
headers both normally and with INVARIANTS/INVARIANT_SUPPORT/WITNESS. A local
whitespace scan passed. Existing resource warnings from unrelated helpers did
not fail the suites. The changed guest scenario was built and its runner/oracle
host-tested, but was **not run in a guest in this revision**. The earlier
19-translation-unit/relocatable-link result above is historical evidence, not a
new full-module build.

Completed-reply follow-up result: 178 Orbis host tests ran successfully
(3 skipped), including all 20 deterministic completed-reply/teardown cases;
97 contract tests passed; `contracts.py check` passed. The host suite compiles
production IPMI C with `-Wall -Wextra -Werror` and checked copy/lock doubles.
Existing resource warnings from build/subprocess helpers did not fail the
suites. A whitespace scan of the three follow-up files passed. No separate
FreeBSD kernel build or guest execution was performed for this follow-up.

## Open questions

The contract stays partial until two-process guest execution and further Sony
measurements. Unknowns include general 4/212 binding/thread affinity, parallel
sync correlation and mode 0, nonzero connect-config field mapping and handshake
data, authinfo admission, wake multiplicity/stop modes, complete A0 lifecycle,
errno channels for unmeasured cases and timeout pointer/writeback rules. No
compatibility claim is made for the entire original service boot chain. Async, queues, session flags, evf/sema and fork remain later steps.

Next console round must measure:

- Oversize connect and invoke errno, exact framing/reserved-output accounting,
  and how both server capacities determine the actual admission envelope;
  include exact fit and one byte over, with subsequent normal-client progress.
- Small dispatcher buffers versus queued larger requests: skip/ordering,
  retention, errno, and progress with multiple dispatchers after EFAULT.
- EINTR before/during/after delivery and late reply before/after retry; verify
  whether Sony matches by logical bytes, pointers, thread, cookie or another
  context, and what happens for a different request on the occupied connection.
- Identical concurrent retries, repeated signals, client copyout failure,
  completed-but-unconsumed reply lifetime/credits and connection teardown.

Per the current owner instruction, no git or bd commands were invoked and no
commit, push, or issue status update was attempted.
