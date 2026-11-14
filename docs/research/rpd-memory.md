# Remote Play daemon receiver growth — op-1y2.13 follow-up

2026-11-14. **Round 3:** the owner-run PS4 11.00 measurement now establishes
that `SOL_SOCKET/0x04000000` is accepted and stores a per-socket boolean, with
bit-valued readback. The Orbis-only implementation below replaces the recurring
ENOPROTOOPT. Its traffic effect is unmeasured: **ASSUMED none**. Round-1/2
observations and their then-unresolved questions are retained below as history;
round 3 supersedes their statements that no behavioral change is justified.

## Round 3 — measured socket flag and implementation

### Console answer

Source: [tests/experiments/t8_rpd_sockopt.expected](../../tests/experiments/t8_rpd_sockopt.expected),
retail 2026-11-14, PS4 11.00 (reported firmware `11.008.001`), GoldHEN host
process **ScePartyDaemon, PID 45**. The paired
[userspace experiment](../../tests/experiments/t8_rpd_sockopt.c) uses two owned
IPv4 stream sockets, loopback bind to an ephemeral port, and no traffic. No
retail kernel, disassembly, or new firmware inspection was used.

| Operation in record order | Measured result |
| --- | --- |
| Create first IPv4 stream socket | fd 23, errno/carry zero |
| Get `0xffff/0x04000000`, fresh | success, value 0, length 4 |
| Set SO_REUSEADDR; bind `127.0.0.1:0` | both succeed |
| Set bound socket, int 1, length 4 | success |
| Get after set 1 | success, value **0x04000000**, length 4 |
| Set bound socket, int 0, length 4 | success |
| Get after set 0 | success, value 0, length 4 |
| Set bound socket, int 1, length **2** | **EINVAL/22**, carry set |
| Set bound socket again, int 1, length 4 | success |
| Final get | success, value **0x04000000**, length 4 |
| Close first socket | success |
| Create second, unbound IPv4 stream socket | fd 23, errno/carry zero |
| Set unbound socket, int 1, length 4 | success |
| Get unbound socket | success, value **0x04000000**, length 4 |
| Close second socket | success |

All setter/getter guards remain intact. Successful calls have raw errno/carry
zero. This establishes scalar admission and retained state, including both
bound and unbound sockets. It does not establish a symbolic option name,
traffic behavior, or the exact userspace branch from the former option failure
to initialization retry. Syscall **542 remains evf_wait**.

### Change and limits

`kernel/sys/compat/orbis/orbis_socket.c` implements Orbis adapters for slots
105/118. Only the exact level/name pair is special; all other options delegate
to native `sys_setsockopt`/`sys_getsockopt`. Contracts now classify those two
slots as adapters, and their generated prototypes, dispatch, names and trace
arguments are regenerated. The Orbis module builds the new source. The observer
now matches both `setsockopt` and `orbis_setsockopt` so its scalar option probe
continues to work after the dispatch name changes.

The flag lives in the existing socket's `so_options` bit `0x04000000`, unused
by the pinned FreeBSD implementation. It needs no side table, process-global
state, title check, allocation, or separate teardown. `getsock` enforces the
corresponding CAP_SETSOCKOPT/CAP_GETSOCKOPT rights and holds the exact socket
file across user copies. Updates and reads use SOCK_LOCK; user copies occur
outside that lock. Nonzero int values set the bit; zero clears only that bit.
Readback writes exactly one int with the option bit or zero and length 4.
Short buffers return EINVAL; failed input copies do not change state, and
lookup/capability/copy errors propagate. Native initial pointer and signed-size
checks are preserved. Standard options remain on the native path.

**MEASURED:** set 0/1, setter length 2 rejection, fresh/bound/unbound readback,
four-byte output and untouched guards. **DESIGN/ASSUMED beyond that matrix:**
any nonzero int is true; lengths above four consume/return four bytes;
getter lengths below four return EINVAL (the requested minimum-int policy;
retail only measured a short setter); invalid pointers, capability failures
and descriptor errors follow native admission/copy mechanisms. Per-socket
storage also naturally shares state across descriptor aliases. These additional
host checks are implementation requirements, not new console measurements.

**ASSUMED traffic effect: none.** The adapter only stores/reads the flag and
never invokes a protocol control operation for it. No bind/listen/connect,
route, abort, readiness, service reply, event flag, or timeout behavior is
invented. Native FreeBSD dispatch and option handlers are unchanged, and native
callers still receive ENOPROTOOPT for this option, including on a socket shared
with an Orbis caller. No netabort/HID or IPC cancellation contract is changed.

### Host coverage and next VM prediction

