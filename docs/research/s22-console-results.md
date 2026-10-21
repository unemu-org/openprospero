# S22 — console results, PS4 11.00

**MEASURED, 2026-10-20, game process TMPS10054, `exp/s22-ipmi`, `op-5ry.58`.**
Nine runs confirm the raw create/getter, the connection to `SceLncService`, our own connect/sync and
the waking of the receiver. Async stopped the series on EINVAL; the plain EVF/sema runs stopped at the
named open. Five captures contain `run.end`, four are partial. The lack of `run.end` does not
invalidate the measurements before it, but it does not allow assigning results to subcases that were
not run.

## Sources and scope of measurement

The sources are external read-only files
`~/src/orbkit-dev/logs/console-2026-10-20/2026-10-20-s22_*.log`.
All nine stamps give the firmware `11.008.001 (0x11008001), rc 0` and the commit `e53bd78+opd01681a`.
The references `L…` below are line numbers in the corresponding raw capture; the run name together with
the quoted text identifies the evidence also after normalisation.
The links lead to the `.app.expected` extracts, not to the full system logs.

The extracts keep the order of all available own lines `run.begin`, `stamp`, `sce.s22`, `run.call` and
the existing `run.end`, without klog time prefixes. `{commit}` replaces the stamp; addresses, TID, PID
and variable times have symbols described in
[README](../../tests/experiments/s22_ipmi.README.md#owner-buildruncapture-and-placeholders).
KIDs, statuses, sizes, timeout zeros and bytes outside the address/PID fields remain literal. `#`
comments about an incomplete ending are an annotation, not a console log.
No binaries, console identifiers or unrelated Sony lines were carried over.

Each result below has the status **MEASURED in the given run**. Descriptions of layouts do not mean full
ABI validation. The IPMI attempts used our own raw syscall 622; they did not load `libSceIpmi` or its
public objects. Only E1 compares the raw getter with the resolved `ipmimgr_call` stub in libkernel. Two
threads of one image do not prove copying between address spaces.

## Results of the nine runs

### 1. `s22_sync_all` — named EVF open rejects the object

[Extract](../../tests/experiments/s22_sync_all.app.expected).
Only the first subcase of `s22_evf_sema`, `E+ mode 0`, ran.
L1027–1036: `run.call create.00000001 sceKernelCreateEventFlag`,
`create name OpS22Evf attr 0x21 ... evf initial 0`, `create result 0x0`,
followed by `run.call open.00000002 sceKernelOpenEventFlag` and
`open result 0x80020003 errno_snapshot 3 sce_errno 3`. The object just created in the same process had
handle `0x7d`; the named open returned **ESRCH**.
Both output checks gave `output guards 1`.

L1037: `INCOMPLETE unexpected EVF/sema status; abort remaining subcases`.
Delete returned 0 (L1041), both bounded joins returned 0, and the subcase ends with
`subcase.end s22_evf_sema complete 0; worker joined` (L1047).
There is no `run.end`. Poll/wait/clear/cancel in this subcase and the other seven composite subcases have
no result. The measurement does not establish the cause of ESRCH or the correct attributes that publish a
name. It corresponds to part of E+ from M3 §8/§9.

### 2. `s22_ipmi` — raw client and getter matching the stub

[Extract](../../tests/experiments/s22_ipmi.app.expected).
L252–255: raw `op 0x2 ... size 24 cookie 0xdeadbadecafebeaf` returned
`rax 0 carry 0 errno 0 result 0xa566 guards 1`: client KID **42342**.
L257–268: getter `op 0x467` returned transport 0 and result 0, `raw getter userData 0x22552255`; after
`run.call ipmi.getter.00000003 ipmimgr_call` the stub returned
`stub getter rc 0 errno 0 result 0x0 userData 0x22552255`.
Raw destroy `op 0x3` returned 0, and L279 contains `run.end s22_ipmi`.

This confirms the narrow part of E1 from S22 §8: six arguments passed, the cookie accepted, and getter
agreement for a correct own KID. It does not establish whether the cookie is required, all prototypes,
or the behaviour of the public class `IPMI::Client`; the `libSceIpmi` map planned in the older §8 was not
done.

### 3. `s22_ipmi_lnc` — GetAppStatus: 12 B and three result channels

[Extract](../../tests/experiments/s22_ipmi_lnc.app.expected).
Raw create returned client KID **9574** (L210–214).
L215–220: connect `0x400` has `rax 0 carry 0 errno 0 result 0x0`,
`connect handshake 0 timeout_remaining 999623`.
L223–232: invoke `op 0x320 ... size 48 cookie 0x30013` returned
`rax 0 carry 0 errno 0 result 0x0 guards 1`, then:

```text
sce.s22 reply descriptor 0 actual 12 capacity 12
sce.s22 GetAppStatus.12bytes +0x0 0e2c00600125006005000000
sce.s22 reply transport result 0x0 server_result 0x0 guards 1 match 1
```

This is the result of the method **`SceLncService 0x30013`**: 12 real bytes, syscall transport 0,
operation/transport result 0 and a separate server result 0. The bytes correspond to three little-endian
words `0x60002c0e`, `0x60002501`, `0x5`; this measurement gives them no semantic names. `match 1` in the
LNC branch is not a comparison of contents with a known service pattern — the size is checked, and the
contents were read from the service.

Disconnect `0x310` and destroy client `0x3` returned 0; `disconnect remaining 0` (L239),
`run.end s22_ipmi_lnc` (L251). The line `raw lifecycle connects 0 ... receives 0 ... session -1 server -1` (L241)
concerns a local dispatcher that was not run here; it does not contradict the successful connect to an
external service. This is the measurement of E2 and part of the M3 question about LNC, without validation
of the public wrapper and without identifying the service's server KID.

### 4. `s22_ipmi_all` — connect and sync work, async breaks the series

[Extract](../../tests/experiments/s22_ipmi_all.app.expected).
The composite reached `s22_ipmi_connect`, `s22_ipmi_sync`, `s22_ipmi_async`.
The first two subcases have `complete 1; worker joined` (L506, L1091).
The raw create-server calls done did not return EPERM; our own `OpS22Echo` was available in this game
process. This does not generalise the permissions to other endpoints or processes.

| Subcase | Client KID | Session KID | Server KID | Evidence |
|---|---:|---:|---:|---|
| `s22_ipmi_connect` | 9598 | 17762 | 42342 | L492: `raw lifecycle connects 1 disconnects 1 sync 0 async 0 receives 3 KIDs client 9598 session 17762 server 42342` |
| `s22_ipmi_sync` | 17791 | 17789 | 50534 | L1077: `raw lifecycle connects 1 disconnects 1 sync 10 async 0 receives 13 KIDs client 17791 session 17789 server 50534` |
| `s22_ipmi_async` | 25982 | 34146 | 58726 | L1274: `raw lifecycle connects 1 disconnects 0 sync 0 async 0 receives 2 KIDs client 25982 session 34146 server 58726` |

Connect: create session `op 0x4` returned `result 0x4562` (17762, L352), reply `op 0x212` to client KID
9598 returned 0 (L356–358), and the client received `connect handshake 0 timeout_remaining 520374`
(L366). Getters `0x302` and `0x465` on the session returned 0; L379 gives
`peer pid 143 server identity 0x59fe80 local server object 0x000000000059fe80; same-image only`.
What was measured is the equality of the returned identity with the address of our own server object and
the PID of this run, not the global nature of KIDs or pointer isolation.
A normal disconnect `0x310` was handled by `201 kind 0x3` and reply `0x222`; after wake/join, destroy
session/client/server (`5/3/1`) returned 0.

Sync: the available fragment confirms `201 kind 0x8041 dispatchKid 17789 object 0x0`
(e.g. L681) and reply `op 0x232` on session KID 17789.
For **two descriptors**, lengths **0/1/15/16/17**, all `matrix count 2 length ...` lines were kept,
the invoke/reply pairs, `actual == capacity` for both outputs and
`reply transport result 0x0 server_result 0x2255 guards 1 match 1` (L633–964). Example 17 B:
`fixture.reply ... c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4` and `... cbcccdcecfd0d1d2d3d4d5d6d7d8d9dadb`
(L959, L962). This is an independent fixture reply, not proof of the echo decoder.

**The capture has a gap:** after `before raw622 seq 24 ... op 0x302` (L611) there appears the end of a
dump and reply `seq 39`, the result of invoke `seq 38` (L617–620). There are no full traces of sequences
25–37 or the start of invoke 38. For one descriptor, the end of the 17 B attempt was kept:
`reply descriptor 0 actual 17 capacity 17` and the result `0x2255 ... match 1` (L627–630). The counter
`sync 10` and `complete 1` are the measured summary of the harness; they do not reconstruct the missing
details of the 0/1/15/16 B attempts with one descriptor. The extract keeps the gap without adding
predicted lines.

Async: L1208 announces `matrix count 1 length 0`. The first invoke
`seq 72 ... op 0x241 ... size 48 cookie 0x22550002` returned
`rax 22 carry 1 errno 22 result 0xffffffff guards 1 us 5` (L1209–1212), i.e. **EINVAL on our block**,
not a general lack of async. The dump of the block has these words: method `0x22550002` at +0, zeros at
+4/+8/+12, count 1 at +16, the descriptor pointer at +24, the context pointer at +32 and mode 1 at +40
(L1210–1211). It was not established which field or condition was rejected. No async reply/result
`242/243/444` or the rest of the matrix occurred.

After `INCOMPLETE unexpected raw622 failure` (L1217), `terminateConnection 0x520` on client KID 25982
returned 0 (L1218–1219). The pending `201 seq 69` came back with transport 0; the dump and the
interpretation line show **`kind 0xa0 dispatchKid 34146 object 0x0`** (L1226, L1271). This is an
observation after terminateConnection; it does not prove all the meanings of `0xa0` or its handling by
the public dispatcher. The harness wrote `INCOMPLETE unexpected 201 kind; no callback or pointer guessed`
(L1272).

After join, destroy session and client returned 0, but destroy-server `seq 77 op 0x1` returned
`rax 16 carry 1 errno 16 result 0xffffffff guards 1` (L1275–1282): **EBUSY during cleanup without a
completed disconnect**, in the state left by this connection sequence. This is evidence that even after
terminateConnection and a local destroy of session/client, the server may remain busy; it does not
establish the internal cause or the moment the connection is released.
L1284: `teardown: s22_ipmi_async stuck in raw622 1 destroy-server; dispatcher finished;
raw object destroy failed; process exit owns teardown; process exit after 100000us grace; no run.end`.
This is the planned `_exit` of the watchdog/teardown path after an error, not the expiry of the 15-second
budget; the capture confirms SIGSYS (L1288).

There is no `run.end s22_ipmi_all`. `s22_ipmi_queue`, `s22_ipmi_flags`, `s22_ipmi_recreate` and
`s22_ipmi_handshake` did not start. These are results for parts E3/E4 and the M3 §9 questions about
binding, kinds and lifetime; there is no result for the rejection of handshake −7, queues or session flags.

### 5. `s22_ipmi_wake` — 202 wakes the active 201

[Extract](../../tests/experiments/s22_ipmi_wake.app.expected).
L281–286: `seq 10 ... op 0x202 kid 9684 ... size 24` with the block
`010000000000000000000000000000000000000000000000` (`{1,0,0}`) returned `rax 0 carry 0 errno 0 result 0x0`.
The pending dispatcher `seq 7 op 0x201` also returned with result 0.
L290 contains the control `0000000000000000b0000000ffffffff0000000000000000a5a5a5a5a5a5a5a5`, and L332:
`201 kind 0xb0 dispatchKid -1 object 0x0`.
The whole logged payload window of this reply remained A5.

The receiver continued: the next `201` received the disconnect `kind 0x3` (L379), to which `0x222`
answered 0. A second `202` in the normal cleanup again gave `kind 0xb0` (L392–442), after which join and
destroy `5/3/1` ended with 0.
L444: `raw lifecycle connects 1 disconnects 1 sync 0 async 0 receives 4 KIDs
client 42365 session 1393 server 9684`; L460: `run.end s22_ipmi_wake`.
The getters returned peer PID 149 and a server identity equal to its own server object (L279).
**202 wakes the dispatcher and delivers B0 in this sequence**; it does not establish a persistent stop,
destruction of the dispatcher, the order of multiple wakes, or the behaviour of 202 before the wait starts.
It corresponds to part of the M3 §9 question about wake/stop.

### 6. `s22_sema_max` — overflow was not reached

[Extract](../../tests/experiments/s22_sema_max.app.expected).
L243–252: create `OpS22Sema` with **`attr 0x1`**, initial 2, max 3 returned 0, and `sceKernelOpenSema`
of this object in the same process returned `open result 0x80020003 errno_snapshot 3 sce_errno 3`:
**ESRCH**, guards 1. The capture has no `attr 0x21` for sema; that attribute belongs to the EVF from
`s22_sync_all`.

L253: `INCOMPLETE unexpected EVF/sema status; abort remaining subcases`.
Delete returned 0, joins 0, L263: `subcase.end s22_sema_max complete 0; worker joined`.
There is no `run.end`. Neither the drain of initial 2 nor signal 4 with max 3 was performed, so there is
no measurement of the overflow error. This is the second named-open result in E+.

### 7. `s22_ipmi_err_name` — missing endpoint: finite timeout and EAGAIN

[Extract](../../tests/experiments/s22_ipmi_err_name.app.expected).
The client for `OpS22Missing` received KID **1492**.
L225: `controlled-error 1/1 missing own endpoint finite connect 100000us`.
L226–231: connect `op 0x400` returned `rax 35 carry 1 errno 35 result 0xffffffff guards 1 us 99814` and
`missing-name handshake 0xa5a5a5a5 timeout_remaining 0`.
This is **EAGAIN after about 100 ms**, an exhausted timeout and an unchanged handshake sentinel; there is
no operation result `0x80020023` here — the error is in raw carry/errno.
Destroy client returned 0; L242: `run.end s22_ipmi_err_name`.
It corresponds to the name-error attempt in E4 and part of the M3 §9 question about timeout/remaining time.

### 8. `s22_ipmi_err_kid` — stale getter: ENOENT, no immediate reuse

[Extract](../../tests/experiments/s22_ipmi_err_kid.app.expected).
Create gave KID **34260**, destroy `0x3` returned 0 (L251–255).
L257–264: `controlled-error 1/1 stale owned KID 34260 (opaque)`, getter `0x467` returned
`rax 2 carry 1 errno 2 result 0xffffffff guards 1`, i.e. **ENOENT**, and
`stale getter userData 0xffffffffffffffff` remained the sentinel.
L282: `recreated client old 34260 new 42368; no inferred bit layout`.
The new client was destroyed correctly; L292: `run.end s22_ipmi_err_kid`.
The measurement shows no immediate reuse of one KID after one allocation; this does not imply a generation
algorithm, a bit layout or a global KID scope.
This is the stale-KID attempt of E4 and a partial answer on lifetime from M3 §9.

### 9. `s22_ipmi_err_size` — outer size 23 accepted

[Extract](../../tests/experiments/s22_ipmi_err_size.app.expected).
L211: `controlled-error 1/1 raw client create outer size 23, expected 24`.
L224–228: `op 0x2 ... size 23` returned `rax 0 carry 0 errno 0 result 0x2580 guards 1 us 35`: client
KID **9600**.
L229: `INCOMPLETE wrong size unexpectedly accepted; abort remaining subcases`.
Destroy of this KID returned 0 (L230–232), joins 0, the subcase `complete 0` (L237).
There is no `run.end`.

Therefore the condition of strict equality of outer size to 24 **did not apply in this case**.
This does not prove that size is ignored for all ops/sizes, nor a safe read from a really 23-byte
allocation: underneath, the harness still had the whole block of three pointers. The result updates the
E4 size-error hypothesis; it is not EINVAL.

## 201 records and limits of observation

| Kind seen in the capture | Sequence and kept content | What was established |
|---|---|---|
| `0x1` | `s22_ipmi_all`, L349: `201 kind 0x1 dispatchKid 9598 object 0x0` | connect to own server; then `4 → 212` successfully |
| `0x8041` | `s22_ipmi_all`, L681: `201 kind 0x8041 dispatchKid 17789 object 0x0` | sync invoke directed to the session; reply `232` works |
| `0x3` | `s22_ipmi_all`, L427: `201 kind 0x3 dispatchKid 9598 object 0x0` | normal disconnect; `222` answers on client KID |
| `0xb0` | `s22_ipmi_wake`, L332: `201 kind 0xb0 dispatchKid -1 object 0x0` | after raw `202 {1,0,0}`; the receiver can continue |
| `0xa0` | `s22_ipmi_all`, L1271: `201 kind 0xa0 dispatchKid 34146 object 0x0` | after `520`; the harness stopped handling, semantics remain open |

A successful async kind `0x43` was not observed. In the kept records, kind is read at control+8,
dispatchKid at +12, and the field named `object` by the harness at +16 is 0. In the payload of
disconnect/sync/`0xa0`, the first 8 B correspond to the address of our own session object passed earlier
to op 4 (e.g. `s22_ipmi_all`, L351 and L395: `800e5a0000000000`). This is limited evidence of session
binding, not permission to dereference the received pointer.

The **capacities** of the control window 256 B and the payload 1024 B are logged. The kept A5 tails and
`guards 1` show the state of buffers and canaries; by themselves they do not determine the real record
length or the write boundary. The interleaving of lines of two threads does not establish a global
delivery order.

## Answers to S22 §8 and M3 §9

| Open question of the plan | Result of this round and remaining unknown |
|---|---|
| S22 §8 E1: exports, raw 622 and the public wrapper | Getter `467` raw/stub consistent; `libSceIpmi`, public constructors/destructors, cookie requirement and the remaining wrappers not measured. |
| S22 §8 E2: LNC, transport/server result, 12 B | Measured: transport 0, operation result 0, server result 0, actual 12 and the bytes. The meaning of the three reply words remains open. |
| S22 §8 E3: own endpoint, packing, session, async, handshake −7 | Create/connect/sync confirmed in one process. Two descriptors with 0/1/15/16/17 B have a full kept trace; one descriptor has a capture gap. Async 241 EINVAL, handshake −7 not run. |
| S22 §8 E4: errors, queues, flags, disconnect/recreate | Missing-name EAGAIN, stale ENOENT, outer size 23 accepted; normal disconnect works. Queues, session flags and full endpoint recreate not run. |
| S22 §8 E5: two processes, peer and isolation | Not run. Peer PID/address measured only within our own image; foreign KIDs, pointer isolation, exit/exec/fork remain open. |
| M3 §9: full 201 layout, binding 4/212, correlation 232/242 and cookie/444 | Narrow connect/session binding and sync 232 confirmed; full layout, parallel requests, async correlation and the role of 444 not established. |
| M3 §9: 0xa0, 201 modes, wake/stop 202 | 0xa0 occurred after 520; 202 woke the active 201 with a B0 record. Other modes, wake before wait, multiple wakes, persistent stop not established. |
| M3 §9: FIFO between types and reply thread affinity | One dispatcher/single-flight; no competing requests or reply from another thread were measured. |
| M3 §9: KID globality, permissions/peer metadata, names/config limits | Own registration works, the KID did not repeat in one attempt, metadata is local. Globality, ownership, name/config limits still not established. |
| M3 §9: retry after delivery, invoke timeout, remaining time | Finite missing connect exhausted the timeout; normal connects left time, disconnect reported 0. No retry/EINTR attempts, invoke deadline or delivery/timeout race. |
| M3 §9: async consume/cancel and channel errors | Only EINVAL of the first 241; consume/cancel and 242/243/444 not measured. Raw errors have carry/errno and a sentinel result32, not an inferred operation error. |
| M3 §9: message truncate/empty, event consume/clear | The queue/flags subcases did not start; EVF/sema stopped before the synchronisation operations. No resolution. |
| M3 §9: names after exit and fork inheritance | The two-process stage and controlled creator exit/fork were not run. SIGSYS at `_exit` does not replace these measurements. |

## What the next round must change

1. **Async 241 block:** correct the hypothesis of its fields and call conditions based on the kept 48 B
   block and EINVAL. First obtain one correct invoke, with context/result checks and canaries; only then
   242/243/444 and the length matrix. Mode 1 and the cookie `0x22550002` alone did not give success; this
   round does not indicate the correct value of the remaining fields.
2. **Named EVF/sema:** establish the attributes and conditions of publication for open by name; separately
   EVF `0x21` and sema `0x1`. Do not record sema `0x21` as a fact. Separate the named-open test from work on
   the returned create handle, so that an open error does not block poll/wait/clear/cancel/delete and the
   proper sema overflow attempt.
3. **Interrupted subcases:** repeat the remaining seven from `s22_sync_all`, only the unfinished part of
   `s22_evf_sema`, the overflow from `s22_sema_max` and `s22_ipmi_queue`, `s22_ipmi_flags`,
   `s22_ipmi_recreate`, `s22_ipmi_handshake`. Keep results separate, so that the first failure does not hide
   the rest. Treat the size-23 attempt as accepted plus a successful raw destroy, without assuming EINVAL or
   a C++ destructor on a create error.
4. **Teardown and 0xa0:** before the next async attempt, establish the handling of the record after 520 and
   the condition for releasing the server when the connection is not closed. Keep EBUSY, do not equate the
   success of terminateConnection with a full disconnect, and do not replace the watchdog process with an
   unbounded join/retry.
5. **Completeness of evidence and E5:** collect the missing detailed sync trace for one descriptor of
   0/1/15/16 B and the start of the 17 B attempt, keeping the klog and the host log. Only a separate
   two-process stage can settle pointer isolation, peer ownership, names after exit and cleanup; the current
   results do not freeze the contract.

## Summary

The measurement confirmed the raw client/getter, LNC `0x30013` with 12 B and results 0, our own
server/client/session KIDs, connect/sync and waking via 202.
Recorded kinds `1/8041/3/b0/a0`, EINVAL for our async 241, EBUSY on destroy-server without a completed
disconnect, EAGAIN after the timeout of a nonexistent name, ENOENT for a stale KID, and the accepted outer
size 23. Named open returned ESRCH for EVF `attr 0x21` and sema `attr 0x1`; there is no sema overflow
result. Five `run.end` and four partial runs provide limited ABI facts; async, named open, the interrupted
subcases, the sync gap and the two-process stage remain to be resolved.
