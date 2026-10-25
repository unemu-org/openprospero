# T2 IPMI step 7 — close, death and restart

2026-10-25. This note covers [plan §5, steps 7 and 8](t2-ipmi-plan.md#5-proposed-steps-28).
The evidence is the own-endpoint, raw-syscall lifecycle probe
[t2_ipmi_c7.c](../../tests/experiments/t2_ipmi_c7.c) and its
[recorded run 1](../../tests/experiments/t2_ipmi_c7.expected), plus the
supervisor's [C7b continuation](../../tests/experiments/t2_ipmi_c7b.expected)
for cases 13–17 and [C7c remeasurement](../../tests/experiments/t2_ipmi_c7c.expected)
of case 15, [C7d](../../tests/experiments/t2_ipmi_c7d.expected) of case 16,
and [C7e](../../tests/experiments/t2_ipmi_c7e.expected) of case 17, all on firmware `0x11008001`. **MEASURED** below means
these recordings, not a host model, VM result or original-service
acceptance. The kernel and own-peer host/guest fixtures now implement this
matrix; remaining design choices are labelled **ASSUMED** below.

## MEASURED — cases 1–17

Operations and record kinds are hexadecimal; errno values are decimal.
`S32 = 0xa5a5a5a5` and `S64 = 0xa5a5a5a5a5a5a5a5` are untouched
sentinels. `result32` is the syscall result destination, distinct from the
method/handshake result. Returned errors have RAX equal to errno and carry
1; successes have RAX/carry/errno `0/0/0`. Every returned call reports
`guards 1`. A killed call without a return has no measured errno, result
or output writeback.

For returned connect/sync/async-get/queue/flag calls below, method remains
S32, actual remains S64, data is unchanged and context is unchanged unless
the row says otherwise. Bits remain S64 except in case 7. Async submit
success writes a context (`context_changed 1`), leaves method S32, actual
S64 and data/bits unchanged. The timeout storage starts at 800000 µs;
unchanged storage is not proof that an operation consumes a timeout argument.

Successful setup connects in cases 2–7 and 9–17 have errno/result32 `0/0`,
handshake writeback **0**, and otherwise unchanged outputs. Their exact
remaining timeout appears in the final column. Creates, initial connect
record receives, session creation and accepts succeed in those cases.

| Case / scenario | MEASURED errno and result32 of lifecycle operation(s) | MEASURED output writeback and qualification | Setup connect remaining µs |
|---|---|---|---|
| 1 — server dies, connect held before accept | `400`: errno **37**, result32 **S32**; client destroy `3`: **0/0** | Connect handshake S32; timeout **726207**; other outputs unchanged. Connect record `1`, size 340, identity match 1 was received before server exit. End: observed 1, anomalies 0, cleanup 1. | — |
| 2 — server dies, sync receive gated closed | `320`: errno **3**, result32 **S32**; destroy `3`: **0/0** | Sync outputs unchanged, timeout **800000**. Entry seen, no return before action; delivery not established. End: observed 1, anomalies 0, cleanup 1. | 774916 |
| 3 — server dies, intended delivered sync | `201`: **0/0**; after child kill, `320`: errno **3**, result32 **S32**; destroy `3`: **0/0** | Receive kind **8041**, size 44, **identity_match 0**. Sync outputs unchanged, timeout **800000**. Intended delivery validation failed. End: **observed 0**, anomalies 0, cleanup 1. | 777250 |
| 4 — server dies, async receive gated closed | `241`: **0/0**; `243` before death: errno **35**, result32 **S32**; `243` after death: errno **3**, result32 **S32**; destroy `3`: **0/0** | Submit writes context. Both gets leave outputs unchanged, timeout **800000**. Submit returned before action; no receive delivery. End: observed 1, anomalies 0, cleanup 1. | 776949 |
| 5 — server dies, delivered async | `241`: **0/0**; `201`: **0/0**; `243` before death: errno **35**, result32 **S32**; after death: errno **3**, result32 **S32**; destroy `3`: **0/0** | Submit writes context; receive kind **43**, size 20, identity match 1. Gets leave outputs unchanged, timeout **800000**. End: observed 1, anomalies 0, cleanup 1. | 776283 |
| 6 — server dies during queue wait | `251`: errno **3**, result32 **S32**; destroy `3`: **0/0** | Timeout **765939**; actual S64 and data unchanged. No return before action; kernel wait order unproven. End: observed 1, anomalies 0, cleanup 1. | 777297 |
| 7 — server dies during flag wait | `490`: errno **3**, result32 **S32**; destroy `3`: **0/0** | Timeout **766506**; bits **0** (`bits_class 1`); other outputs unchanged. No return before action; kernel wait order unproven. End: observed 1, anomalies 0, cleanup 1. | 775762 |
| 8 — client dies while connect held before accept | Killed `400`: **unobservable**; survivor accept `212`: errno **2**, result32 **S32**; server destroy `1`: **0/0** | Connect record `1`, size 340, identity match 1 before kill; no child connect writeback captured. Accept has no logged method/timeout output. End: observed 1, anomalies 0, cleanup 1. | — |
| 9 — client dies, sync receive gated closed | Killed `320`: **unobservable**; survivor `202`, four `201`, destroys `5/1`: **0/0** each | Explicit `dying_call_return unobservable dying_writeback unobservable`. Drain records **a0/8 bytes** then three **b0/0 bytes**. A0 identity_match 0; B0 identity_match 1. End: observed 1, **anomalies 1**, cleanup 1. | 739933 |
| 10 — client dies, intended delivered sync | `201`: **0/0**; killed `320`: **unobservable**; destroys `5/1`: **0/0** | Receive kind **8041**, size 44, **identity_match 0**; child killed on validation failure, with no sync return/writeback or late reply captured. End: **observed 0, anomalies 1**, cleanup 1. | 741647 |
| 11 — client dies, async receive gated closed | `241`: **0/0**; pre-kill `243`: errno **35**, result32 **S32**; survivor `202`, four `201`, destroys `5/1`: **0/0** each | Submit writes context; get outputs unchanged, timeout **800000**. Dying return/writeback labelled **already-recorded**, referring to those completed calls. Drain: **a0/8**, then three **b0/0**; A0 identity_match 0. End: observed 1, **anomalies 1**, cleanup 1. | 740550 |
| 12 — client dies, delivered async | `241`: **0/0**; `201`: **0/0**; pre-kill `243`: errno **35**, result32 **S32**; survivor reply `242`: **0/0**; following `444`: **no ordinary return recorded** | Submit writes context; receive kind **43**, size 20, identity match 1; get outputs unchanged, timeout **800000**. Dying return/writeback labelled already-recorded. Fatal outcome below; no case.end or cleanup result. | 741148 |
| 13 — client dies during queue wait | Killed `251`: **unobservable**; survivor queue-send `254`: errno **22**, result32 **S32**; `202`, four `201`, destroys `5/1`: **0/0** each | No return before kill; dying return/writeback explicitly unobservable. Drain: **a0/8**, identity_match 0, then three **b0/0**, identity_match 1. End: **observed 1, anomalies 1**, cleanup 1. No queue-send output writeback beyond result32 is logged. | 743490 |
| 14 — client dies during flag wait | Killed `490`: **unobservable**; survivor flag-set `493`: **0/0**; `202`, four `201`, destroys `5/1`: **0/0** each | No return before kill; dying return/writeback explicitly unobservable. Drain: **a0/8**, identity_match 0, then three **b0/0**, identity_match 1. End: **observed 1, anomalies 1**, cleanup 1. No killed wait's bits or timeout writeback is observable. | 737518 |
| 15 — C7b, intended delivered EINTR and late reply | `201`: **0/0**; after cleanup kill, `320`: errno **3**, result32 **S32**; destroy `3`: **0/0** | Receive **8041/44**, **identity_match 0**. Sync outputs unchanged, timeout **800000**. No signal or late reply attempted. End: **observed 0**, anomalies 0, cleanup 1. | 777409 |
| 15 — C7c, validated delivery, EINTR and late reply | `201`: **0/0**; signal dispatch rc **0**; `320`: errno **4 (EINTR)**, result32 **S32**, 72601 µs; late `232`: **0/0**; disconnect `310`: errno **16 (EBUSY)**, result32 **S32**; destroy `3`: errno **16 (EBUSY)**, result32 **S32**; wake `202` and B0 receive `201`: **0/0** | Receive **8041/44**, **identity_match 1**. Sync returned before late reply; method S32, actual S64, timeout **800000**, data/context/bits unchanged. Late reply: **old_outputs_unchanged 1, returned_early 1, eintr 1, guards 1**, no invoke replay. Disconnect outputs also unchanged, timeout **800000**. All returned guards 1. SIGSYS tail after busy destroy; no case.end or completed cleanup. | 776667 |
| 16 — C7b, intended pending disconnect | `201`: **0/0**; after cleanup kill, `320`: errno **3**, result32 **S32**; destroy `3`: **0/0** | Receive **8041/44**, **identity_match 0** during prerequisite sync. Sync outputs unchanged, timeout **800000**. No `310` or `222` attempted. End: **observed 0**, anomalies 0, cleanup 1. | 776340 |
| 17 — C7b, partial same-name restart | `241`, async `201`: **0/0**; old-context `243` after server exit: errno **3**, result32 **S32**; reconnect: **0/0**; old-context `243` after reconnect: errno **22**, result32 **S32**; fresh sync `201`: **0/0**; after cleanup kill, `320`: errno **3**, result32 **S32**; destroy `3`: **0/0** | Submit writes context; async **43/20**, identity match 1. New publication and old-client reconnect both recorded as 1. Old-context gets leave outputs unchanged, timeout **800000**. Fresh sync **8041/44**, **identity_match 0**; sync outputs unchanged, timeout **800000**; `new_generation real_reply 0`. End: **observed 0**, anomalies 0, cleanup 1. | 772235 initially; **777453** on reconnect |
| 16 — C7d, validated pending sync and busy disconnect | `201`: **0/0**; pending-sync disconnect `310`: errno **16 (EBUSY)**, result32 **S32**; server wake `202`: **0/0**; following server receive path: **caller-fatal**, no ordinary return recorded | Sync **8041/44**, **identity_match 1**, entry observed and not returned before action. Disconnect method S32, timeout **800000**, actual S64 and data/context/bits unchanged; guards 1. Fatal **0xa0020320**, opt32 **0x02010006**, opt64 **0x1963700019637**; no `222`, sync return, case.end or completed cleanup recorded. | **777808** |
| 17 — C7e, complete same-name restart | Submit/async `201`: **0/0**; old-context `243` after server exit: **ESRCH (3)**/S32; actual same-name publication and old-client reconnect: **0/0**; old-context `243` after reconnect: **EINVAL (22)**/S32; new sync `201`, real `232`, `320`: **0/0**; `310`, `222`, destroys `3/5/1`: **0/0** | Async **43/20**, sync **8041/44**, both **identity_match 1**. Old gets preserve outputs and timeout **800000**. New sync writes method **-37**, actual **0x10**, data changed, timeout **800000**, context/bits unchanged. Disconnect writes timeout **0**, preserves remaining observed outputs. Both server children reaped status **0**, cleanup_kill **0**. End: **observed 1, anomalies 0, cleanup 1**, matrix **complete 1**, signal_restore **1**. | **777753**, then **775289** |


Entry plus delay is not proof of enqueue or kernel wait ordering. In cases
3 and 10, successful receive does not repair the failed identity check;
neither is a validated delivered-sync lifecycle result. The A0 records in
9, 11, 13 and 14 are measured, but the probe's receive validator has no A0 identity
branch. Its anomaly does not itself prove malformed retail A0 identity.
Four drain snapshots do not establish that the queue is empty.

## MEASURED — case 12 termination

The child client was killed and reaped with status 9 after the validated
async delivery and pending-get result. The surviving server's reply
`0x242` returned success, result32 0. The recording's final annotation says
the **next IPMI call**, `0x444`, with **opt32 `0x04440000`**, raised
**`0xa0020320 SYSTEM_INTERNAL_SERVICE_CALL_FATAL` in the caller**, ending
the payload host process. The source issues that call as the async
acknowledgement immediately after the reply.

This is a recorded caller-fatal outcome, not a returned errno, an ordinary
timeout, or evidence of a kernel panic. No acknowledgement result/output,
case-12 cleanup, matrix completion or case 13–17 measurement exists in run 1.
Cases 13–17 are recorded separately in C7b; they do not complete case 12. The
capture does not decode the manager's full precondition for the exception.

## MEASURED / READ — why C7b is incomplete and the probe correction

**MEASURED / READ:** cases 13 and 14 reach their kill-and-survivor-operation
sequence and report observed 1, with one anomaly each. As in cases 9/11,
that anomaly comes from A0's missing identity-validation branch, not a
failed wake, destroy, or buffer guard. C7b's final `attempted 5 observed 0
planned 5 signal_restore 1 complete 0` counts only cases for which both
the scenario returned complete and the parent's `c.bad` stayed zero
(`completed += done && !c.bad`). Thus neither 13 nor 14 contributes to
the aggregate observed count despite its per-case observed 1.

**READ — common precondition failure:** in the recorded C7b source,
`received()` grouped synchronous
`0x8041` with async `0x43` and compared `word_at(receive.data,8)` to
`METHOD`. The established [sync framing](t2-ipmi-step3.md#implemented-behavior-and-evidence)
places the **PID at +8 and method at +12**, whereas async's method is at
+8. The recorded `8041`, size 44, identity_match 0 is consistent with this
wrong-offset check; the log does not expose which individual conjunct
failed. In a server child, `received()` returns false and sends
`M_RECEIVED` with code **0**. The parent's `expect(M_RECEIVED)` immediately
returns false, entering the cleanup path, which kills/reaps that child and
joins the sync worker. This is an explicit rejected precondition, not an
expired pipe deadline or a measured transport timeout. The child's `c.bad`
is not carried in that packet, explaining the parent's anomalies 0.

- **15 in C7b:** rejection occurs before `signal.after_delivery`,
  `signal.returned_before_late_reply` or `late_reply` can be emitted. There
  is no measured EINTR, late-reply result or post-return output stability.
  The recorded errno-3 sync return (42699 µs) follows server cleanup kill;
  it is not an EINTR result or a sync timeout.
- **16:** the same rejection occurs during the initial delivered-sync
  prerequisite, before the `S_DISCONNECT` branch calls
  `disconnect_parent()`. Neither disconnect entry/return nor disconnect
  reply, EBUSY, or disconnect timeout is measured. The 40547-µs sync
  return is errno 3 after server cleanup kill.
- **17:** restart itself is reached: the first child exits with status 0,
  old-context get returns 3, a new server publishes the same name, the
  existing client reconnects successfully, and old-context get now returns
  **22**, without output writeback. The final fresh-sync receive fails
  validation, preventing `C_REPLY`/`232`; cleanup kill yields sync errno 3
  in 20607 µs. `real_reply 0` and observed 0 follow this final precondition
  failure, **not** the old-context errno 22: `restart_case()` does not use
  either get's result in its completion predicate. Its printed
  `no_old_method_replay 1` is a literal marker, not independent evidence
  that a fresh method completed or that every possible replay was excluded.

**Owner decision 2026-10-25 — correction applied for remeasurement:**
`received()` now validates synchronous `0x8041` separately from async
`0x43`. For the measured synchronous kind, it retains control target == own
session, payload session object at +0, handler at control+16 and all canary/bounds
checks, but compares **method at +12**, not +8. It requires the full sync
extent before reading its fields: for this zero-input/one-output fixture,
it verifies input/output counts **0/1 at +16/+20**, output capacity **16 at +24** and
control extent **44 = 28 + 16**. Async's method/context offsets remain
**+8/+12**; identity checks are retained. Low kind `41` keeps its existing
validation and does not inherit the 8041 layout without independent evidence.
The source-layout error is established by READ; C7c now validates the
corrected identity checks for case 15, and C7d/C7e validate the corrected case-16/17 prerequisites and outcomes. The same parser correction also applies to
the failed 8041 validation in run-1 cases 3 and 10.

The correction preserves the existing actual-kind `M_RECEIVED` response on
valid receive, so case 15 can signal and release the late reply, case 16 can attempt the
existing disconnect sequence, and case 17 can request the fresh reply.
Existing bounded waits, no-replay handling and completion predicates are
unchanged. [t2_ipmi_c7c.c](../../tests/experiments/t2_ipmi_c7c.c) selects
**15–17**; its supervisor recording measures case 15, then stops at the
cleanup failure below before reaching 16/17.

## MEASURED / READ — C7c case 15 and the cleanup SIGSYS

**MEASURED:** validated descriptor sync delivery precedes a successful
thread-signal request. Sync returns **EINTR (4)** before the late reply,
leaving result32/method S32, actual S64, timeout storage 800000 and
data/context/bits unchanged. The server's late `232` succeeds with
result32 0; the full old-output snapshot remains unchanged after the
reply, with intact guards and no invoke replay. Subsequent disconnect
`310` and client destroy `3` both return **EBUSY (16)** with result32 S32.
Disconnect leaves its observed output storage unchanged. This measures
busy retention after a delivered interrupted call and accepted late reply;
it does not establish how a subsequent retry would consume the reply.

The recording ends after destroy's EBUSY. Its annotation reports
**SIGSYS on GoldHENLoader**; there is no case.end, child-reap result,
signal-restore result or matrix end. Case 15's requested measurements
were obtained, but cleanup was **not completed**. Cases 16/17 were not
reached in C7c; their earlier partial C7b observations remain as recorded.
This is separate from case 12's manager-fatal compatibility decision.

**READ — offending cleanup path:** in the recorded source,
`server_child_case()` calls `cleanup_objects()`, which returns false on
the observed busy destroy. The next call is `fatal(c)`: it issues raw
kill `37` against the live own child, then `process_exit(1)` invokes
**raw syscall 1 from the parent payload host thread**. This bypasses
`pair_stop()`, child reap, watchdog join and normal return. The earlier
successful death cases instead used `C_EXIT` followed by raw exit **in
the fork child** and reap by the parent, or killed/reaped that child;
they did not raw-exit GoldHENLoader. Source tracing identifies the parent
raw-exit fallback as the trigger consistent with the annotation; the
recording itself does not print the faulting syscall number.

**Probe correction, not a new retail result:** on an EBUSY-only parent
destroy failure with a live own child, request that child's existing
`C_EXIT` path, reap it, and retry destruction of the parent's remaining
owned objects once. Preserve the original EBUSY observation; do not label
it successful destruction. If the request cannot be sent, use the existing
own-child kill/reap path. A still-failed destroy records retained objects,
marks cleanup 0 and stops the matrix before any fresh fork, restoring
signals and returning normally from the payload instead of raw-exiting
the host thread. The same parent cleanup helper covers restart cleanup.
Other fatal/watchdog paths are unchanged. This recovery is locally checked;
successful cleanup on retail remains unmeasured.

**Further probe diagnostics proposed, not applied:** carry a bounded
validation-failure classification in the private packet and parent
diagnostics, so a child identity failure cannot appear as anomalies 0.
Separately, recognize size-8 A0 in its own branch rather than routing it
through the unknown-kind identity failure. Validate its handler and payload
identity only against an independently established A0 layout; until then,
label its identity check **unverified**, without treating it as a successful
match or inventing an ABI rule. That addresses the classifier gap in 13/14
without discarding their measured survivor results. Existing recordings
remain unchanged.

## MEASURED — C7d case 16 and C7e case 17

C7d reaches a validated delivered sync and measures disconnect **EBUSY**, with
all its observed outputs unchanged. The server's wake succeeds. The capture
then records the cleanup kill attempt and the server-side
`SYSTEM_INTERNAL_SERVICE_CALL_FATAL` **0xa0020320**, opt32 **0x02010006**,
opt64 **0x1963700019637**. There is no returned `201`/`222`, sync completion
or cleanup result. The source's disconnect helper wakes the server and calls
receive to seek a disconnect record; no disconnect record was measured. The
capture does not resolve the exact ordering of receive, kill and exception.

**Owner decision, applied consistently with case 12:** reproduce this recorded
caller-fatal outcome for the server receive after EBUSY with a delivered,
still-running descriptor synchronous request. Do not return an invented errno or send a
successful `222`. A delivered interrupted call whose caller already returned
(case 15), ordinary EBUSY, unrelated clients, and stale acknowledgements do
not independently trigger either fatal path. This deliberately interrupts
the affected server and its other clients, without panicking the kernel.

C7e completes restart: the old server exits normally, the old async get returns
**ESRCH**, a genuinely new publication accepts the existing client, and the
old context then returns **EINVAL**. A fresh validated sync receives a real
new-generation reply: method **-37**, actual **16 bytes**, data changed.
Disconnect completes through the real kind-3 record and `222`, writes timeout
**0**, and both peers cleanly destroy their objects. This supersedes C7b's
failed final sync prerequisite; C7b remains historical partial evidence.

## IMPLEMENTED / ASSUMED — behaviour for step 7

These policies reconcile the existing
[steps 5/7 design](t2-ipmi-step57.md) with all five recordings. Host and VM checks are implementation evidence,
not additional retail measurements.
Keep syscall errno, result32 and method result separate. For the measured
returned lifecycle errors, preserve S32 result32 and unchanged outputs
except for the explicit timeout/bits writebacks above. Successful setup
continues to require actual publication, acceptance and handshake writeback.

| Case | Implemented behaviour and evidence boundary |
|---|---|
| 1 | Server loss during pending acceptance wakes connect with errno 37, result32 and handshake untouched, remaining finite timeout written. Release the pending connection; allow client destruction. |
| 2 | Server death wakes the gated sync caller with errno 3 and untouched result/output storage; release request storage and credits. Do not invent a sync timeout. |
| 3 | For server death after a genuinely validated sync delivery, propose the same errno-3/output policy as case 2. The captured failed identity validation leaves that delivery-specific conclusion ASSUMED; validate kind 8041 independently before claiming coverage. |
| 4 | Async submit succeeds with a context; pending get returns 35; after server death get returns 3, with no fabricated method result or output data. Reclaim pending slots and notifications. |
| 5 | Apply the same pending/dead-server get policy after validated async delivery; sever callback ownership safely on teardown and never replay the accepted method. |
| 6 | Wake queue wait on server death with errno 3, untouched result32/actual/data and remaining timeout. Release queued storage and wake all affected waiters. Exact remaining microseconds depend on elapsed time. |
| 7 | Wake flag wait on server death with errno 3, untouched result32, **zero returned bits** and remaining timeout; do not report a satisfied predicate. |
| 8 | Remove the dead client's pending connect; late accept returns errno 2 with untouched result32. Permit server destruction without resurrecting the client or session. No return is manufactured for the killed client. |
| 9 | Cancel the dead client's queued sync and release its credits. Deliver A0 to the owning dispatcher, using the server-local handler identity; retain 202/B0 wake semantics. Do not write the dead client's outputs. Exact A0 identity is not validated by this capture. |
| 10 | Apply safe delivered-sync cancellation on client death; a later server reply must not access dead client buffers or revive work. Propose stale-reply ENOENT (2), pending validation: this run did **not** measure a reply or its errno. |
| 11 | Reclaim the dead client's pending async context and slots, deliver A0 and retain B0 wake semantics. Preserve the already-returned submit/get outputs; no subsequent copyout to their old addresses. A0 identity policy needs separate validation. |
| 12 | **Owner decision 2026-10-25:** preserve successful reply 242 after client death, then reproduce the recorded caller-fatal outcome on the following acknowledgement 444 in that lifecycle state. Do not substitute a returned errno; reclaim state without replay or access to dead client buffers. The fatal path runs after syscall references and locks have been released. |
| 13 | After client death during queue wait, release its pending wait and queued storage without copying to dead output addresses. For the measured send-on-retained-session path, return **EINVAL (22)** with untouched result32; deliver A0 and preserve 202/B0 wakes. Do not generalize this to every stale KID or replace it with a claimed measured ENOENT. Session destroy remains successful. |
| 14 | After client death during flag wait, release the wait without fabricated bits/timeout writeback. Permit the measured flag-set on the surviving session with transport/result32 **0/0**; deliver A0 and preserve 202/B0 wakes, then allow explicit session/server destruction. This does not establish successful delivery to the dead client. |
| 15 | Match C7c's measured delivered-sync **EINTR (4)** with untouched result32/output storage, successful late `232` with no changes to returned output addresses, and subsequent **EBUSY (16)** from disconnect and client destroy with untouched result32. Retain safe ownership of the pending/replied request; never replay the accepted method. Release resources through peer teardown, but do not turn these measured busy operations into successful cancellation. Reply consumption on retry and exact reclamation boundaries remain ASSUMED. |
| 16 | Match C7d's pending-sync disconnect **EBUSY (16)** with untouched result32/outputs. A subsequent server wake/receive while that delivered sync is still active takes the recorded caller-fatal path with option **0x02010006**. This receive trigger is an explicitly scoped reconstruction of the recorded boundary; the recording does not resolve every internal exception precondition. Do not synthesize `222` or successful disconnect. |
| 17 | Match C7e: old async context **ESRCH** after server exit; real same-name republication and acceptance of the old client; old context **EINVAL** after reconnect; a fresh real new-generation reply; clean real `310/222`, timeout **0** and destruction. Never move contexts or replay requests across generations. |


### Case 12 — DECIDED by owner, 2026-10-25

**Decision: reproduce the recorded retail outcome.** After successful
reply `242` in the recorded client-death situation, acknowledgement `444`
must end the calling server process through the caller-fatal path rather
than return an error code. This matches the observed lifecycle boundary
and consequently interrupts that service and its other clients. The
previous error-return alternative is not selected.

Implementation must scope the trigger to this lifecycle state, preserve
the successful reply, release resources safely, and avoid stale-context
resurrection, output writes after return or accepted-method replay. The
caller-fatal outcome does not imply a kernel panic or a rule for every
stale acknowledgement. This is implemented together with the equally scoped case-16 policy above.

## Continuation and step 8 plan

The inclusive compile-time selectors `T2_IPMI_C7_FIRST_CASE` and
`T2_IPMI_C7_LAST_CASE` default to **1/17**, reject invalid ranges, retain
original case numbers and count only selected cases in matrix completion.
[t2_ipmi_c7b.c](../../tests/experiments/t2_ipmi_c7b.c) includes the same
probe with **13/17** selected. Its committed recording measures client
death during queue/flag waits (13/14) and the restart/reconnect/old-context
checks in 17. C7c measures case 15's EINTR/late reply and subsequent busy
disconnect/destroy, but its cleanup SIGSYS prevents reaching cases 16/17.
The new single-case [t2_ipmi_c7d.c](../../tests/experiments/t2_ipmi_c7d.c)
selects **16 only**, and [t2_ipmi_c7e.c](../../tests/experiments/t2_ipmi_c7e.c)
selects **17 only**, both with the corrected sync validator and parent
cleanup. Their supplied supervisor recordings now measure the outcomes
above; no new console contact was made by this implementation task. Exec teardown, dispatcher
stop/receive races, A0 identity and EBUSY versus disconnect completion also
remain explicit step-7 validation work; C7 does not exercise exec.

For step 8, use two independently executing Orbis processes with many
clients, sessions and dispatchers. Exercise concurrent sync/async/queue/flag
traffic, reversed and out-of-order replies, exhaustion followed by recovery,
peer exit/restart during load and jail isolation. Correlate each reply with
its actual request/session/context; retain documented single-flight EBUSY
where no measured parallel-sync correlation rule exists. Check allocation
and credit baselines, bounded teardown, and old output canaries after return.
Use the original library dispatcher/public overloads alongside raw fixtures;
host builds and own-peer VM tests alone do not establish service acceptance.

Then require a separate **S24 run with the original services**: SysCore's
App/App2 endpoints accept ShellCore, App2 answers the real `0xaa120012`
request, ShellCore survives the former failure and publishes its own
servers, and the original AV service publishes SceAvSettingIpc, accepts a
client and supplies a legitimate response. Record image/kernel hashes,
service traces, errors and resource recovery; compare against the existing
[r84 observations](t2-ipmi-step57.md#s24-re-run-r84-2026-10-25).
Do not replace missing service work with transport-generated answers or
claim full original compatibility from this lifecycle recording.


## Implementation and validation

Server-owner exit wakes pending acceptance with **EALREADY (37)** and remaining
timeout; sync, async retrieval and blocking queue/flag waits use **ESRCH**.
Failed calls leave result32/method/data/actual unchanged; flag waits expose the
current bits and queue/flag waits update their explicit finite budget. A0 is a
bounded connection-owned notification, with a server-owned surviving session;
queued calls are discarded, delivered async callback storage remains until
reply/ack or server/session teardown. A dead client's queue send is **EINVAL**,
while its surviving session can still set flags. The two fatal triggers are
lifecycle conditions for the measured descriptor kinds **43/8041**, never
fixture names, method numbers, cookies or PIDs. Simple kinds **53/8051** do
not inherit these fatal triggers without measurements.
The interrupted sync retains an immutable late reply and no user pointers;
busy disconnect/destroy cannot silently cancel it.

The kernel records the measured Sony exception number **0xa0020320** and the
case-specific opt32, then uses FreeBSD's non-returning `sigexit(SIGABRT)` path
for the caller. FreeBSD has no Sony exception delivery ABI in this slice.
The opaque recorded opt64 is evidence, not a constant to inject into a
replacement process; reproducing that process-specific value or Sony loader
UI is not claimed. VM oracles require actual fatal wait status **134**, the
successful preceding operation, no ordinary fatal-call return, and recovered
allocation baselines. Host doubles capture both exact opt32 values after all
references/locks have been released. Signal/death guest ordering uses FIFO
gates and independent native-shell execs of two Orbis processes.

Step 8 retains per-session single-flight synchronous correlation and
connection-scoped domain-unique async contexts. Its own-peer checks cover
multiple clients/sessions/dispatchers, reversed replies, slot exhaustion and
recovery, concurrent flags/messages, owner/jail isolation and teardown during
load. Unmeasured resource limits, retry consumption and cancellation races
remain design policy, not retail facts. No service reply is fabricated.

### Validation — 2026-10-25

- Full host suite: `python3 -m unittest discover -s tests/orbis` — **677 tests,
  8 skips, no failures**. Final focused IPMI suite (including the subsequent
  fatal-scope negative test): **55/55**; guest-oracle tests: **14/14**.
  All 17 host cases use two independent peer processes and a parent kernel
  broker; FreeBSD copyin/out, actual exits and fatal wait statuses are VM evidence.
- `python3 tools/contracts/contracts.py check` — **365 syscalls, 39 structs, OK**.
  `git diff --check` — **clean**. All **55 module translation units** compile
  with the real FreeBSD kernel flags and link successfully in scratch storage.
- Final focused VM: `IMAGE=/private/tmp/ipmi78-final-vm/openprospero.qcow2
  python3 tests/orbis/run.py --no-build --no-image
  --out /private/tmp/ipmi78-final-vm --only ipmi` — **53/53 checks passed**,
  expected partial-run exit **5**. This includes original public wrappers,
  all 17 independently exec'd lifecycle pairs, and the eight-session/four-dispatcher
  stress pair. Every lifecycle/stress pair restores the `sce_ipmi` allocation
  baseline. Cases 12/16 require fatal status **134**, exact **0xa0020320** and
  opt32 diagnostics, and no ordinary fatal-call return.
- Logs: `/private/tmp/ipmi78-host-all.log`, `/private/tmp/ipmi78-host.log`,
  `/private/tmp/ipmi78-guest-oracles.log`, `/private/tmp/ipmi78-contracts.log`,
  `/private/tmp/ipmi78-final-vm/{run.log,console.log,results.log,hashes.json}`.
  Build/module and VM staging use scratch directories and a private overlay;
  no shared FreeBSD source, patches, pins or backing image were changed.

Final module SHA256: `637dd1141c27113772e1f7d1bfea9398b6c5096b134ede251752db99d96c3b02`.
Boot kernel SHA256: `627b5e727578c7541fe4e43b945bfc311cdfb2bae348740bb5cb809d206a223a`.
The overlay hash and paths are retained in `hashes.json`; the overlay depends
on the existing shared backing image, so its hash alone is not a standalone
image identity. No original-service S24 acceptance is claimed.

## S24 re-run (r87, 2026-10-26)

Run `obj/s24/runs/r87` (mini-syscore boot, step 7/8 kernel). MEASURED: no process dumps core, no process
takes the caller-fatal paths of cases 12/16, one ShellUI instance initialises (PSM 642 ms) and stays
alive; the original services behave as in r84.