`tests/orbis/test_sockopt.py` compiles the entire production adapters and the
whole native FreeBSD `sosetopt`, `sogetopt`, copy helpers and syscall entry/core
functions. Dispatch targets are selected from the actual Orbis/native tables.
Allocation/bind/close, capabilities, file references, user memory and locks are
host doubles; these checks do not exercise a real FreeBSD network stack.
The scalar replay matches **every `sce.t8_rpd_sockopt` record line** exactly,
including errno/carry, lengths, guards, descriptor reuse and both socket cases.
Firmware/host identity metadata remains provenance, not simulated output.
Additional controls cover native rejection before/after an Orbis set, standard
option fallback, wrong level/unknown option, simultaneous socket isolation,
descriptor aliases, fresh state after close/reuse, boolean values, sizes,
faults, capabilities and balanced references/locks. ASan/UBSan are enabled.
The same test module runs amd64/arm64 clang syntax checks with repository kernel
warning flags and the real FreeBSD machine headers, including generated sources.

**Expected next VM behavior (prediction, not a VM result):** NPXS21006 passes
this socket-setup step; the failure/cleanup/reinitialize loop no longer retries
once per iteration, receiver threads stay flat after warmup, the accumulated
1,500-thread failure and native **exit 70** disappear, and ShellCore performs
far fewer restarts than the earlier roughly eight per 240 seconds. This follows
the round-2 initiating-failure inference; the exact userspace retry branch
remains unmeasured, and a later real failure could still require investigation.
Compare a matched 240-second run for setup completion, Initialize/Terminate
counts, live threads/RSS, exit status and restarts. Flat threads, no exit 70 and
far fewer restarts are the expected effect, not claimed observations of this
host-only change. No make.py, image build or VM run is performed in round 3.

### Proposed chapter 03 amendment for supervisor review

2026-11-14: Orbis syscall adapters 105/118 preserve the measured PS4 11.00
`SOL_SOCKET/0x04000000` per-socket boolean and bit-valued readback. Evidence is
`tests/experiments/t8_rpd_sockopt.expected`; no traffic effect is measured, so
none is attached (ASSUMED). All other options delegate to FreeBSD; native
dispatch retains FreeBSD behavior. This is proposed amendment text only;
no architecture or ADR file is edited by this worker.

### Round-3 validation and handoff

- Production socket tests: **4 passed**, including complete retail replay,
  native controls, error/isolation cases and both-architecture syntax checks;
  `round3-sockopt-tests.log`. The syntax checks compile `orbis_socket.c`,
  generated `orbis_sysent.c`, `orbis_syscalls.c` and the generated systrace
  arguments with their normal includer's headers, for amd64 and arm64, using
  `test_metadbg.KERNEL_WARNINGS`, `_KERNEL`, `KLD_MODULE`, WITNESS and INVARIANTS.
- Full `python3 -m unittest discover -s tests/orbis -v`: **1,348 tests**,
  **10 skips, 12 failure records, 4 errors**, exit 1; `round3-host-tests.log`.
  All new socket tests and the round-2 IPMI regression pass. Failure signatures
  exactly match round 2: unchanged gate fixtures omit the keys-step script,
  and four unchanged syscore capture tests cannot create the sandbox-protected
  shared `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24` directory. This is
  not a full-suite pass; no unrelated fixtures are modified or masked.
- `python3 tools/contracts/contracts.py check`: **PASS**, 366 syscalls,
  52 structs, 16 exports; `round3-contracts-check.log`.
- Mocked host DTrace parser check after the selector update: **PASS**,
  `round3-observer-parser.log`. Guest CTF accesses/probe names are substituted;
  no probes are attached. This is not a guest preflight.
- `git diff --check` and whitespace checks on the new files: **PASS**.
- Requested `bd update op-1y2.13 --append-notes`: **FAILED**, exit 1.
  Workspace-gate and Dolt LOCK opens return `operation not permitted`; no note
  was persisted. Exact attempted note/error: `round3-bead-note.txt` and
  `round3-bead-update.log`. No bead closed, no commit/push/sync performed.

Round-3 handoff overwrites `/private/tmp/rpd2/handoff.md`; the logs above are
in that directory. All changes remain uncommitted. No make.py, image build or
VM run was performed.

## Round 1 — retained investigation

The following round-1 account is retained as historical evidence.
Investigation on `fix/op-1y2.13-mem`, worktree HEAD `b2fd0847`
contains the main RegMgr fix `5d9c50d8`.
No kernel behavior change is justified by this capture. The outstanding resource
is a new blocked SceAppMessaging receiver thread per retry, together with its
userspace/translator state. The first recurring network failure is an unsupported
socket option, not a failed LoginMgr service answer. A bounded follow-up observer
is supplied to distinguish a missing timeout/cancellation from a faithful wait
and to capture the terminal thread-creation failure/exit.

Clean room: saved OpenProspero observations, existing research, OrbAtlas syscall
facts and our own source only. No retail kernel or new firmware inspection.
No connectivity, service replies, timeout policy or title admission is invented.

## Evidence coordinates

All evidence line numbers below are one-based in these private text files:

- **O**: `/Volumes/Dane/orbkit-dev/private/s32/m9a-dev-29.m9a-rpd7-r203.observer.txt`.
  162,482 lines; one EXEC at O:22770, PID 8472. No EXIT or END; the last
  initialization is incomplete. Absence of a return means outstanding in this
  captured prefix, not proof of never returning after capture.
