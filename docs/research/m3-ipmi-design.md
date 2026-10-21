# M3 — design of the Sony IPMI 622 transport

`op-gf6.16`, `m3/ipmi`, 2026-10-20. **DESIGN ONLY**; no implementation and no console measurements.
**READ** = reading of local sources/images of 11.00; **MEASURED** = an existing measurement;
**DESIGN** = a proposed decision, not a fact about Sony; **UNKNOWN** = a condition to be settled.
Syscall numbers are decimal; all `op` values and record types below are hexadecimal.

## 1. Scope and evidence

- ABI basis: [S22 §2–4, §8](s22-ipmi.md), including the block sizes and config,
  `DataInfo` 16 B, `BufferInfo` 24 B; the whole operations table is not repeated here.
- The owner's decision in [08](../architecture/08-services-ipc.md) replaces the replacement
  recommendation from S22 §7: the servers are the original SceSysCore/SceShellCore.
  The kernel does not interpret the Lnc/UserService methods and does not produce appId/game status.
- [03](../architecture/03-personality.md), [11](../architecture/11-contracts.md):
  contracts with evidence, size/offset assertions, status `partial` until the ABI is confirmed;
  the 622 stub in orbdata alone does not prove the kernel's six arguments. `cookie` is not a fixed magic.
- [ADR-010](../adr/ADR-010-minimum-moving-parts.md)/[011](../adr/ADR-011-hooks-and-patches.md):
  adapter and objects in `sys/compat/sce`, without a transport daemon and without FreeBSD patches.
  New uses of internal APIs must be added to the ADR-011 register during implementation.
- **READ, lifetime:** `sce_namedobj.c` separates copyin/allocation from `sp->lock`;
  `sce_dmem.c` accounts for image resources and releases VM references; `sce_dynlib.c` has
  `sce_proc_hold()` under `PROC_LOCK`, detach in `sce_proc_free()`, the final release later.
  `orbis_sysvec.c` calls detach through `sv_onexec_old` and `sv_onexit`.
- Additional **READ**: the local `libSceIpmi.sprx`; `Ipmi+offset` means a VA relative to the base,
  as in S22. Below only facts of behaviour, without Sony bytes or implementation.

## 2. Namespace, KID, objects and lifetime — DESIGN

**Namespace:** one `sce_ipmi_domain` per console, anchored in the parent jail
`opsupervisor`; the service jail and the subordinate title jails from [07](../architecture/07-files-devices.md)
share the domain. Concretely: the highest jail below `prison0` is the root of the domain,
descendants inherit it, and two such roots are isolated. `prison0` has a separate domain.
This is a scope per jail tree, not a global host scope and not per exact `cr_prison`.
The supervisor must create titles under a common root; independent top-level jails will not
see the same services. Jail OSD and domain references, without a new management syscall.
Moving a process to another domain is rejected by `PR_METHOD_ATTACH` as long as it has objects.
This is an OpenProspero policy; PS4 gives no measurement of the FreeBSD jail topology.

The name table contains only the published `server`; a client name points to the connect target,
and several clients may point to the same name. Names are compared exactly after `copyinstr`;
a duplicate server is resolved atomically. The length limit and the create permissions are unmeasured.
A shared domain gives visibility of an endpoint, not the right to serve it: create/connect/metadata
check owner, type, relation and authinfo (08), without automatic access for UID 0.
Do not invent caps bits; the lack of proof of a policy means an explicit `partial` scope.

| Object | Owner and state | References / access |
|---|---|---|
| `server` | image of the registering process; `LIVE/CLOSING/DEAD` | publication of name/KID, operations in progress; the connection list holds no reference |
| `client` | image of the creating process; `NEW/CONNECTING/CONNECTED/DISCONNECTED/CLOSING/DEAD` | KID, operations; config and target name as copies |
| `session` | image of the server; first unbound, then bound by connect | KID, operations; the owner does not pass to the client |
| `connection` | server/client/session relation | holds references to the ends; removed explicitly on close, without a back cycle |
| `request` | connect/disconnect/sync; `QUEUED/DELIVERING/DELIVERED/DONE/CANCELLED` | publication, recipient reservation, waiter; single completion |
| `async_context` | client and a concrete connection generation | publication, server in progress; result until receipt/cancel |

KID: `uint32_t` in the ABI, `0xffffffff` = −1/none, every success satisfies signed ≥0 (**READ**, S22).
The domain allocator issues opaque values `1..INT32_MAX`; 0 is never issued.
No packing of the type as in namedobj 557 and no disclosure of PID/address. A monotonic counter,
no reuse within a live domain; exhaustion gives an error, never a wrap.
The internal owner/connection generation protects also the pending request and context against ABA.
This is not a claim about Sony's allocation; the numbers between runs are not a contract.