- **T212/C212**: `terminal.txt` / `console.log` under
  `/Volumes/Dane/orbkit-dev/private/s32/m9a-dev-29/runs/m9a-main-r212/`.
- **T214**: `terminal.txt` under the sibling `m9a-s4b8-r214/` run.

Counts use `pid=8472` and timestamps from the first initialization
(O:27721, 354314361165 ns) up to, excluding, the last initialization
(O:162229, 367195283370 ns). These are **437 complete inter-initialization
intervals in 12.880922205 s**, or 33.926 retries/s under this observer. The entire
prefix has 438 Initialize and 437 Terminate messages. Counts of completed calls
use RETURN records; native `thr_exit` is counted on entry because it never
returns. This avoids mistaking the Orbis thr_exit acknowledgement and the native
host thread exit for two different dying threads.

## The loop

A representative warmed iteration starts at O:29486 and terminates at O:29793;
its disconnect/delete completes before the following initialization. Main TID
166599 performs:

1. Log `sceLoginMgrUtilityInitialize()`. IPC op **2** creates a fresh client for
   `SceLoginMgrServer`; op **0x400** connects. Both syscall errno and returned
   manager status are zero. The actual ShellCore server PID 2024 finishes the
   connect with errno/result zero (O:29489–29505).
2. Create kqueue and named mutex/condition/queue registrations; read registry
   strings `0x142d0200`, `0x142d0300`, integers `0x41820000`, `0x41810000`,
   and `0x41820000` again, then SetInt `0x142d0100`. All observed registry
   status words are zero. No value buffers need to be read. Four new threads
   are admitted per iteration.
3. The first new thread calls IPC **0x251**, KID **0x9b22**, and remains in
   that call (example TID 166638, O:29556–29557). This client was created and
   connected **once** to **SceAppMessaging**, actual server PID 2024
   (O:24422–24438). It is not the short-lived LoginMgr client.
4. The worker TID 166639 performs kevent registration, creates two helper
   threads, then creates an AF_INET/SOCK_STREAM socket. `setsockopt` level
   `0xffff`, option `4` succeeds; bind succeeds; option **0x04000000** fails
   **ENOPROTOOPT/42** (O:29671–29678). There is no connect syscall in this
   path. **101 netabort** then fails **ENOSYS/78**, followed by successful
   shutdown and socketclose (O:29679–29685). 101's six zeros are generated
   UNIMPL/sy_narg=0 trace arguments, not evidence of six zero caller registers.
   The number/name fact is `contracts/orbis/syscalls.toml` nr 101; see also
   `t2-net-init.md`'s epoll-abort wrapper evidence. It is not BSD send.
5. Main's `/dev/hid` ioctl **0x80044852** fails **ENOTTY/25**
   (O:29696–29697). Main and helpers unregister queue events, join/coordinate,
   delete temporary named objects, and close the two kqueues. Three threads
   reach Orbis thr_exit and then native thr_exit; their three native
   **0x12000-byte** signal-transport allocations are unmapped successfully
   (O:29690–29767). The earlier 0x251 receiver is the fourth, still-live thread.
6. Main calls AV IPC **0x320 method 0x11**, one input, no outputs, on persistent
   KID 0x9b63. Real `SceAvSettingIpc`, PID 1489, finishes with errno/result zero;
   manager status and method result are also zero (O:29763–29775).
7. Log `sceLoginMgrUtilityTerminate()`, IPC **0x310** disconnects the current
   LoginMgr client, then op **3** destroys it, all status channels zero.
   The next Initialize follows immediately. A complete early example of this
   tail is O:28100–28122. It does not destroy persistent messaging KID 0x9b22.

Per complete interval, exactly one socket create, bind, failed option, failed
101, shutdown, socketclose and failed HID ioctl appears. Exactly two kqueues
are created and closed. Exactly 19 named objects are created and deleted:
**8,303 creates and 8,303 deletes**, all successful over the 437 intervals.
The whole prefix only reaches named ID 171; IDs are reused (e.g. O:29509–29789).
There is no observed per-iteration named-object or LoginMgr-client accumulation.

The same interval has **4,068 successful Orbis umtx returns**, with selectors
printed in hexadecimal: `2` (770), `8` (891), `9` (891), `11` (898), `17` (618).
Examples around joins/condition coordination are O:29695,29732–29750. None
returns an error in these intervals; some are from concurrent process threads.

EVF polling is concurrent background work, not the repeated initialization's
blocking primitive. SystemStateMgrInfo polls (543/trywait) see pattern/result
`0x1000003e8`, mask `0xffff`, OR mode 2, and succeed. NP push/presence/in-game
message polls have zero patterns and correctly return EBUSY/16; 100 such returns
fall inside the complete interval. The one 542/**evf_wait** is before the loop,
O:26642, mask `0x400`, timeout 1,000,000 us. No repeated 542 appears in the loop.
BootStatusFlags is opened/set/closed once during the first iteration. These
observations give no basis for fabricating flags or service notifications.

## What grows, and what is still unknown

**Measured:** 1,748 successful thread creates versus 1,311 Orbis exits and 1,311
native exits in the complete intervals: **net +437 threads**. Across the entire
prefix there are **438 entered, unreturned 0x251 calls on KID 0x9b22**, one per
Initialize. Examples: O:27799–27800,29556–29557,162295–162296. Two server-dispatch
0x201 calls and another 0x251 on a different KID are separate startup/background
waiters. Six EAGAIN/35 receive returns belong to other activity, not these 438
messaging receivers. The newly started thread is still alive; freeing its stack
or vCPU while it waits would be wrong.

**Measured mapping activity in the 437 intervals:**

| Kind | Successful maps | Successful unmaps |
| --- | ---: | ---: |
| Native 0x12000 transport reservations | 1,748 | 1,311, each length 0x12000 |
| Native 0x201000 pthread stack reservations | 442 | no syscall munmap of this size |
| Guest 0x44000 anonymous stacks | 440 | no Orbis munmap in the prefix |
| Guest 0x4000 fixed guards | 442 | replace part of a stack; do not add twice |
| Native allocator extents, flags 0x0c001002 | 28, total 107.5 MiB | no extent-sized syscall munmap |

There are also two early guest 0xc000 mappings and small native allocator maps.
The extra first-iteration stack/cache warmup mappings mean stack-map counts are
not exactly one per complete interval. Native pthread stack caching and native
allocator retention are normal possible owners; successful native munmap of
0x12000 tracks each exiting thread. CPU-only guest mappings need not have Sony
VM metadata. Nothing in this prefix demonstrates munmap returning success while
leaving that range mapped. O:27765–27786,27813–27834 show stack/guard/host-stack
construction; O:29690–29767 show transport unmaps and actual exits.

**Inference:** retained guest/native thread resources and their translator
vCPUs/heap explain the newly visible growth better than named objects or a Sony
charge-counter leak. The 107.5 MiB of allocator extent requests in 12.881 s is
8.35 MiB/s, comparable to the supplied 250 MiB per 30–60 s scale (4.2–8.3 MiB/s).
This is allocated virtual extent space, **not measured RSS**, and cannot be
added to stack reservations as if all pages were resident. Native stack virtual
reservations alone grow much faster than RSS. XI memory category reports and
live thread/RSS snapshots are needed to apportion physical growth.

The FMEM denominator is **not a memory limit in our implementation**.
`sce_proc_info.c:68–115`, and `t3-service-syscalls.md`'s 613 discussion, describe
resident native RSS and total mapped virtual bytes, rounded to 16 KiB frames.
The approximation includes translator mappings; it is not exact Sony flexible
memory usage or enforcement. The reported numerator is consequently backed by
native residency, rather than a monotonically incremented local fmem counter.

T212's 272.0,502.4,340.7,454.2,500.7 samples belong to different PIDs
5055,6984,7334,7449,7641, respectively; they cannot form one instance's slope.
T214 **does** show PID 7818 growing from **130.3 to 456.0 MiB** at
T214:28315/40817, launched at T214:25818. Without timestamps on those individual
terminal lines, do not fit an exact RSS growth rate from them.

**Unresolved:** r203 omits 0x251's queue/capacity/timeout block, the unsupported
socket option's scalar value, kevent change flags, XI memory-category reports,
and an exit. Its signed-int systrace `arg0` truncates mmap addresses: negative
values with errno zero are successful pointer returns, not errors. These gaps
prevent proving either an incorrect receive timeout or which missing network/HID
contract causes the retry. No new kernel answer is derived from the mere fact
that these calls currently fail.

## Why the instance ends

C212 has exactly eight Remote Play PID records **`report 2 a 0x2 b 0x23 c 0`**:
C212:1779 (5055),2107 (6033),2730 (6984),3071 (7153),3421 (7253),3957 (7334),
4941 (7449),5937 (7641). They precede each instance's deletion/relaunch.
For PID 5055 the first unknown 101 is at C212:1368, timestamp 14:17:30;
its XI report is 14:17:50. T212:4620–4653 shows NOTE_EXIT for 0x13bf (5055),
app deletion, onAppExit, then ShellCore RESTART. This is a userspace relaunch
after process exit, not evidence of a 512 MiB memory-limit kill.

Read-only cross-check of **our** corresponding s32early source (worktree HEAD
`fe08d785`; not present on this main-based branch):

- `kernel/sys/compat/sce/sce_xi.h:63–64,307–311`: report kind 2 is INIT,
  a=2 is INIT_START, b is an error. **0x23=35 is FreeBSD EAGAIN**.
- `runtime/orbis-xlate/xlate/src/run.rs:880–890`: failure to prepare a guest
  thread reports INIT_START/error and calls **native_exit(70)**.
- `xlate/src/threads.rs:234–263`: preparation calls pthread_create; its failure
  is returned as an error. The live receiver population makes thread-creation
  resource exhaustion a strong explanation. Other preparation errors and
  detach failures share INIT_START, so the log alone is not a pthread_create
  stack trace or proof of a particular configured thread cap.

Later ShellCore watchdog requests are real too: T212:30894 onward says
`Force abort ... frozen for 31 sec`, continuing through 49 sec before PID 7449
exits (NOTE_EXIT T212:35092, RESTART T212:35212). PID 7641 similarly has abort
requests at T212:43289 onward, XI initialization EAGAIN at C212:5937, and
NOTE_EXIT/restart at T212:47999/48223. A request log does not establish the
actual delivered signal. No out-of-memory, flexible-map refusal or memory-kill
record identifies these PIDs in C212. **Best-supported exit chain:** repeated
initialization retains receivers, native preparation eventually returns EAGAIN,
the translator fails fast, and ShellCore relaunches it; watchdog attempts may
race that exit. Exact exit status/signal remains to be confirmed by the observer,
which records exit1 and signals instead of interpreting proc:::exit's CLD code
as a signal. The incomplete r203 prefix cannot itself establish an exit cause.

## Follow-up and faithful resolution

`tests/orbis/dev_rpd_memory.d` derives from the supplied private
`observers/rpd-decision.d`. Run only on OpenProspero:

```sh
dtrace -e -s dev_rpd_memory.d JAILID
dtrace -q -s dev_rpd_memory.d JAILID > rpd-memory.txt 2> rpd-memory.stderr
```

Use the same boot-attached harness, observer-at=0, observer-duration=240.
After +90 s it arms eboot exec candidates; the first existing Initialize log
identifies one process. Confirm its PID/title in terminal.txt. Only its first
16 intervals get full syscall/IPC/EVF detail. Errors, total syscall/IPC counts,
1 Hz thread/RSS/map snapshots in target syscall context, scalar XI reports and
exit/signal records continue until exit+3 s or observer +230 s. No target or a
missing/dropped/ERROR-contaminated capture is not an acceptance result. It
removes r203's global ShellCore/MDBG floods; no process stops or mutations occur.

New records are RECEIVE queue/capacity/32-bit pointed timeout (NULL explicitly
means infinite); full td_retval[0] mmap addresses; native kern_munmap results;
guest thread stack/TLS/child-ID metadata; kevent filter/change flags; the failed
socket option's scalar; and raw 101 registers from **our validated XI snapshot**
(the UNIMPL syscall probe cannot provide them). XI kind 59 includes live vCPUs,
state, fast-resolve arrays, scratch/refill and cache/code categories, identified
by image token/sequence. FMEM records retain actual 613 output frame counts.
Snapshots are unlocked diagnostics and must be correlated, not treated as one
atomic memory transaction.

If a finite receive deadline is exceeded, fix the production IPC wait/deadline
path with a regression reproducing that timeout and spurious wakes. If timeout
is NULL, holding an empty live queue open is the current correct contract;
identify the real messaging cancellation/unregister/peer close or notification
that should release it. Do not invent periodic messages, shorten waits, cap
receivers or return fabricated success. Existing production tests already check
finite/null waits, retained messages, interrupts, disconnect/death cleanup and
credit recovery. If the socket option is the initiating error, establish its
semantics from OrbAtlas/user-library facts or a permitted userspace experiment,
then implement the actual socket operation. The same evidence requirement
applies to netabort and HID 0x80044852. Login connect and AV method 0x11 already
succeed through the real services; synthesizing another login reply is not a
supported fix. If native thread preparation exhaustion is independently fixed,
that change belongs to the XI runtime branch and must not hide retained threads.

## Validation and expectation

Focused production-path host suites passed: IPMI 90, namedobj/lifetime 19,
EVF 36, umtx 15, service syscalls (including 613) 3: **163 tests**.
`python3 tools/contracts/contracts.py check` passed: 366 syscalls,52 structs,
16 library exports. No kernel C file changed, so changed-file arm64/amd64 syntax
checks are not applicable. No make.py, image build or VM run was performed.
A macOS DTrace parser-only check passed with guest CTF accesses mocked and
`-x nolibs`; it cannot validate OpenProspero probe availability/CTF. The actual
guest `dtrace -e` preflight remains mandatory.

Expected next VM behavior with this observation-only change: **FMEM still grows;
approximately eight restarts per matched 240 s remain the baseline, not a promise
of an exact count under tracing.** The missing records should distinguish
unreleased live receivers from a timeout bug and identify exit70 versus signal.
Acceptance after a sourced behavioral fix remains one instance, flat RSS/FMEM
after warmup and **zero restarts per 240 s**; that result is not yet established.

## Round 2: r238 retry order and console contract gaps

**R** is the one-based physical line number in
`/Volumes/Dane/orbkit-dev/private/s32/m9a-dev-29.m9a-rpdmem5-r238.observer.txt`.
45,797 lines; BEGIN R:2, END R:45695, no RPD4 ERROR or drop text in this file.
Separate capture stderr was not supplied, so this is not independent proof of
zero DTrace drops. Only the first 16 iterations have argument detail; later
errors and aggregate counters remain enabled. Do not describe every later
receive's timeout as independently decoded. Compare `ns` when joining CPUs.

### Initiating failure versus cleanup

First iteration, main TID 100134 and worker TID 172601:

| R lines | Observation and implication |
| --- | --- |
| 5–26, 101–103 | Initialize; new LoginMgr KID `9c1c`; real server PID 2000 accepts, all errno/status channels zero |
| 831–833 | Receiver TID 172600 enters `251`, **KID `9bee`**, queue 0, capacity 8216, NULL timeout; it stays outstanding |
| 1264–1269 | Worker deletes timer ident 1 on kqueue 17, filter **-7 / EVFILT_TIMER**, flags **2 / EV_DELETE**: ENOENT. Then **1 / EV_ADD**, data `0xbb8` (3000), succeeds. The worker continues initialization |
| 3966–3975 | TCP socket 19, SO_REUSEADDR (`4`) and bind all succeed |
| 3976–3978 | `setsockopt(19, 0xffff, 0x04000000, &one, 4)` fails **ENOPROTOOPT/42** |
| 4003–4006 | XI snapshot gives raw `101` registers beginning **fd 19, second word 3**; generated UNIMPL trace zeros are not caller arguments; syscall returns ENOSYS/78 |
| 4027–4030, 4059–4060 | Same worker shuts down/closes socket and reaches guest thr_exit; **no listen or connect in between** |
| 4070–4071 | Main then issues HID `0x80044852`, ENOTTY/25; socket teardown and the guest exit request have already happened |
| 4138–4174, 4199–4232 | User-event add/trigger/delete, helper wake, close and exit complete successfully |
| 4455–4464 | AV method `0x11` on KID `9c03` receives a real service reply: syscall, manager and method results all zero |
| 4509–4520 | Disconnect `310` then destroy `3` **LoginMgr `9c1c`**, both zero; not messaging `9bee` |
| 4521 | Immediate next Initialize |

**Inference:** the option refusal initiates the observed socket failure/cleanup
path, with netabort and HID occurring during cleanup. The earlier timer deletion
is deliberately followed by a successful replacement and does not stop setup.
Neither the HID error nor netabort's error can explain why socket setup was
abandoned *before* them. There is no earlier failing syscall in this first
iteration apart from that timer deletion. Registry requests succeed; the whole
capture has 8,923 successful registry returns (R:45774). EVF misses are background
polling; **542 is evf_wait**, not trywait. The IPC EINTRs begin at R:44185,
**after exit1** R:44184, and are shutdown effects, not retry triggers. Other
finite/background `251` calls return EAGAIN; do not conflate them with `9bee`'s
infinite waits.

**Limit on the inference:** the trace records system-call order, not userspace
branches. OrbAtlas does not contain the option's failure branch or establish
that its return is propagated to the retry controller. A concurrent userspace
condition could also request cleanup. Calling this a *proved* direct branch, or
asserting that accepting the option alone stops retries, would overstate the
allowed evidence.

### What the allowed sources establish

Orbdata facts were checked in the local `~/src/orbkit-dev/orbdata`, HEAD
`69c9082c4bf10111e34c7a49dd13c5b01fd28f71`; measured files used here are unmodified.
The contract generator still uses its existing `f35563c2bf5f` pin. No pin changed.
No retail kernel was read or analyzed, and no new Sony image inspection occurred.

* **Socket option:** no symbolic name, valid-value/error matrix, side effect or
  console return for `SOL_SOCKET/0x04000000` was found in orbdata's facts/names,
  existing research, or console expected files. The npxs caller facts at
  `measured/ps4/callers/npxs/libkernel/core.json#functions.fFxGkxF2bVo`
  identify other NPXS21006 setsockopt sites; for example +`0x23b93f` uses option
  **4**, whose return is read at +`0x23b944`. They do **not** identify this
  `0x04000000` site or its branch. There is no measured `libSceNet` fact set
  here. A constant `0x04000000` in a different argument position, SDK gate,
  mmap flag or event mask is not a socket-option definition. In particular it
  must not be renamed SO_REUSEPORT, SO_NBIO or an abort option by guesswork.
  Slot 105 currently calls native `sys_setsockopt`
  (`kernel/sys/compat/orbis/orbis_sysent.c:175`); our trace measures rejection
  by that path. Whether the **console** accepts it and what the FreeBSD layer
  must do are unresolved. No success-only adapter is added.
* **101/netabort:** `contracts/orbis/syscalls.toml` links the libkernel user
  stub +`0xbd0`, NID **UTR6wAkajxk**, to 101; status remains `missing`.
  Orbdata `external/ps4libdoc/known-names.json` names that NID `__sys_netabort`,
  **zJGf8xjFnQE** `sceNetSocketAbort`, and **w21YgGGNtBk** `sceNetEpollAbort`.
  [t2-net-init](t2-net-init.md#evidence-and-argument-layouts) records the epoll
  wrapper +`0x8810` ORing its second argument with `0x01000000` before 101.
  R:4003 has second word **3**, not that epoll bit. These facts suggest a
  distinct socket abort path, but do not establish its complete ABI, flag-3
  effects, errno, descriptor lifetime or waiter/kevent wake semantics. The
  other four snapshot registers are not evidence that 101 consumes six args.
  ENOSYS is our missing implementation, not a sourced console result; replacing
  it with success or shutdown would invent behavior.
* **HID `0x80044852`:** [t2-hid](t2-hid.md#other-direct-hid-libraries-read-inventory)
  records a four-byte input-only Pad ioctl at +`0x786a`, NID **KY0hSB+Uyfo**;
  there is no established symbolic name or kernel effect. Orbdata
  `measured/ps4/callers/npxs/libScePad/core.json#functions.KY0hSB+Uyfo`
  identifies NPXS21006 +`0xce6f2` in function +`0xce6d0`, argument 0 = 0.
  Its `result_use` is **call_before**, next call +`0xce738`: no direct result
  read is recorded before that call. This supports a cleanup interpretation,
  not a proved daemon-wide error policy. `libScePad/values.json` records a
  constant return path `0x80920005` and another call-dependent path, not an
  observed console ioctl return. `sce_hid.c` leaves unsupported ioctls ENOTTY.
  No unknown control is silently accepted.

### Required owner-run console evidence

These are isolated userspace measurements on owned handles, with no retail
kernel attachment, dumps or disassembly and no system settings/service policy
changes. Record firmware/SDK and caller identity; an ordinary title's EPERM
cannot settle a privileged system daemon's contract.

1. **Option acceptance/state:** create a private IPv4 stream socket, set
   SO_REUSEADDR and bind loopback/ephemeral port, then capture raw carry/RAX/errno
   for 105 at level `0xffff`, option `0x04000000`, four-byte value 1, preserving
   surrounding canaries. Query 118 before/after on the same owned socket if
   supported; repeat with 0 and 1, before/after bind, and with malformed sizes
   and a private bad pointer to establish validation. No remote peer or
   external traffic. A successful setter/getter alone establishes admission
   and state, **not its name or effect**. A sourced SDK/user-library definition
   or additional controlled behavior measurement must identify that effect
   before selecting a native socket operation.
2. **Retry branch:** use permitted userspace call/return observation of the
   original daemon's socket wrapper and initialization result, recording only
   call-site offsets, scalar option/status and cleanup ordering. Alternatively
   obtain an OrbAtlas userspace control-flow/result-use fact for the exact
   option site through its negative-return cleanup and retry branch. Do not
   force successful replies in the guest to infer console behavior. This must
   resolve whether failure is fatal, ignored, or concurrent with another abort.
3. **101:** first establish the socket-abort wrapper ABI and flag meanings from
   userspace facts or an authoritative header; then exercise that **public
   wrapper** against private loopback sockets/owned epoll objects with bounded
   waiter threads. Record pending-call errors, readiness/EOF, continued fd
   validity and repeated abort. Do not replay six diagnostic registers as a
   guessed syscall prototype. The epoll bit and socket value 3 need separate
   cases. Current evidence is insufficient to specify those flags' behavior.
4. **HID:** its unknown four-byte input command may change shared pad state.
   Keep this probe read-only: observe scalar input/status from the original
   daemon's *existing* ioctl and public wrapper, without injecting commands
   or changing focus/input/remapping. Establish its name/effect from additional
   userspace facts before an active owned-handle test. ENOTTY alone supplies
   neither a correct success answer nor a reason to ignore the operation.

### Receive lifetime: correct connection, correct operation

Detailed receives R:832 through R:34637 all use **9bee/queue 0/capacity 8216,
NULL**. The corresponding 16 disconnect/delete pairs use 16 distinct LoginMgr
KIDs, starting `9c1c`, ending `9ca3`. There is no `520` entry in the **whole-run
IPC entry aggregates**, R:45783–45788. A log named
`sceLoginMgrUtilityTerminate()` is not IPMI `520`/terminateConnection.
Round 1 traced the analogous persistent client to SceAppMessaging; r238 begins
selection after that client's creation and does not independently name it.

Thus **the observed iteration teardown does not disconnect or unregister the
receiver's own connection**. There is no sourced console rule that closing
LoginMgr should cancel another live connection's queue. Waking every process
receiver after any disconnect would cross IPC boundaries and discard valid work.

Production `sce_ipmi.c` already handles actual matching teardown:

* `ipmi_message` pins the connection, loops under the domain mutex, and after a
  CV wake checks `!c->live || c->client_dead` before sleeping again; dead peer
  returns ESRCH, other closed connections ECONNRESET. NULL has no deadline.
* `ipmi_disconnect` queues kind 3 and waits for a real server `222`; that
  `ipmi_handshake` branch calls `ipmi_close`. `ipmi_close` marks `live=false`,
  unpublishes its session, broadcasts `changed` and retains storage until the
  receiver drops its reference. `ipmi_remove` of the matching client/session
  also closes/broadcasts. Unrelated connection wakes simply recheck and sleep.
* `ipmi_control` for `520` queues A0 and marks `terminated`, cancelling pending
  sync requests; it is **not a completed disconnect**. The message-wait loop
  does not check `terminated` or `disconnecting`. Same-connection 520 alone
  therefore does not end an empty queue wait today. No measured fixture proves
  that this should change. Tests of sync cancellation do not establish queue
  termination semantics.

Console distinctions: [C46](t2-ipmi-step46.md#reference-results-2026-10-24)
explicitly leaves queue/disconnect cancellation unmeasured. S22
`s22_ipmi_all.app.expected:931–987` measures 520/A0 and no completed disconnect,
with **no blocked 251**. [C7](t2-ipmi-step7.md#measured--cases-117), case 6,
`t2_ipmi_c7.expected:87–101`, measures peer death returning **ESRCH/3** from
finite 251, untouched result/actual/data and remaining timeout. Client-death
case 13 cannot observe the dying thread's return. None establishes the exact
errno/writeback or wake timing for own `310/222`, destroy or 520 during **NULL
251**. Local ECONNRESET there remains DESIGN, not a console measurement.

The missing lifecycle probe should create two private endpoint/client pairs;
start finite then NULL `251` on pair A; complete B's `310/222/3` and verify A
remains waiting; then separately perform A's `310/222`, session/client destroy,
and `520` (draining A0 without disconnecting). Record entry/return and which
action releases the waiter, raw errno/result/actual/data canaries and timeout
writeback. Use an independent bounded supervisor and interrupt/join rescue;
never leave a NULL waiter behind. Repeat with multiple waiters. This establishes
matching teardown and isolation without touching the system services or kernel.

### Exit, counters, changes and expectation

R:44183–44184 measures native exit **70**, signal 0, **1,500 threads**;
R:45694 gives 1,487 starts. XI report probe is absent in this guest, so r238
contains **no XI initialization-error or memory-category report**; the earlier
INIT/EAGAIN evidence plus this terminal thread count supports thread-cap
exhaustion. R:6 starts at 11 threads/15,787 RSS pages/227 map entries;
R:43461 reaches 1,369/124,649/11,010, but is **not the last snapshot**:
R:44131 is **1,488/133,936/11,969**. Native RSS page counts are not KiB.

Use the actual aggregates, rather than counting a RETURNCOUNT line as an extra
RETURN: **1,486** option-42, 101-78 and HID-25 failures each (R:45751–45758),
**1,487** kevent-2 (R:45759), **1,488** IPC EINTR (R:45760), **27** IPC EAGAIN
(R:45743), **448** evf_trywait EBUSY (R:45747). There are 1,486 completed
teardowns and **an incomplete 1,487th initialization**. This explains the
one-count excess in the supplied failure summary. R:45722/45769 has 5,947
guest thread admissions; native/guest exits each 4,458. These are not a kernel
thread-creation failure: exhaustion happens in native XI preparation afterward.

Observer fixes are ported from the installed copy: `zdefs`, native pmap resident
pages/map fields, `td_uretoff.tdu_retval[0]`; retain the existing XI kind-4
exclusion. Comments now explain absent XI data and RSS units. The new
`test_rpd_null_receivers_ignore_other_disconnect_and_wake_on_own_close` runs
production `sce_ipmi.c`, uses two 8216-byte NULL receivers, completes another
client's disconnect/delete, then verifies both receivers return ECONNRESET on
their own completed disconnect/client destroy/session destroy. Outputs stay
unchanged and all objects/charged bytes are reclaimed. This is a host DESIGN
regression, not a console oracle. Earlier finite timeout, signal, peer-death,
copy-fault/FIFO retention and disconnect churn tests remain in place.

**No kernel behavior change is sourced.** Kernel files, contracts and pins are
unchanged, so changed-kernel-file arm64/amd64 `clang -fsyntax-only` checks have
an empty input set. No make.py, image build or VM run. Host-suite and contracts
results are recorded in `/private/tmp/rpd2/handoff.md`. Contracts check passes
(366 syscalls, 52 structs, 16 exports); the mocked host observer parser passes.
The full Orbis host run executes 1,344 tests, with 10 skips, 12 failure records
in the unchanged gate fixtures (their temporary repo omits the keys-step
script), and four unchanged syscore capture-test errors trying to create the
sandbox-protected shared `obj/s24` directory. None is an IPC regression; this
is **not a full-suite pass**. See `round2-host-tests.log` in that directory.
The separate production IPMI run passes **91 tests** (`round2-ipmi-tests.log`).
The requested `bd update op-1y2.13 --append-notes` was attempted but did not
persist: workspace-gate and Dolt LOCK opens return operation not permitted.
Exact errors are in `round2-bead-update.log`; no bead was closed.

Expected next VM behavior with these changes: the same retry/receiver growth
and eventual exit 70 can recur. This single-instance observer ends after exit
and cannot supply a 240-second restart count; do not extrapolate its ~56.5 s
instance lifetime across boot or untraced steady state. Round 1's approximately
eight restarts/240 s is only the prior baseline. **Flat threads after warmup,
no exit 70, and zero restarts/240 s remain acceptance criteria for a later
sourced fix, not results or predictions of this observation/test-only patch.**