An index of KIDs is shared by the domain, but a lookup requires the owner or an explicit peer relation
allowed for the given operation. A guessed KID gives no right to destroy/reply.
Connect looks up a foreign server by name and takes a reference; it does not search through another process's `p_emuldata`.
The peer PID comes from the identity captured by the kernel, not from a client argument;
the PID is not used as a persistent reference. Metadata cannot point to a new process after PID reuse.
`object`, `userData`, `event-handler` from the config are opaque userspace values:
the kernel does not call them; it returns them only to the correct address space.
`getServer` of a session must recreate the object of the server library, not arbitrarily return a KID.

The KID publication holds one reference; the name index and the owner list do not hold references.
The list of active connections in the domain holds a reference, removed on close;
request/context holds a reference to the connection, its request lists do not hold references.
The pending registry of the domain holds the request/context until a terminal state/receipt of the result;
owner and OSD hold the domain, and detach removes publications before releasing their references.
Lookup under the lock takes a reference before dropping it. Destroy removes the publication,
closes the connections and wakes everyone, and the memory disappears only after the last `release`.
The owner is a separate refcounted context of the image in `sce_proc`; a request does not keep it alive
through the cycle `owner → request → sce_proc`. Do not keep raw `proc/thread` after the syscall.

Exit and a successful exec (also a transition to the native ABI) invalidate all KIDs of this image,
remove names, cancel contexts/queues, detach sessions and wake peers.
**Detach must start the close immediately**, before the final `sce_proc_release()`:
deferring it to the last reference would deadlock a waiter waiting for peer death.
After the client exits, a live server keeps its own name; after the server exits, the client may keep
its `DISCONNECTED` object, but the old session/context do not connect to a new server of this name.
Only references needed to finish the cleanup survive, without access to the old VM.
Fork/inheritance is **UNKNOWN**, separate task `op-s98.9`; do not copy KIDs from the namedobj table.
The first test runs two images from the supervisor, without relying on the unimplemented Orbis fork.

## 3. Data transfer, limits and waiting — DESIGN

622 only for Orbis sysvec: `ipmimgr_call(op, kid, result32*, args*, argsSize, cookie)`.
It has three channels: the syscall errno, `result32`, and the method result/handshake (**READ**, S22).
The adapter copies a block of the size right for the op, then the config and the descriptor tables;
it checks multiplication/sum overflow, counter ranges, capacity and indices before allocation.
Server/client/session config `0x38/0x150/0x10` and the offsets are taken from S22, not from the host C++.
Do not treat the library's scratch estimates as kernel limits.

Client `copyin` of inputs → kernel buffers → `copyout` in the server's call 201;
server `copyin` of the response → kernel buffers → `copyout` in the client's call.
Snapshot the client's descriptors once; for dispatch encode data, lengths and capacity,
not foreign addresses. The serialisation format must match the library (§4).
The output address of a sync call is stored only for the active client syscall; after return/EINTR it must not be used.
Async 243 and message receives supply new local buffers on every call.
Do not map or pin a foreign VM; `object/userData` are not data buffers.

Before enqueue, reserve credit for metadata, inputs, the maximum response and the scratch copies,
so that a full queue cannot prevent a reply. The count/bytes limits apply simultaneously
per client/queue, owner and domain; also `DELIVERED`, undelivered results and temporary copies
are accounted for. Result memory is charged to the client; the sender pays for the message until it is received.
Reservation under the lock, allocation outside it, re-validation of the state, rollback on error.
After disconnect/exit every credit must return, even with an undelivered `result32`.
Proposed protective ceilings (**not Sony**): 255 B names, 64 descriptors, 1 MiB payload
per request/message, 1024 outstanding per client, 4096 objects per owner,
1024 records per queue, 65536 objects per domain, 16 MiB per owner and 64 MiB per domain.
The config may request less, never bypass the ceiling; async reserves the result according to the client's config,
because 241 does not contain the output capacity. Reject excess response, do not enlarge the reservation.
The client config table holds 32 queue capacities; their units and flags need measurement.
Subject these ceilings to tests of traces from the original services; do not mark them as `MEASURED`.

Sync 320: enqueue → wait for reply 232 or a terminal state; only the server that owns the
session may reply, a reply completes exactly one request, actual-size ≤ capacity.
An unknown reply/cookie parameter may identify a slot; do not replace it with the "last request".
In the shown block 320 there is **no timeout ptr**: do not add an argument or a hidden limit.
If an invoke timeout follows from flags/config, implement it only after proof; the other wait/connect
calls have an explicit timeout. Internal waits handle deadline, signal, cancel and peer death.
Count the deadline once with the monotonic clock; further wake-ups do not renew the time.
The meaning of NULL/0, the units and the way the remaining time is written to the ptr are **UNKNOWN**.

Predicate loop + `cv_wait_sig`/`cv_timedwait_sig_sbt`; a signal does not mean a reply.
On timeout/EINTR remove the undelivered request; for a delivered one keep a tombstone
and reject a late reply without touching the client's outputs. Peer death closes the state and broadcasts.
**UNKNOWN, critical:** 201/400/320 are sometimes retried by the library after EINTR (S22 §2);
it must be measured whether Sony keeps the transaction or cancels it before return.
Do not return EINTR after delivery and then unconditionally execute the method a second time.
Before enabling retry, a measured way of resumption/cancel is required; a fingerprint of pointers
is not a safe identifier. `ERESTART` from a CV requires an explicit decision of the adapter.

Async 241 reserves a slot and the client's opaque 32-bit context; enqueue does not wait for the method.
242 writes the result and buffers in the kernel and only then raises the indicated event bits;
243 fetches the ready result, and only a successful delivery frees the slot (DESIGN, to be measured).
Take 444 into account after the dispatcher callback: separate the delivery confirmation from the final
result; the exact role of 444 and the parameters of 242/243 remain **UNKNOWN**.

Messages: separate FIFO per connection, direction and queue index; 251/252 are received by the client,
456/457 by the session, 253/254 send from the session, 255 empties the indicated queue.
Do not assume a symmetric send from the client, which S22 does not prove.
Blocking send/get wait for space/data; try returns the measured full/empty error at once.
A too-small buffer and EFAULT must not unconditionally lose a message; reserve the head for the time of
copyout, commit the dequeue after success, roll back on error (policy **DESIGN**).
Similarly 201 reserves the record and commits the receipt after a complete copyout; a partial
write to userspace is possible, but success or an irreversible resource must not be published.

Session flags 490–493: an indexed table of 64-bit bits in the connection, a common predicate for wait/poll
and set; the state is level-triggered, without losing a set before the wait. The AND/OR modes, clear, op 492,
reset after disconnect and atomicity of consume with respect to EFAULT require measurement, not a kqueue dummy.

## 4. Library dispatcher — READ and the required model

**READ** (`Ipmi+0x1d50–0x2004`, `+0x41b0–0x42ec`): the userspace thread constantly calls 201,
retries after EINTR, and after handling a record returns to receiving. `0x80020023` ends the loop;
`0xb0` is a handled record without a callback. An unknown kind may end in a trap.
The control record is at least 24 B: a read of kind u32 at +8, `dispatchKid` u32 at +12,
a local object pointer at +16; the full layout, the meaning of +0 and of the 201 mode are **UNKNOWN**.
Do not confuse the 32 B external block of 201 with the size of this record.

| Receive 201 | Userspace behaviour and the next call |
|---|---|
| kind 1 | connect callback, session creation via 4, then 212 with the handshake result (`+0x2200`, `+0x2487–0x24d1`, `+0x35d0–0x36ad`) |
| kind 3 | disconnect callback, then 222 (`+0x1ebf–0x1eef`) |
| kind `0x41/0x8041` | sync with several descriptors, session callback; reply 232 through the session API (`+0x25e0`, `+0x3a60`) |
| kind `0x43` | async, session callback and 444; result separately through 242 (`+0x2b10`, `+0x3ac0`) |
| kind `0x51/0x8051`, `0x53` | variants packing a single buffer sync/async (`+0x2de0`, `+0x3220`); do not reject as foreign |
| kind `0xa0` | callback on the local object (`+0x1e44–0x1e58`); the meaning of the event UNKNOWN |

**READ** (`+0x2606–0x2677`, `+0x2b3d–0x2ba6`): the dispatcher parses the payload with a header,
the numbers of inputs/outputs and inline lengths/data, not a table of foreign ptrs;
this library path checks up to 10 descriptors. This is a limit of the library, not proof from the kernel.
202 has a 24 B block: u32 at +0 and two u64 at +8/+16 (`+0x4299–0x42a0`).
Stop/wake uses the values 1,0,0 (`+0x34a3–0x34b1`, `+0x3576–0x3582`),
and the exit decision covers the library's local flag. Do not equate 202 with destroying the server.

**DESIGN:** the server's FIFO carries connect, disconnect, invoke and control; 201 sleeps
when there is no record, and reserves only one for one recipient. The kernel does not run
callbacks or its own dispatch thread. Replies 212/222 wake the right connect/disconnect;
232/242 correlate the session and request/context, not the TID of the receiving thread. Support many dispatchers.
Wake of 202 requires a durable control record/generation, so as not to be lost before entering the wait;
a reserved control credit allows stopping the dispatcher when the data queue is full.
The link `4 → pending_connect → 212` must follow from a measured ABI: block 4 carries no
explicit server/client KID. Do not add arguments and do not assume without proof
a link with the "last connect of this thread". The exact packing and binding block the first slice.

## 5. Event flags 538–546 and semaphores 549–556 — a separate task

Needed by the originals alongside the IPMI flags (**READ**, S22 §3/5/6 and [06](../architecture/06-processes-threads.md)).
Separate implementation beads are recommended; here only the project boundary, without assigning new IDs.
538 create, 539 delete, 540 open, 541 close, 542 wait, 543 trywait, 544 set,
545 clear, 546 cancel; 549 create, 550 delete, 551 open, 552 close, 553 wait,
554 trywait, 555 post, 556 cancel (**READ**, `contracts/orbis/syscalls.toml`, state `missing`).
The least code: named compat objects in the same console domain, handles per owner,
`mtx` + CV + a FreeBSD waiter queue; no new scheduler, daemon or changes to `_umtx_op`.
Do not pretend that 557 is a synchronisation register, or that a POSIX semaphore is identical to Sony's.
An event flag stores bits and the wait predicate; the semaphore count/max, wait takes the requested number
atomically, post checks overflow. Delete removes the name and wakes the waiters; close releases the handle,
cancel wakes the current waiters without automatically removing the name (**DESIGN, to be measured**).
Measure: attributes/FIFO/priority, AND/OR, clear mask vs clear bits, clear-on-wait,
single/multi-waiter, count/cancel outputs, timeout and lifetime after the creator's exit.
A named object may survive its creator thanks to other open handles (proposal), not an old handle
of the image after exec. S22 §8 measures only the IPMI flags; ordinary evf/sema require an extension of the experiment.

## 6. Locks and sleeping — DESIGN

One `domain.mtx` protects the indices, states, queues, reservations and counters; at the start
without separate session/request locks. All CVs of a given domain use the same mutex.
Short sections; copying and allocations must not serialise the whole console.
Phase order: jail/OSD or `PROC_LOCK` → taking a reference → dropping the lock →
`domain.mtx`. Do not nest `domain.mtx` inside `PROC_LOCK`, the prison lock or `sp->lock`.
Do not hold two domain mutexes; do not add a reverse path `sp sx → VM → object` of dmem.
Under the mutex only state transitions and broadcast; `copyin/out/instr`, `malloc(M_WAITOK)`,
authinfo/VM/OSD lookup and final destructors outside it. A CV releases it atomically when sleeping;
before sleeping the predicate is re-checked, after return the dead/generation/deadline is re-validated.
References keep the object alive during copyout and wait; closing does not wait for the userspace callback.
After detach there are no waits for a reply; module unload only after the domains and references are drained.

## 7. Errors: proof and proposal

**READ:** the kernel errno is translated by libkernel, not by the personality (03); `result32` is separate,
a negative method result, e.g. −7, is not an errno. S22 proves the retry `0x80020004` = EINTR
and the handling of `0x80020025` = errno 37 through connect; this is not proof of the cause of every return.
`0x8002004e` corresponds to errno 78/ENOSYS, not to client 78.
Additional READ of the loop: `0x80020023` (errno 35/EAGAIN) ends the dispatcher;
212/222 tolerate `0x80020002` (ENOENT). These are library branches, not a measurement of kernel conditions.
**DESIGN/ASSUMED:** EFAULT for a bad local buffer; EINVAL for layout/count/type;
ENOENT for a missing name/stale KID, EEXIST for a duplicate, EPERM/EACCES for policy;
EAGAIN for full/empty, ETIMEDOUT for the deadline, ECONNRESET for peer death,
ECANCELED for cancel, ENOMEM/ENOSPC for a limit. The `errno/result32` channel of each of them
requires measurement; do not freeze this list as ABI. Unknown op: explicit ENOSYS and tracing,
without success; the unimplemented diagnostic operations 10/12d/12e/271/372/473 are not no-ops either.
**Amendment 2026-10-21 (op-mol.10, architect decision):** op 10 is implemented as a traced
diagnostic event: size 0 or 64 validated, record copied in, result 0, SDT probe `sce:::ipmi-diag`
with kid and the record words, no state ([T2 IPMI op 0x10](t2-ipmi-op10.md)). A probe firing
counts as traced, not as a silent no-op. 12d/12e/271/372/473 stay `ENOSYS`.

## 8. Small implementation steps and test plan (nothing has been run here)

Dependencies `E1…E5` refer to the points of [S22 §8](s22-ipmi.md), experiment bead `op-5ry.58`.
`E+` is a needed extension that the current plan does not cover. The host checks the contracts,
behaviour fixtures and the build; the kernel's behaviour is proven by ATF/Kyua guest tests with Orbis images.

1. **Pipe create server/client → connect → sync invoke between two Orbis processes.**
   The minimal set 0/2/4/201/212/320/232 and destroy; contracts and lifetime in the same slice.
   Guest: own echo endpoint, two methods, connect 0 and a separate rejected handshake −7,
   method result separately,
   canary and 0/1/15/16/17 B, two descriptors; no special handling of `0x30013`.
   Host: ABI assertions, serialisation round-trip fixture, build of the personality and tests.
   Dependency E1/E3/E5: six arguments/cookie, record 201, packing and session binding,
   PID, pointer isolation; two threads from E3 do not replace E5. Without these results the slice stays `partial`.
2. **Wait/cancel/cleanup and resource limits.** Guest: signal during 201/connect/invoke,
   peer exit/exec, destroy during reply, late reply, EFAULT on each copyout,
   full/timeout and counters returning to zero. Host: error/time fixtures, build with INVARIANTS/WITNESS.
   E4/E5 + E+: EINTR before/after delivery, restart, exec, race ordering, partial copyout,
   config limits; E4 alone does not establish exactly-once for invoke or its timeout.
3. **Namespace, metadata and sync parallelism.** Guest: services in the parent jail, client in a child,
   an isolated second console, foreign/stale KID, PID/authinfo, many clients and dispatchers.
   Host: lookup/metadata fixtures and contracts 302/463–46b. E5 + E+: KID ownership,
   permissions/duplicates, parallel replies; FreeBSD domain isolation is tested only in the guest.
4. **Wake/stop and async.** Guest: 202 before/during wait, full queue, repeated receive,
   241/242/243/444, many contexts and results received in a different order, loss of a peer.
   Host: fixtures of kinds and contexts. E3/E4 + E+: all kinds, the role of 444, flags 242/243,
   result retry, multithreading and no loss of wake. Do not use the TID as the context ID.
5. **Message queues.** Guest: all send/get/try/empty, capacity boundaries, FIFO,
   EFAULT/too-small buffer, full + peer death. Host: size and index fixtures.
   E4 + E+: directions, config units, truncate/consume and empty with respect to the reserved head.
6. **Session event flags.** Guest: set before wait, AND/OR/clear, many waiters,
   async result before notification, disconnect. Host: mode/timeout output fixtures.
   E4 + E+: semantics of 491/492/493, reset, consume with EFAULT, indices and initial bits.
7. **Separate evf/sema and service integration.** Guest: 538–546/549–556 between processes,
   named open/close/delete/cancel, exit/exec and races. Host: ABI fixtures/build.
   E+ beyond S22: layouts and semantics of ordinary flags/sema; a dependency of the start of the originals, not of 622.
8. **Original SceSysCore/SceShellCore as transport recipients.** Guest: dispatcher loops,
   many endpoints, Lnc status/12 B, UserService notifications, reconnect/restart of services;
   Host: comparison with the behaviours of E2/E3–E5, op coverage report and SDT trace without payloads.
   E2 establishes the status and the three results, E+ the trace of the private ops/config/flags used.
   Boot also depends on the budgets/authinfo/devices from S22 §6; 622 alone does not close these dependencies.

## 9. Questions blocking the freezing of the contract

Full layout/control and payload of 201, binding 4/212, correlation 232/242 and the role of cookie/444;
kind `0xa0`, modes of 201 and the exact wake/stop of 202; FIFO between types, thread affinity of reply;
global KID on Sony, permissions/peer metadata, names and config limits;
retry after delivery, invoke timeout and remaining time; async consume/cancel and channel errors;
message truncate/empty, event consume/clear; survival of names after exit and inheritance after fork.
E3 may end with EPERM: keep such a result; it does not prove the ABI of dispatch and does not authorise
raising permissions. Without E5 and the E+ extensions, do not declare compatibility with the original services.
