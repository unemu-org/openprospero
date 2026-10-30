# S27 — first-boot setup to home (op-hdt.8)

2026-10-30. Worker branch `s27/home`, originally from main `807dc10`.
Async IPMI blocker 1 was committed by the supervisor as `4ba33f8` (S27.6),
and the approved in-memory RegMgr overlay as `d2e1979`. The supervisor
committed the optional flag-output repair as `034a4e7` and the per-jail
mount-bound repair as `7700755`, native VM syscall dispatch for 75/203/204
as `7eb9fdc`, and `allow.mlock` as `cfceb94` after the home3 diagnosis below.
The IPMI receive-poll and disconnect-output repairs were committed as
`8199ee9`. Current uncommitted work adds first-boot daemon authinfo profiles
from the complete retail rerun committed as `74a8c15`. The supervisor's 2026-10-30
permission decision enables `allow.mlock` under FreeBSD's existing
`RLIMIT_MEMLOCK` and `vm.max_user_wired` bounds; the repaired DB recovery path
is retained. The supervisor's home4 still did not reach **"Your PS4 is Ready"**.
**Acceptance after these fixes remains unverified:** no further S24 is run
by this worker. Persistence remains separate work, `op-hdt.9`.
Architecture/ADR files and protected build inputs were not changed. Only the
measured authinfo policy is extended; registry initial values stay immutable.
No retail kernel was inspected. This worker made no commit or bead closure.

## Observed boundary and evidence limits

**VM, existing S24 eula2 capture:** after the original setup reaches
"Your PS4 is Ready", removing Settings leaves the background. The recovery
failure predates Start Now. Under the private run root
`/Volumes/Dane/orbkit-dev/private/s27-eula-r2/runs/eula2/`:

| Source | Observation |
|---|---|
| `trace.txt:607917` onward, 156754–156758 ms | ShellUI submits async `0x150007`, sequence 2568; ShellCore's `242` returns ENOENT and `444` returns EINVAL; ShellUI's `243` returns ENOENT. Share promotion fails and the next submission exhausts the configured slots. |
| `terminal.txt:3451` onward | Dispatcher diagnostic names request method `0x150007`; recovery fails Share promotion, begins AvContentDb, then records progress 0.78. |
| `stacks.txt:506` | ShellUI TID 100723, `SceDbRecoveryThread`, sleeps in `ipmi`. |

The private summary `private/bench/post-setup-analysis.txt` reports six
accepted submissions, six rejected responses and six rejected acknowledgements,
followed by ENOSPC. Reclamation needs acknowledgement and consumption, so
raising the slot limit would only delay exhaustion. The observer explicitly
sets `absence_claims_supported=false`: missing records establish only what
was not observed. These are observations from the existing capture, not a
replay with this patch.

**INFERRED UI consequence:** the earlier read-only analysis identifies
BootManager's recovery-completion wait and its plugin-unloaded completion
flag. Stuck recovery explains the background-only interval, but its live
BootManager PC was not captured. This patch does not establish arrival at
home, successful login, or resolution of independent registry failures.

## 11.00 userspace sources

All addresses are module-relative virtual addresses. Files remain outside
the repository under `~/ps4-abi-store/ps4/firmware/11.00/`. This work reread
the native callers and wrappers with LLVM objdump; no disassembly or Sony
bytes are added to the repository.

| Key | File under firmware root | SHA-256 |
|---|---|---|
| I | `system/common/lib/libSceIpmi.sprx` | `e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743` |
| E | `system_ex/app/NPXS20001/eboot.bin` | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |
| C | `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |

**READ, distinct request and response methods:**

- E+`0x5ad5cf` supplies `0x150007` to the async invoke slot; the paired
  retrieval at E+`0x5ad616` supplies `0x150008`. C+`0xd14a17` supplies
  `0x150008` to the async response slot. The retrieval uses zero output
  descriptors and still receives the separate signed method result.
- DbPreparation independently supplies `0x160009` at E+`0x2ef69` and
  retrieves `0x16000a` at E+`0x2ef96`. No request-to-response arithmetic
  mapping belongs in the transport.

**READ, framing and acknowledgement:** the existing
[step 5/7 layout evidence](t2-ipmi-step57.md) remains applicable.

| Layout/identity | 11.00 caller source |
|---|---|
| Submit outer block: 48 bytes, context destination pointer at +32, mode at +40 | I+`0x4850` |
| Response outer block: 32 bytes, method +0, context +4, result +8, count +12, descriptor pointer +16, mode +24 | I+`0x4920` |
| Retrieval outer block: 40 bytes, method +0, context +4, result pointer +8, count +16, buffer pointer +24, mode +32 | I+`0x4a60` |
| Receive control: 24 bytes, size +0, kind +8, KID +12, dispatcher object +16 | I+`0x1d90`, existing generated `sce_ipmi_layout.h` assertions |
| Async payload: session object +0, request method +8, context +12, count +16, then length/data pairs | Descriptor parser I+`0x2b10`; simple parser I+`0x3220` |
| Descriptor callback acknowledgement | I+`0x2be2..0x2bed` forwards the control KID, payload context and original request method to I+`0x49f0` |
| Simple callback acknowledgement | I+`0x32b0..0x32bb` forwards the same identities |
| Op `444`: server KID, four-byte context block, original request method cookie | I+`0x49f0..0x4a2b` |
| Legacy simple response method zero | I+`0x3bb0..0x3bee` |

The KID needed by `444` is the server KID. The session object remains in
the payload for dispatch and the service responds through its session KID;
substituting a server object into the payload would break that distinction.
No public structure or wire offset changes in this patch.

## Implementation and preserved invariants

[sce_ipmi.c](../../kernel/sys/compat/sce/sce_ipmi.c) correlates `242` by
the caller-owned session's connection and the domain-unique context.
It accepts the response method independently of the submitted method and
publishes `response_method` only when response data, lengths, signed result
and notification commit under the domain mutex. A response copyin fault or
final syscall-result copyout fault leaves the request delivered and retryable.
The original request method remains immutable for `444` matching.

Once DONE, `243` checks the committed response method. Before completion,
an owned context returns the existing pending error EWOULDBLOCK/EAGAIN:
there is no response method yet to validate. Legacy simple reply/get still
requires method zero. Wrong response methods after completion, wrong
connections, duplicate responses and duplicate acknowledgements cannot
consume a result. Existing error ordering and context/slot policies remain
compatibility assumptions rather than new retail measurements.

Receive controls for async kinds `43` and `53` now carry the receiving
server's KID. The request payload and synchronous/lifecycle framing retain
their existing layouts. Receive copy faults still roll delivery back, and
the second receive copies the same request with the correct control KID.

User copies and allocations remain outside the mutex. Response and callback
copy reservations remain independent, so the dispatcher's acknowledgement
can race a worker's response copy. Request references pin the connection,
endpoints and immutable completed data through teardown; completed retrieval
copies can finish after server exit. Neither method matching nor this KID
change releases ownership early. Successful acknowledgement plus successful
consumption unpublish the request, and the final request reference returns
the async slot and byte charge. Limits, fatal lifecycle policy and per-image
ownership checks are unchanged.

## Async IPMI validation and artifact (S27.6)

**HOST:** `PYTHONPATH=tests/orbis python3 -m unittest
tests.orbis.test_ipmi tests.orbis.test_ipmi_guest -v` passes **75 tests**
(61 production-handler tests and 14 guest-runner tests). The three added
handler regressions failed on the original implementation. Coverage includes:

- Both reached request/response pairs, a zero response ID, zero output
  descriptors, retrieval using the response ID, rejection of the request ID
  after completion, and acknowledgement using the original method and the
  KID returned by receive.
- 128 alternating promotions with **one configured slot**, both
  consumption/acknowledgement orders, ENOSPC while either owner remains,
  strictly increasing contexts and exact request/byte recovery after each cycle.
- Another connection's response/get rejection, receive rollback, response
  input and final-result faults, pending retrieval during a gated response
  copy, racing acknowledgement, acknowledgement-result faults, and retained
  results after retrieval faults. Existing teardown-during-copy coverage now
  also retrieves a response whose method differs from its request.

Existing host lifecycle assertions and guest fixtures that expected the
session KID in async controls were corrected. `ipmi_step57.c` now sends the
two reached request IDs, replies/gets with their distinct response IDs and
acknowledges using the actual receive control KID. Simple mode retains its
zero response method. The multi-session fixture locates async sessions by
the payload session object and checks the shared server KID separately.

**BUILD:** all 66 module C sources compiled with the existing pinned
FreeBSD cross-build flags and linked as `orbis.ko`. The existing host
`ctfconvert`/`ctfmerge` tools added CTF data. IPMI additionally compiled with
`INVARIANTS`, `INVARIANT_SUPPORT` and `WITNESS`. Three modified freestanding
guest images built and linked, and the public-wrapper fixture compiled.
The guest images were not executed. `tools/contracts/contracts.py check`
passes (365 syscalls, 43 structs); `git diff --check` passes.

All build outputs are under `/private/tmp/s27-home/`: `build_module.py`,
`module/compile.json`, `module/ctf.json`, `module-build.log`,
`ipmi-tests.log`, `guest/` and `module/orbis.ko`. The build uses existing
generated headers read-only; it does not run the full kernel/image gate or
write the shared object directory outside the sandbox. Module SHA-256:
`fe561e960f4292a5812600de9484112c66e8b0c83dcd2cd92cd588d629ec480e`.

**Supervisor acceptance still needed:** replay the original first-boot
flow with this module and fresh run overlays. Require successful `242`,
`243` and `444` for the promotions, progress beyond AvContentDb and recovery
completion. Then record original UserService login and the actual home
screen or next failure. Transport tests alone do not satisfy `op-hdt.8`.

## home1 startup regression: omitted event-flag output

**VM, supervisor comparison:** home1 under
`/Volumes/Dane/orbkit-dev/private/s27-home-r1/runs/home1/` uses the
async-IPMI commit, before the registry overlay. Its `pad-ipmi-summary.json`
aggregates the trace carried in `results.log`; the extracted `trace.txt`
provides the physical line references below. Compare it with eula2 under
the private run root given above, on `807dc10`.

| Boundary | eula2 | home1 |
|---|---|---|
| First async DbPreparation `0x160009` | `trace.txt:104829`, 37375 ms; response `242` fails and dispatcher `444` fails | `trace.txt:106199`, 38232 ms; `444` succeeds at 38236, `242` succeeds at 38237 and `243` succeeds at 38240 (`106282`) |
| Startup async `0x30025` / `0x30027` | `trace.txt:332131/332157`, 97338/97341 ms; acknowledgements fail, no completed response is evidenced | `trace.txt:332376/332445`, 98419/98426 ms; results commit at `332676/332774`, 98460/98472 ms |
| Startup wait immediately after those responses | No corresponding early wait-copy failure observed | `trace.txt:332687/332793`, 98461/98474 ms: both ShellUI `490` calls return EFAULT |
| Aggregate async operations | 6 submissions; 6 `242` ENOENT and 6 `444` EINVAL | 204 submissions; 203 successful `242`, 204 successful `444`, 196 successful `243` |

The aggregate method attached to a response is the request method from
`ipmi_finish`, not the response's method field. In particular, its
`242 method 0x160009` row does not contradict the sourced `0x16000a`
response/get ID. The bounded observer still sets
`absence_claims_supported=false`; aggregate differences are not a complete
instruction-by-instruction alignment of these runs.

**READ, previously unhandled call form:** 11.00 `libSceSystemService.sprx`
(SHA-256 `54fac564c42cc1aba3b2ff581f95bd6edd40be8e7f7eb9dac9c920674a37e6eb`)
submits `0x30025` at +`0x92aa`, waits at +`0x92c2..0x92d2` with mode
`0x21`, **NULL flag-output pointer** and NULL timeout, then retrieves
`0x30026` at +`0x92e4`. The second worker submits `0x30027` at +`0x9494`,
waits with the same arguments at +`0x94ac..0x94bc`, then retrieves
`0x30028` at +`0x94ce`. The helpers at +`0xd280/0xd350` supply one input
of 16/4 bytes, matching the observed 40/28-byte request framing; the get
helpers at +`0xd2f0/0xd3b0` supply **zero output descriptors**. Their only
retrieved output is the signed method result. These are calls issued inside
ShellUI, not evidence that this numeric prefix identifies UserService.

The already hashed ShellUI E image has additional callers at
+`0x58e702/0x58e82e` which use mode `0x11` with NULL output/timeout.
Their same-numbered methods have different descriptor schemas: those
helpers must not be substituted for SystemService's startup schema solely
by matching a method ID. I+`0xe60` forwards the wait arguments;
I+`0x5570`, especially `0x55df`, places the optional output in the existing
outer block at +24. No new wire layout or service result is invented.

**Confirmed transport defect and repair:** the async changes allow real responses/notifications
to complete. The existing `ipmi_flags` path then unconditionally tries to
copy the flag snapshot to that NULL address and returns EFAULT, rolling
back consumed bits. The original caller branches around result retrieval
on that error, leaving callback-complete results unconsumed. This establishes
a transport defect, not the cause of every later fault in home1. The old broken
response/acknowledgement path hid this defect by leaving those waits asleep.
The separate signed error `0x80020010` carried by home1's first `0x30025`
response remains a service result; it is not replaced with transport success.

The fix omits only the snapshot copy when the flag-output address is zero.
Timeout updates and the syscall result copy still run. A non-NULL invalid
output still faults; output, timeout or result copy faults still restore
consumed bits. Null output on the shared try-wait path follows the same
compatibility policy. Whole-word clear mode `0x10`, error ordering and
retention/rollback policies retain their documented provisional status;
this is READ caller evidence, not a new retail measurement.

Response-method correlation, server KIDs for async controls, session objects
in payloads and the two-owner reclamation condition all remain intact.
Synchronous receive controls still carry the session KID. No slot limit or
synchronous admission rule changes.

**HOST:** the new startup replay fails on `d2e1979` with the observed
`490 EFAULT`, then passes with the repair. It exercises DbPreparation's
`160009 → 16000a` completion first, acknowledgement before response,
both startup request/response pairs with their sourced input sizes and zero
output counts, blocking and already-ready mode-`0x21` NULL-output waits,
unchanged signed service errors, concurrent completions on distinct bits,
a real synchronous exchange while an async result is retained,
consumption/reclamation and cleared flags. A second regression preserves
poll/timeout errors and bad-pointer/final-result rollback. The raw and
original-library `ipmi_step57` fixtures now exercise mode `0x11` with NULL
output too. `PYTHONPATH=tests/orbis python3 -m unittest
tests.orbis.test_ipmi tests.orbis.test_ipmi_guest -v`: **77 tests pass**.
All 66 module sources build, CTF conversion/merge passes, IPMI builds with
INVARIANTS/INVARIANT_SUPPORT/WITNESS, and both fixture forms compile.
Contracts check and `git diff --check` pass.

Current repair module: `/private/tmp/s27-ipmi-startup/module/orbis.ko`, SHA-256
`0a62a7907824587c3813d1ed7f2a0cded199477767b3d9885155f0b32cf217d7`.
Commands, the failing-before/passing-after host results, module/fixture
builds and the S24 command are retained under `/private/tmp/s27-ipmi-startup/`.
The three protected supervisor harness files remain unchanged.

**VM, worker replay `startup-null-output`:** fresh private overlays, the
same base image/providers, firmware, pad and graphics modules/backend as
home1, its input schedule through 220 s, and an isolated network hub keeping
the PCI layout. The installed module hash matches the artifact above.
All five submitted async calls have successful responses, acknowledgements
and retrievals; `490` has no EFAULT aggregate. One ShellUI image survives
to the final observation, with no watchdog force-abort. Its later exit at
277979 trace ms follows the harness's gcore snapshot, outside the observation
window. This run cannot establish visual acceptance: compositor submissions
fault with code 5 from their first submit, with zero executed draws.
`vulkaninfo --summary` independently fails with ERROR_INCOMPATIBLE_DRIVER:
MoltenVK reports that Metal is unavailable in this sandbox.
Artifacts: `/private/tmp/s27-ipmi-startup/s24/runs/startup-null-output/`.

### Replays, bisect limits and remaining native fault

**VM, `startup-notify-headless`:** no-draw execution permits the main loop
to progress despite sandbox Metal being unavailable. The same repaired
module, base/providers and pad schedule through 220 s yield 190 async
submissions/acknowledgements and 189 successful responses/retrievals;
there is no `490 EFAULT` aggregate. DB recovery passes AvContentDb, and the
promotion loops reclaim their slots. However, ShellUI still faults at
175575 trace ms and exits at 175732 ms. Its replacement starts at 186698 ms.
Thus the optional-output repair does **not** close the reported regression.

**Control warning:** eula2 `terminal.txt:2585` already contains the initial
70015-ms force-abort warning, before controller setup. home1's analogous
warning is at line 2588. It must not alone be classified as a regression.
The baseline eula2 ShellUI PID 2584 survives until the final harness snapshot
at 1330048 ms; home1 PID 2630 faults at 165541 ms and exits at 165637 ms.
The later deaths and repeated restarts are material differences.

**VM, isolated transport variants:** retain the NULL-output repair and
change one prior async behavior at a time, in private sources/artifacts
only. Both runs use the same base/providers, no-draw execution, 8 CPUs/4 GiB,
165-s input/observation schedule and isolated hub. They ran concurrently,
so startup is later than the single-VM run; these are transport diagnostics,
not a visual acceptance comparison.

| Private variant | Async results | Interpretation |
|---|---|---|
| `old-kid` | 6 successful responses/gets, 6 `444 EINVAL`, then 3 submissions return ENOSPC | Old session-KID controls prevent callback ownership release and halt recovery again. |
| `old-match` | 5 `242 ENOENT`, 5 successful acknowledgements, no successful get | Old request-method correlation prevents response completion again. |
| `base-ipmi` | Original `807dc10` IPMI source, other objects current; 6 `242 ENOENT`, 6 `444 EINVAL`, 0 successful gets; no native SIGSEGV | Baseline control; preserves the broken recovery boundary. |

Neither one-change revert records the MusicCore fault during its capture,
but both deliberately restore a broken DB-recovery prerequisite. This does
not justify reverting a sourced async identity/correlation contract. It also
does not isolate reclamation as faulty: suppressing reclamation prevents
further real service work as a consequence of exhausting the existing bound.
No production revert, raised limit, invented user or fabricated service
reply is included.

**READ / VM, native fault provenance:** home1 `trace.txt:653055` records
SIGSEGV at PC `0x803b6fcac`, address zero, on the ShellUI main thread.
The original `app.exe.sprx` (SHA-256
`ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c`)
is based at `0x803470000`; +`0x6ffcac` lies in
MethodDef 47935, `Sce.Vsh.ShellUI.MusicCoreServer.MusicCoreServerControllerImpl.OnAppKillEnd`
(start +`0x6ffb70`). The stack also passes through `platform.dll.sprx`'s
`Sce.Vsh.ShellUI.Lnc.EventMonitor.Update` (+`0x2f8d0`, return PC +`0x2fb00`).
The same app PC faults in `startup-notify-headless`. The callback loads the
object's +`0x90` field and dereferences it without a NULL check at +`0x6ffcac`.
`Initialize` (+`0x6fe9d0`) sets that field; a termination continuation
(+`0x6ffed0`) clears it. These captures do not establish which lifecycle
transition preceded this event or which missing prerequisite caused it.
MethodDef-to-AOT association uses the existing `regmgr_keys.py` metadata and
unique rel32 method-address-table parser, not incidental native code order.
Only 11.00 userspace was inspected; all disassembly remains private.

**VM, targeted lifecycle replay `music-lifecycle-r2`:** use the existing
native fasttrap registrar with seven private, hash-pinned app offsets. A
private Python launcher substitutes only the generated observer fragments;
no repository harness, Sony image, input value or native service reply is
changed. All seven probes arm at uptime 134994 ms, before the constructor
hit at 147780 ms. The observer records **no Initialize, initialization
publication, Terminate or termination-clear hit** before the target dies.
Five kill callbacks see the field as NULL. The last, at uptime 231279 ms,
has event type 4 (AppKillEnd), app ID `0x60000c06` and `errorCode=0`;
+`0x6ffbe9` records passage through the title-match branch at 231281 ms.
The same instant is the NULL native fault at trace 188871 ms; ShellUI exits
at 188971 ms. All 192 async submissions, responses, acknowledgements and
retrievals succeed in this diagnostic, with no `490 EFAULT` aggregate. The event
app ID is joined to **NPXS21007, Music Core Server** by the original launch
and unload logs (`results.log:7466/7658`). Event-field names come from the
original platform image's nested `Event` metadata; the +`0x44` error test
and +`0x18` title-string lookup are read in the app callback.

The constructor/kill object addresses differ. Managed relocation can change
addresses; no identity inference is made from the address alone. The
seven-probe stream has one constructor, no initialization or termination,
and five callbacks before the first ShellUI exit. All trace errors remain
reported: the native worker ends with **target-exited**, the expected failure
for this diagnostic, not an accepted startup window. The original event
values and process restarts remain intact. The extra request observer also
identifies async `0x30002` as **SceAppDbIpc**, context 14, rather than Lnc;
this is another concrete reason not to identify a service by method prefix.

**Remaining boundary:** a matching Music Core kill event reaches the
controller before its initialization. Repeated native daemon launch/mount
failures are present, but their causal connection to the missing
initialization is not established. The captures do not show a corrupted
IPMI message or an incorrect response/context match. Suppressing the event,
returning a fabricated failure/success, pre-initializing a managed object or
stalling reclamation would hide this boundary. No such change is included.
The remaining task is to establish the original daemon-launch and controller
initialization prerequisites and replay with working graphics. The current
patch fixes the proved optional-output transport error; it does **not** fix
both the complete reported startup path and DB recovery to home acceptance.
Artifacts, command records and the private diagnostic launcher are under
`/private/tmp/s27-ipmi-startup/`; the first diagnostic attempt stopped before
Sony startup because its additional tracemem size was not constant. The
corrected `music-lifecycle-r2` observer and the earlier transport variants
are retained separately under `s24/runs/`.

## home3: startup comparison and Music Core allocator failure

The supervisor's full-draw run is
`/Volumes/Dane/orbkit-dev/private/s27-home-r3/runs/home3/`, on `7700755`.
Its mount repair has removed the previous mount-admission failure. The
following diagnosis does not read a retail kernel, modify Sony userspace,
fabricate service replies or suppress watchdog/events.

### The initial watchdog is present in the successful baseline

**VM:** eula2 does have the same initial watchdog sequence. Its
`terminal.txt:2354` says SIGQUIT after **60045 ms**; `:2585` says force-abort
after **70015 ms**. home3's corresponding lines are `:2321` (**60086 ms**)
and `:2516` (**70104 ms**). Both then continue into XfGraphics and setup.
The first watchdog text therefore cannot establish a new regression from
async IPMI or the overlay. The later repeated warnings correspond to new
ShellUI generations after its native faults; they are a different boundary.

| Observed main-thread boundary (trace ms) | eula2 PID 2584 / TID 100346 | home3 PID 2581 / TID 100131 |
|---|---:|---:|
| ShellUI exec | 27762 | 27927 |
| PsmFramework initialization | 30757 | 30899 |
| PsmFramework LoadModules start | 33917 | 34179 |
| Last ReactNative telemetry loads | 75732/75735 | 76070/76073 |
| InitializeTopMost | 77381 | 77739 |
| Graphics initialization complete | 92294 | 93036 |
| InitializeBeforeRendering complete | 96252 | 97022 |
| Controller page becomes active | 114418 | 115009 |
| Language page becomes active | 131261 | 131444 |

**What the early snapshots/trace show:** home3 `setup.txt:334` catches the
original main thread in `sys_dynlib_load_prx+0x1fa`; other threads wait for
its loader lock. Between 30 and 80 s, **373** `dynlib_load_prx` path returns
are recorded for home3, versus **370** for eula2. Successful image loading
continues throughout the 49–76 s interval in which the main thread has no
umtx/log records. This is not a 27-second wait established by that gap.
The production handler loads/maps the dependency graph, relocates and binds
it under the aspace lock (`sce_dynlib_sys.c:355`). The shared startup delay
consists of sequential managed/native image loading/initialization followed
by graphics initialization, rather than evidence of one 60-second IPMI
wait. The initial main thread's longest paired observed umtx wait before
110 s is 1122 ms in home3 and 378 ms in eula2. There is also a 10.796/11.747-s
interval between the main thread's graphics-protocol read and its allocator
log in home3/eula2; the trace alone does not partition that interval into CPU,
GPU and other waits. Final `stacks.txt` is later and cannot be treated as a
snapshot of the initial main thread's first minute.

The same **ordered 25 observed main-thread IPMI request kind/method pairs**
occur through 110 s in both runs, including `12340000/0f/01/02`, `ce110007`,
`34560000/03/04`, `30013`, `30008`, `24` and `3000c` plus lifecycle records.
The earlier global async divergence remains the deliberate repair of
DbPreparation `160009 -> 16000a`: home3 completes it; eula2 rejects its
response/acknowledgement. It is not a new main-thread stall. The capture is
bounded (`absence_claims_supported=false`), so the matching observed sequence
is not a claim that every instruction/syscall is identical or that all
unrecorded overlay writes have been excluded.

At the first SIGQUIT attempt, home3 `trace.txt:294783..294784` at 88274 ms
and eula2 `:292317..292318` at 88063 ms both record syscall **37 ENOSYS**.
The force-abort path also logs `0x8002004e` in both terminals. No early
successful kill is evidenced. home3's first main-thread native fault is
instead at **169455 ms**, the previously identified MusicCore
`OnAppKillEnd` callback. It follows the Music Core process's allocator fault
at 166023 ms. The contact sheet contains a rendered language page, consistent
with the UI logs; a black sampled frame is not proof that setup never ran.
No watchdog threshold, early UI state, IPMI correlation or registry value
is changed to hide this shared startup behavior.

### Syscall 203 is the cause of Music Core's NULL mspace

**READ, pinned 11.00 userspace:**

| File | SHA-256 |
|---|---|
| `system/vsh/app/NPXS21007/eboot.bin` | `2165360dfa366cae5a61804517b9f922aa5e37f43c03fd53f49e6bc3f9b3cd10` |
| `system/common/lib/libkernel.sprx` | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| `system/common/lib/libSceLibcInternal.sprx` | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |
| `system/common/lib/libSceShellUIUtil.sprx` | `0922681b22a19f8dbd83fa15fcbeb93b1a5d2b31eea4014f125e6b68bc0c5965` |
| `system_ex/app/NPXS20001/psm/Application/Sce.Vsh.VideoRecordingWrapper.dll.sprx` | `d8adc7ff0510e12f91a3f6198c35065157c61fb4318b21f66eeee85334c380a9` |

The original NID/import relocations establish this call chain in Music Core
(relative ELF VAs; the application is loaded at `0x400000`):

1. +`0xac0` lazily initializes a private **0x8000-byte** heap.
2. +`0xb00` calls `sceKernelMapNamedFlexibleMemory` through +`0x5e090`.
3. +`0xb12` calls `sceKernelMlock` through +`0x5e0a0` with that address and
   length. The original libkernel export +`0x14920` forwards both arguments
   unchanged to +`0x1030`, syscall **203 / mlock**.
4. Only zero return reaches +`0xb3c..0xb52`, where `sceLibcMspaceCreate`
   stores the heap pointer in the global at +`0x8c0e0`.
5. A nonzero lock result takes +`0xb1f..0xb3a`: release flexible memory,
   then unmap it, and leave the mspace NULL. `sceKernelReleaseFlexibleMemory`
   at libkernel +`0x17450` checks 16 KiB alignment and invokes **75 / madvise**
   at +`0xa30` with advice **5**. That second missing syscall is cleanup,
   not the branch that prevented mspace creation.
6. Music Core's +`0xc00` allocation wrapper calls initialization, then
   unconditionally passes the global mspace to `sceLibcMspaceMalloc`.
   Its startup constructor +`0x4d3e0` requests 0x20 bytes through this path.
7. The fault PC `0x8000bb358` belongs to **libSceLibcInternal**, mapped at
   `0x800090000`: relative +`0x2b358`. The allocator dereferences the
   NULL mspace at +0x38. Its caller is +`0x33c47` (return +`0x33c4c`), then
   Music Core +`0x4d3e5`, matching the captured stack and `rdi=0`.

**VM:** `trace.txt:662817..662839` records Music Core PID **7620**:
203 ENOSYS, the advice-5 cleanup for `0x800208000/0x8000`, 75 ENOSYS,
the +0x38 SIGSEGV, then exit. The generic nosys argument display contains
zeros because the old sysent entries had **sy_narg=0**; these are not proof
that the application passed NULL to mlock. The source wrapper and the
madvise-specific register trace establish the real range. Nearby missing
calls must not be implemented based solely on temporal proximity; here the
userspace conditional proves the 203-to-NULL-mspace dependency.

### Implemented dispatch, resolved permission boundary and validation

The existing firmware-pinned contract records already identify **75 madvise,
203 mlock and 204 munlock** as FreeBSD calls, with stubs +`0xa30/+0x1030/+0x1050`.
They now have partial status and guest evidence anchors. The standard
contract and sysent generators produce native `sys_madvise`, `sys_mlock`
and `sys_munlock` entries with **3/2/2 arguments**, native auditing, errors,
VM lifetime/accounting and resource-limit checks. No synthetic successful
wiring or new VM implementation is introduced. Unreached retail edge
semantics, including unaligned 16 KiB range behavior, are not claimed.

**Permission boundary resolved, supervisor decision 2026-10-30:** the Sony
jail now sets `allow.mlock=true`. The reason is the measured Music Core
32 KiB `sceKernelMlock` before `sceLibcMspaceCreate` described above.
`tests/orbis/run.py` requires the same active-jail permission. The bounds are
FreeBSD's existing per-process `RLIMIT_MEMLOCK` and global
`vm.max_user_wired`; no new budget mechanism or limit increase is introduced
(ADR-010). The 32 KiB allocation is a caller requirement, not a universal
Sony memory budget. Native failures and accounting remain intact. No user,
login or service result is invented. Applying this configuration still
requires live S24 validation before claiming Music Core or home acceptance.

The guest fixture recreates the reached 32 KiB allocation/range-lock/cleanup
pattern: 203 must wire the allocation and 204 must release its wires;
75/advice 5 must succeed on private anonymous memory and invalid advice must
fail. The fixture then locks the range again and unmaps it while wired,
exercising native unmap's wire release as well as explicit munlock. Cleanup
is attempted even if relocking fails. For whole-process calls, 324 uses
zero flags and requires native EINVAL after the privilege check, without
wiring the test process. 325 must succeed before any range has been locked;
munlockall cannot wire new pages. The old EPERM anchors are deliberately
replaced in both the fixture and syscall contracts. Host regressions require
each new evidence line and matching jail configuration/runner parameters.

The original dispatch regressions fail against `7700755`:
missing native dispatch and missing per-operation evidence cannot pass.
They also require the new syscall selectors to select the actual FreeBSD
VM gate group. **75 host tests pass**, including guest/native fixture links,
ABI layout compilation, evidence parsing, runner checks and mmap adapter
regressions. Contracts check and `git diff --check` pass. All **66 module
sources** compile/link and CTF conversion/merge passes.

**Permission-change host validation:** all **98 tests** pass with
`PYTHONPATH=tests/orbis python3 -m unittest test_freebsd_class test_run test_mmap_bits test_console test_vnet -v`.
This includes compiling/linking the revised guest fixture and native helpers,
ABI layout checks, evidence parsing and jail configuration consistency.
The evidence regression rejects both ENOSYS and EPERM failures for the new
success checks. `python3 tools/contracts/contracts.py check` validates all
365 syscall contracts and 43 structures; `git diff --check` passes. These
are host checks, not an observation of successful wiring in a live jail.
No module code changed for the permission decision, and no S24 was started.

Build artifact: `/private/tmp/s27-home3-vm-build/module/orbis.ko`, SHA-256
`981a522f79289be0e05f95398a20476a8620789fb4c76f4214fddd31e4f891a7`.
Build/test logs and the exact reconstructed command are in that **build**
directory; it contains no home4 VM output. No protected harness, architecture,
ADR, pins, patches, freebsd-src or beads state was changed in this turn.

### Requested full-draw home4 replay: blocked before launch

The command in `home4-command.json` uses the same base qcow2/provider files,
firmware, 8 CPUs/4 GiB, pad/opgpu modules and graphics backend as home3.
It requests `--opgpu-draws`, frame interval **3000 ms**, wait **1400 s**,
and output `/Volumes/Dane/orbkit-dev/private/s27-home-r4` (label `home4`).
The pad command was reconstructed from all **219** `pad-script.txt` edges,
then parsed with the production pad parser and compared exactly with
home3's `pad-script-plan.json`: every deadline, action, button and state
matches. The final edge is 1301 s, release Cross.

Both direct directory creation and the actual reconstructed harness command
fail with **Operation not permitted** for that output root. The latter exits
at `syscore_explore.py:689`, `os.makedirs(a.out, exist_ok=True)`, before a VM
starts. The available sandbox grants workspace and temporary writes, but not
writes to `/Volumes/Dane/orbkit-dev/private/s27-home-r4`; escalation is disabled.
No `/private/tmp` run-output substitute was used.

**Acceptance report:** whether a repaired home4 reaches **"Your PS4 is Ready"**
and what follows **Start Now** are **not verified**. No home4 VM ran. The
subsequent supervisor decision resolves the native wiring permission
boundary through `allow.mlock`; dispatch/build/host checks alone must not be
presented as home-screen acceptance. The supervisor will perform the next
S24 run; no VM is started for this configuration change.

## home4: restart causes, native faults and corrected IPMI callers

The supervisor's fresh-image full-draw S24 is
`/Volumes/Dane/orbkit-dev/private/s27-home-r4/runs/home4/`, on `cfceb94`.
The supervisor reports no Music Core restart, mount failure or Music Core
SIGSEGV. This section analyzes that existing capture; no new S24 is run.

### The second watchdog interval contains a new ShellUI startup

The five SIGQUIT messages are not five demonstrated successful kills.
`trace.txt:290286,1243517,1821647,2366068,3670249` records syscall **37
ENOSYS** at **88.353, 281.031, 416.460, 546.805 and 862.338 s**. The first
is the already shared baseline startup case. The native faults and actual
process exits establish why later ShellUI generations appear:

| ShellUI PID | Exec (trace ms) | Native fault (trace ms) | Actual exit (trace ms) |
|---|---:|---:|---:|
| 2593 | 28071 | 210080, worker TID 100916, unresolved VideoRecording import | 210153 |
| 9566 | 220837 | 338211, worker TID 101278, same import | 338291 |
| 14535 | 356160 | 470146, worker TID 101528, same import | 470218 |
| 19439 | 486695 | 598736, worker TID 101767, same import | 598805 |

For the minute before the second SIGQUIT (`terminal.txt:6372`), PID 9566's
main TID **100166** is initializing the original runtime again. There are
**371** observed `dynlib_load_prx` path returns between 222774 and 277462 ms.
It reaches InitializeTopMost at **275374 ms**, finishes graphics at
**291741 ms**, finishes InitializeBeforeRendering at **295932 ms**, and
activates the controller page at **314633 ms**. The longest paired observed
main-thread umtx wait across this generation is **433 ms** (291158–291591).
There is no established single 60-second main-thread IPC wait in this interval.
The third/fourth SIGQUIT attempts likewise fall within fresh runtime startup,
before their repeated VideoRecording worker faults. Loader gaps alone do not
identify time spent running, loading, or waiting for graphics.

After these four full startups, nine further NPXS20001 processes (24298
through 32448) fail in early cleanup, at libc's assertion trap described
below. The last exits at **807188 ms**, `trace.txt:3460166`. At the fifth
SIGQUIT attempt (**862338 ms**) none of the observed ShellUI generations
is alive; final `stacks.txt` also contains no ShellUI. That report cannot
describe a contemporaneous sleeping ShellUI main thread. The later
`libSceShellUIUtil` lazy misses belong to **NPXS21006**, not those ShellUI
processes; title identity is joined through each original launch record.

### First causal divergence from eula2 and the remaining authinfo boundary

The **33 observed ordered main-thread IPMI endpoint/kind/method tuples
through 210 s match eula2**, including the first 25 through 110 s. The first
controller/language transitions are also aligned: home4 **114699/131346 ms**,
eula2 **114418/131261 ms**. The bounded recorder has
`absence_claims_supported=false`; these comparisons do not establish
instruction-for-instruction equality or exclude every unrecorded call.

The earlier causal divergence is the intended async repair: home4 submits
DbPreparation `160009` at **37708 ms** and completes it; eula2 submits it
at **37375 ms** but its response is rejected. Share `150007` also completes
and reclaims slots in home4 (seven successful finishes, aggregate), whereas
eula2 rejects the different response method and acknowledgement. home4
therefore finishes DB recovery, unloads the recovery scene/plugin and moves
ShellCore **run level 80 -> 100**, `terminal.txt:3524..3534`. That starts the
original daemons, including AV Capture Manager, NPXS21003, PID **7491**.
This newly reached path exposes missing process identity and two existing
IPMI ABI errors. It does not prove a new method/KID correlation failure or
an overlay-induced main-thread deadlock; neither repair is reverted.

**READ, original ShellCore:** registerDaemon at +`0x338790` obtains the
session's caller PID, invokes the system-process predicate +`0x681360`, and
returns **0x8094000f** if it fails. That predicate reads process authinfo
and tests **bit 62 of the first capability word at +8**. No kernel privilege
is conferred by that Sony userspace check.

**VM and policy:** NPXS21003's method **30031** is submitted at
**162156 ms**, `trace.txt:624472`; its own logs at **162163/162164 ms** say
registerDaemon and AV Capture Manager initialization failed with
**0x8094000f**. It exits normally at **162199 ms**. The immutable authinfo
policy has no NPXS21003 entry, so that binary receives the default title
profile (`caps[0]=0x2000000000000000`), lacking bit 62. Its authinfo calls
succeed, as recorded in the uncapped return aggregates. The gate is in the
original service and its rejection remains intact.

Consequently ShellUI's video initialization waits for the real
`SceBootStatusFlags` **0x1000 / AV_CAPTURE** bit and times out at **205283 ms**,
`trace.txt:919575..919584`. It maps VideoRecording at **205629 ms**, finishes
594 at **206003 ms**, and the initialization thread performs one 595 unload
(uncapped syscall aggregate). Subsequent `SetInfo` reaches the now unresolved
executable import **Fc8qxlKINYQ**, JMPREL ordinal **627**, at **210080 ms**.
Its diagnostic SIGBUS is at our resolver +21, **0x100000015**, with handle
0 and ordinal **0x273**; caller **0x8113d4ade** belongs to
`Sce.Vsh.VideoRecordingWrapper.dll.sprx` (+`0xade`, base `0x8113d4000`).
Original `libSceVideoRecording` really exports the NID at +`0x5c90`.
This is a failed initialization/unload followed by a later import call;
the loaded-file name alone was not evidence of a broken binding transaction.

**Missing at the home4 diagnosis, now sourced by the complete rerun below:**
a measured **11.00 NPXS21003 authinfo profile** was
missing: authid, four capability words, four attribute words and process
type, with its backing binary identity. At that point, no `.authinfo.json`
or console fixture for this title was available. Bit 62 being
required by a caller does not source that profile. No capability is invented,
default profile changed, service reply fabricated, boot bit injected,
import failure suppressed or daemon disabled. Host identity regression cases
then retained title defaults for the unmeasured NPXS21003/21006/21020 paths.
That restriction applied to the pre-measurement implementation. The profile
now has a measured source; live VideoRecording/home acceptance remains open.

### NPXS21020: optional receive form was incorrectly rejected

PID **7622**, and repeat PID **7950**, are **NPXS21020, Voice and Agent**.
Their fault **0x80070e004** belongs to `libSceIpmi.sprx` at base
**0x80070c000**, offset **0x2004**, its explicit fatal `ud2` after raising
exception `0xa002031e`. The decisive failed call is **622 / op 201**,
`trace.txt:671660` at **168481 ms**, returning ENOSYS immediately before
the +2004 trap at **168482 ms**. The previous Opus initialization failure
is handled by the original safe-core fallback; it is not this trap's cause.

**READ I+1d90..1de6, 1df0..1df5, 41b0..421f:** dispatch mode 2 passes a
pointer to an initialized **zero u32** in receive block **+24**. Mode 1
passes NULL. The dispatcher retries EINTR and exits its drain pass on
EAGAIN. The kernel had rejected every non-NULL +24 as an unknown optional
mode, so the original library raised its fatal error. The implementation
now admits the reached zero-word poll form: it delivers actual queued
records and returns EAGAIN when empty. NULL retains the blocking receive.
Bad optional addresses return EFAULT; nonzero words remain unsupported.
Additional writeback/finite-timeout semantics are not claimed or implemented.
Payload/control/result faults retain queued delivery and wake records.

### NPXS21006 and later ShellUI: disconnect output mistaken for a deadline

PID **7541** is **NPXS21006, Remote Play daemon**. Its RIP
**0x8000c5954** belongs to `libSceLibcInternal.sprx` at base **0x800090000**,
offset **0x35954**, the deliberate assertion `int 0x44`; this is not an
allocator or alignment fault. The initiating unsupported network operation
is `netcontrol(-1, 0x20000012, ..., 160)` at **171243 ms**, returning
EOPNOTSUPP (45), followed by its reported main exit code **0x8041012d**.
The fatal cleanup error is **310 EAGAIN** at **171256 ms**,
`trace.txt:694117`, followed by libSceSysCore's `ret==SCE_OK` assertion and
the trap at **171259 ms**. +`0x54a` in `libSceSysCore` matches its caller
frame at **0x80166c54a**. The earlier 310 at 171249 ms also returns EAGAIN.

**READ I+7c0..7f4, 4560..45ba:** Client::disconnect passes an **uninitialized
four-byte output** through the eight-byte 310 argument block, then requires
that output to be zero after transport success. The kernel had read it as
an input microsecond timeout. Zero/short stack contents expired before the
real 201-kind-3/222 handshake; arbitrary stack contents produced arbitrary
budgets. This corrects the previous plan/step57 **assumed timeout** labeling.
310 now waits interruptibly for the actual acknowledgement, never reads the
output word, and copies zero on completion. Busy/interruption/peer death and
session deletion rules remain intact. Output faults do not replay a completed
close, and request/connection credits are reclaimed. The obsolete synthetic
disconnect-expiry regression is deliberately replaced with interruption;
finite connect, flag and message deadlines are unchanged.

The later NPXS20001 startup-cleanup assertions use the same libSceSysCore
disconnect path, so this repair also addresses that distinct restart loop.
The native network request remains an explicit unsupported case; no network
configuration or response is invented to make the daemon exit successfully.

### Validation and exact next-live checks

Host regressions execute production IPMI with checked locks/copies and replay
polling connect, synchronous traffic, different-method DB async responses,
server-KID acknowledgements, empty EAGAIN, a blocking NULL receive, copy-fault
retry, and repeated disconnects with **0/1/a5a5a5a5/ffffffff** output contents.
A failed output copy cannot resurrect a completed disconnect. The three new
IPMI regression methods fail against the committed `cfceb94` implementation
(six failing assertions/subcases) and pass after repair. The extended
IPMI/guest/authinfo host suite passes **97 tests**, including **4,100**
disconnect/reconnect cycles. The authinfo cases add no policy values.

All **66** module sources compile/link with the existing kernel flags;
IPMI also compiles with INVARIANTS/INVARIANT_SUPPORT/WITNESS. CTF
conversion/merge, contract validation and `git diff --check` pass. Artifact:
`/private/tmp/s27-home4-analysis/module/orbis.ko`, SHA-256
`f5dbfde76e5d24b9dcdc56fb944730dd3bb0e04494755fc8abbd32015ef05318`.
Build commands, logs and host-test log are in that private **analysis/build**
directory, not an S24 output substitute. No S24 is started and no commit is made.

For the supervisor's next S24, check the following observable boundaries:

1. **Voice and Agent:** 201 in the reached poll form must drain real work
   and end with EAGAIN, with **no 201 ENOSYS -> libSceIpmi+2004 SIGILL**.
   Record whether its heartbeats now continue; Opus/safe-core or other
   independent failures are not claimed fixed.
2. **Remote Play / ShellUI cleanup:** no **310 EAGAIN** caused by output
   contents and no corresponding `app_ipc_client.cpp:143` assertion /
   libc+35954 SIGBUS. Remote Play may still report its unsupported network
   operation; that initial failure is separate from its cleanup crash.
3. **DB recovery:** retain successful `160009 -> 16000a` and
   `150007 -> 150008`, acknowledgements and reclaimed slots. Music Core and
   mounts should retain home4's already observed improvements.
4. **Home4 boundary before the measured profiles below:** look for NPXS21003 registerDaemon
   **0x8094000f**, missing AV_CAPTURE, VideoRecording unload and the later
   **Fc8qxlKINYQ** lazy miss. These remained with home4's unmeasured daemon
   profile; the subsequent measured profile addition below targets this
   boundary. Fewer watchdogs alone do not establish a home-screen fix.
5. Record **"Your PS4 is Ready"** and the result of **Start Now** explicitly,
   alongside actual ShellUI process exits, not only watchdog text. Both
   remain unverified by this worker and are not promised by these two fixes.

Additional READ 11.00 source identities (no binary bytes or disassembly kept
in the repository):

| File under firmware root | SHA-256 |
|---|---|
| `system/vsh/app/NPXS21003/eboot.bin` | `cd792ecc5e74faf347d07e015d3da09384eb7d96fc2b75e2c432f84093af44df` |
| `system/vsh/app/NPXS21006/eboot.bin` | `789513bba1c271b31eda0f84c582270670d0d9bef09b48b40319abed36caa807` |
| `system/vsh/app/NPXS21020/eboot.bin` | `a6cb93a1fea43d02e4b23bc357c3280301f242365dca2876d4b88192b829f4a9` |
| `system/common/lib/libSceVideoRecording.sprx` | `6e5dafcc8a7ca577c857e63fa797a6362b3d3bd2041b4750444bc693249c7eb6` |
| `system/common/lib/libSceSysCore.sprx` | `9dda941b6da2cf00744dd3377c831080ab37d14cfa53735f7ac0a25144aa4ed1` |
| `system/common/lib/libSceLibcInternal.sprx` | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |

## Measured first-boot daemon authinfo, complete retail rerun

The supervisor supplied the complete read-only retail PS4 **11.00** rerun
on **2026-10-30**, committed as **74a8c15**:
`tests/experiments/s27_authinfo_daemons.{c,expected}`. The first capture
(`27e973c`) lost klog lines and is not used to derive any profile. All new
values were re-derived from the replacement fixture, SHA-256
`ffed1d3e09218c9d0eae95a388b64e06107bb77586042d160d84322ba3329078`.
In particular, Voice and Agent's successful 587 header and authid word are
now present; there is no inferred or borrowed identity for that process.

**MEASURED:** each admitted row cites its own complete **587** record
(17 words / 0x88 bytes), successful **610 rc 2 failed 0**, and successful
**appinfo rc 0 failed 0 len 72** plus all nine words. Authid, four capability
words, four attribute words and **ptype=2** are measured. Opaque authinfo
tail words at +0x48..+0x80 are validated for completeness but excluded from
policy, as with existing service profiles. Kernel-process 610 errors with
carry set do not count as a measured process type.

The title mapping comes from appinfo **+0x10..+0x18**, decoding the first
nine little-endian bytes and their following NUL, not from comm. The actual
image paths are joined to home4's original `processParam ... fullPath`
records (`terminal.txt:3549..3879`):

| Console comm / PID | Appinfo title | Image below `/system/vsh/app/` |
|---|---|---|
| SceGameLiveStreamin / 45 | NPXS21000 | `NPXS21000/eboot.bin` |
| ScePartyDaemon / 46 | NPXS21002 | `NPXS21002/eboot.bin` |
| webrtc_daemon.self / 51 | NPXS21002 | `NPXS21002/webrtc_daemon.self` |
| SceAvCapture / 44 | NPXS21003 | `NPXS21003/eboot.bin` |
| SceVideoCoreServer / 47 | NPXS21004 | `NPXS21004/eboot.bin` |
| SceRemotePlay / 48 | NPXS21006 | `NPXS21006/eboot.bin` |
| SceMusicCoreServer / 53 | NPXS21007 | `NPXS21007/eboot.bin` |
| SceCloudClientDaemo / 49 | NPXS21010 | `NPXS21010/eboot.bin` |
| SceSpZeroConf / 50 | NPXS21016 | `NPXS21016/eboot.bin` |
| SceSocialScreenMgr / 52 | NPXS21019 | `NPXS21019/eboot.bin` |
| SceVoiceAndAgent / 54 | NPXS21020 | `NPXS21020/eboot.bin` |

These **11** additions bring the generated policy to **21** exact paths.
ShellUI's existing measured entry remains intact. Other processes in the
rerun, including the NPXS20001 web helpers not launched in home4, do not
receive new profiles in this change. No uncaptured title or image inherits
a profile from its NPXS prefix, parent, comm or title directory.

Party and Cloud retain their measured **authid 0x3801000000000013**, first
two capability words **0xffffffffffffffff**, and last two capability words
zero. WebRTC and ZeroConf retain their distinct authids
**0x3800000010000010 / 0x380000001000000e** and first capability word
**0x1000007000000000**. WebRTC's attrs[1] is zero, unlike ZeroConf's
**0x8000000000000000**; neither is normalized to the ordinary daemon row.

**ASSUMED, unchanged preload choice:** the new rows explicitly retain
**proc_type_flags=0x0**, their VM value before this profile addition and
the same unmeasured-zero choice as ShellUI. This probe does not call 612.
The **0x20** system-preload choice in
[t2-proc-type-flags.md](t2-proc-type-flags.md) comes from the SysCore VM
experiment; it is not a console measurement for these daemon application
images. Existing SysCore/root-service 0x20 choices are unchanged. Applying
process profiles to 607 file queries and choosing `libkernel_sys.sprx` for
listed images retain the existing explicit compatibility assumptions.
Sony identity words confer no FreeBSD privilege.

`runtime/policies/authinfo.toml` remains the only value source;
`contracts.py gen` generates `sce_authinfo_policy.h`. New fixture validation
requires same-process/PID 587, 610 and appinfo anchors, all appinfo words and
an exact title-ID/path match. It rejects wrong titles, missing/duplicate
words, failed calls, borrowed PIDs and unsupported extra image names.
Production exec/587/610/612 host tests compare every admitted profile with
the replacement fixture, preserve Party/Cloud/helper differences and check
that unknown neighboring images reset to the title default.

**Validation:** the focused authinfo/generator/startup suite passes all
**59 tests**. The expanded contract/authinfo/startup/dynlib-path suite runs
**155 tests: 154 pass, one existing optional fixture test is skipped** because
`M2_FIXTURE_DIR` is not configured. Contract validation checks **21 binary
profiles / 22 fixture-backed rows** (including the default), 365 syscalls
and 43 structures; generated-header consistency and `git diff --check` pass.
All **66** module sources compile/link, with CTF conversion/merge passing.
Artifact: `/private/tmp/s27-daemon-authinfo-build/module/orbis.ko`, SHA-256
`2e9762c3846265fafd9da13317b84ad2bd4da4c93a6eb93612a0e2112f1bc2ea`.
Build commands/logs are in that private build directory; the host validation
log is `/private/tmp/s27-daemon-authinfo-validation.log`.

**Next live run:** NPXS21003 now has measured caps[0]
**0x40001c0000000000**, including bit 62. Check that its original
registerDaemon **30031** no longer fails **0x8094000f**, that the daemon stays
alive and sets the real **AV_CAPTURE / 0x1000** boot flag, and that ShellUI
does not time out waiting for it or unload VideoRecording before calling
SetInfo. Check absence of the **Fc8qxlKINYQ** lazy miss and ensuing ShellUI
restart, alongside the already repaired 201/310 paths. Party/Cloud and the
other newly profiled daemons may proceed further and expose additional
unsupported operations; their success is not fabricated. Record actual
arrival at **"Your PS4 is Ready"** and what follows **Start Now**. These live
results remain pending; no S24 or commit is performed by this worker.

## home5: AV Capture main allocation and incomplete log export

**VM evidence, 2026-10-30:**
`/Volumes/Dane/orbkit-dev/private/s27-home-r5/runs/home5`, module supplied
by the supervisor from `obj/s27home5/orbis.ko`, home4 image, WAIT=1400 and
the same 219-step pad script. The measured daemon profiles remove the
previous registerDaemon **0x8094000f** rejection. Music Core and mount
repairs remain effective. Home acceptance is still not reached.

### AV Capture exits on a handled initialization error

Join the original launch records, rather than the generic `eboot.bin`
comm: `terminal.txt:3563..3571` assigns **NPXS21003**, image
`/system/vsh/app/NPXS21003/eboot.bin`, appId **0x60000302**, PID
**7495 / 0x1d47**. `deci.txt:49` is its own initialization failure,
**0x80020019 / ENOTTY (25)**. It repeats at lines **210427/441091**;
line **696743** is a later, different initialization error **0x809a00ff**.
`terminal.txt:3673..3677` and `results.log:7381..7385` contain its actual
NOTE_EXIT and process deletion; `terminal.txt:4093..4100` handles app exit
and unblocks NPXS21003 installation. This is an exited process, not a
daemon still waiting to publish the flag.

**READ, original 11.00 executable:** main at **+0x80** calls initialization
at **+0x31a0**. A negative result branches to **+0x15f..0x16f**, logs that
error and returns **1**; startup then calls libc `exit` at **+0x1c1**.
The successful initialization path reaches **+0xb20**, starts its real
AvCaptureIpc server and only then, at **+0xbf4..0xc16**, opens
`SceBootStatusFlags` and sets **0x1000**. Thus this logged error selects
the explicit failure/exit branch before publication. The live raw wait
status and exit syscall were not exported, so status 1 is derived from
the original control flow, not claimed as a captured syscall return.

There is a definite missing operation on this mandatory path:
**+0x79b0 -> +0x5c70** allocates **0x1800000 (24 MiB)** of main direct
memory, alignment **0x4000**, type **0**, at **+0x5cf7**. It propagates any
negative result immediately. Only after success does it protect the first
**0x4000** bytes with **0x11**, then map the allocation read/write and name
it. The 11.00 `libkernel_sys.sprx` wrapper
`sceKernelAllocateMainDirectMemory`, **+0x18200..0x182a2**, issues syscall
**54**, ioctl **0xc0288011**, on the main direct-memory fd. Its **40-byte**
record has zero u64s at **+0/+8**, length/alignment at **+16/+24**, type
u32 at **+32**, padding at **+36**; success returns the token from **+0**.
The former dmem switch implements **0xc0288001**, but not **0xc0288011**,
and therefore deterministically returns **ENOTTY**. The new startup replay
against the committed handler fails at exactly that call with errno 25.
This is a reproduced implementation defect matching the daemon's logged
error. Identifying the actual *last live syscall* still requires an
exported trace; this run cannot exclude an earlier error with the same
code or prove that the repair completes all later initialization.

The repair admits **ALLOCATE_MAIN** through the same private ioctl
delivery envelope and allocator as ordinary direct allocation. It keeps
the actual command for fd/capability/device dispatch. It checks the
wrapper's zero bounds and uses the existing image domain's capacity for
placement, without increasing it or creating a separate budget. Ordinary
allocations, main allocations and blockpool backing compete for that
same space. Token ownership, type/alignment validation, aspace locking,
single result delivery, partial-copy rollback and exit/release lifetime
remain the existing implementation. Output +8 remains zero.

**ASSUMED policy, not a new retail measurement:** main allocation uses
the existing domain's gap-placement/accounting policy over its current
capacity; malformed nonzero bounds return EINVAL. The wrapper sources
the request shape, not every retail placement/error rule. No boot flag,
encoder result or service response is supplied by the kernel to bypass
the daemon's real initialization. Later encoder/device/user-service
boundaries remain possible.

Original userspace SHA-256 identities (only descriptions and hashes are
stored in the repository):

| 11.00 image | SHA-256 |
| --- | --- |
| `system/vsh/app/NPXS21003/eboot.bin` | `cd792ecc5e74faf347d07e015d3da09384eb7d96fc2b75e2c432f84093af44df` |
| `system/common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| `system/common/lib/libSceAvSetting.sprx` | `97be2b6d5e4c95edb4d4b6e560866e4558970370297d3a5196037866309e8a38` |

### Guest-exit timeout is in live log export, before teardown

`results.log` ends inside **deci**, which starts at line **26944**.
Earlier sections `final`, `stacks`, `pad-script`, `stdout` and `terminal`
are present. There is **no klog, cores, files, teardown, compressed trace,
trace stderr or end section**. The generated guest script in
`home5/iso/guest.sh` stops/waits for DTrace at line **672**, then at
**697..698** prints the deci marker and cats
`/var/log/orbis-sony-deci.log`. Bounded teardown does not begin until
**728**, and compressed trace export follows at **756**. The host's
guest-exit deadline is **WAIT + 900 = 2300 s**; status reports **2320.8 s**
including preceding setup. Therefore this timeout occurred while streaming
logs, before any teardown attempt. It is not evidence of a newly stuck
process in the teardown loop.

The exported deci fragment already contains **132,486,589 bytes** and
**3,150,041 lines**, of which **3,144,579** are AvSetting errors. home4's
complete deci was only **35,750 bytes**. The captured flood is real and
must not be hidden: original AvSetting callback receive at
**+0x5f67..0x601e** logs source line **209** when receive fails with
**0x80020039 / ENOTCONN**. Its callback-mask update at **+0x64d0..0x658c**
logs source line **631** for the same error. Both occur before the first
AV Capture error. VCS also reports **1759** `getAppIdAndPid` failures,
each paired with an `onNewClient` error; these are separate from the
dominant AvSetting flood.

The guest cats a file while Sony producers and its log drain remain live;
growth and serial transfer can prevent this export from finishing within
the remaining deadline. A large finite backlog alone is sufficient to
explain the observed export failure; the partial capture cannot prove
whether `cat` would eventually catch EOF. The evidence establishes the
export stage and much larger log volume, **not which branch change caused
the first AvSetting disconnect**. The long observation plus this flood
exposes the export-order flaw. No kernel hang, new teardown deadlock or
harmlessness of all earlier changes is inferred from the timeout.

The live syscall trace, kevents and core reports are consequently
**unavailable**, not empty successful observations.
`pad-ipmi-summary.json` has empty operation dictionaries,
`aggregation_tail_complete=false`, `missing_config=1`, `missing_end=1`
and `absence_claims_supported=false`. It cannot establish last calls or
absence of errors. The observation disk uses snapshot mode (PERSIST=0),
so its prepared `boot.qcow2` does not retain the lost guest trace.

**Harness amendment for the supervisor:** export the stopped DTrace data
before the potentially large console/deci sections; preserve those logs
as complete compressed snapshots with original byte counts and checksums.
After final stacks/core observations, stop producers/drains using the
existing jail-scoped lifecycle sequence, or snapshot an exact recorded
byte extent before compression, rather than reading a growing file to
EOF. Decode the complete log archives into the existing host artifacts.
Retain native errors and the full log contents; neither line suppression,
truncation nor merely extending the timeout fixes this mechanism.
`syscore_explore.py`, `syscore_guest.sh` and `pad_trace.py` remain untouched
under the earlier supervisor restriction.

### Validation and next-live checks

**260 host tests pass**, covering dmem/lifecycle, mmap, codec boot, IPMI,
authinfo and contract checks. The new startup replay fails against HEAD's
production dmem handler with **ENOTTY**, and passes with this repair. It
repeats allocation/protect/map/unmap/release, mixes main/ranged allocations
at unchanged capacity, and exercises total/partial result faults,
sign-extended commands, malformed input, fd failures, other-device INOUT
delivery and native-personality denial. The raw dmem guest gate now also
contains the 24 MiB startup sequence and checks released capacity; its
updated freestanding image compiles/links but was not run.
`contracts.py check` passes (365 syscalls, 43 structures), with a ninth
dmem ioctl entry and its userspace source anchor. All **66** module C
sources compile/link and CTF conversion/merge passes. Build outputs and
test log are under `/private/tmp/s27-home5-build/`; module
`module/orbis.ko` SHA-256:
`e6448e8c2cc60c658c1c3cca2d175cdd7a0d5c21d0532f373c0f7651c08ba5df`.
No S24 or commit was performed.

For the next supervisor run, preserve the trace before bulk log export.
Join NPXS21003's actual PID from its launch record and check **54 / ioctl
0xc0288011 succeeds**, followed by **0xc018800f** with length **0x4000**
and protection **0x11**, then its 24 MiB mapping. Check whether its own
initialization succeeds and it publishes **SceBootStatusFlags 0x1000**;
if it exits again, capture the first failed call, full return/error and
proc exit status rather than inferring from UnblockAllAppInstall. If it
survives, confirm ShellUI's AV_CAPTURE wait succeeds, VideoRecording
remains loaded and no ensuing Fc8qxlKINYQ miss occurs. Separately trace
the first AvSetting connection loss/ENOTCONN and the later **0x809a00ff**
path. Record actual arrival at **"Your PS4 is Ready"** and the screen
following **Start Now**; host/build success does not establish either.

Proposed chapter 07 addition, for the supervisor only:

> Original 11.00 AV Capture uses `sceKernelAllocateMainDirectMemory`,
> dmem ioctl `0xc0288011`, before publishing its AV_CAPTURE boot flag.
> The 40-byte zero-bound request now uses the existing bounded image
> direct-memory allocator and transactional result delivery. Main and
> ranged allocations share capacity, ownership and reclamation. Placement
> and malformed-input errno remain explicit compatibility policies; no
> boot flag or encoder completion is fabricated. Live AV Capture/home
> acceptance remains subject to the next S24 trace.

## Blocker 2: approved in-memory RegMgr overlay

**Owner decision 2026-10-30:** implement bounded typed current values in
memory, shared within one Sony jail-tree storage instance. Persistence
across boots belongs to `op-hdt.9`. This supersedes the earlier proposal to
begin with a persistent native overlay; no backing path, format, file I/O,
flush guarantee or registry daemon is implemented here.

**VM evidence:** eula2 `trace.txt:3359732` onward records the six playback
SetInt failures at 877265–877266 ms. `trace.txt:3359853` records failed
`SYSTEM_initialize` at 877288 ms. The earlier UserService
`30006/30008/30009` domain errors remain separate from successful IPMI
transport. Original UserService retains responsibility for users and login.

The write allowlist in [sce_regmgr.h](../../kernel/sys/compat/sce/sce_regmgr.h)
contains exactly the reached settings below. Every entry's type, size,
initial value and baseline current value still come from the existing
firmware-pinned policy, not a second default table. All seven are measured
four-byte integers in `runtime/policies/regmgr.toml`.

| ID | Policy name |
|---|---|
| `0x02040000` | `SYSTEM_initialize` |
| `0x23010000` | `BDDVD_bd_menu_lang` |
| `0x23020000` | `BDDVD_bd_sound_lang` |
| `0x23030000` | `BDDVD_bd_cap_lang` |
| `0x230a0000` | `BDDVD_dvd_menu_lang` |
| `0x230b0000` | `BDDVD_dvd_sound_lang` |
| `0x230c0000` | `BDDVD_dvd_cap_lang` |

**READ setter layout:** `libSceRegMgr.sprx@11.00#0x210..0x248` implements
SetInt as syscall 532/op 1, key ID, a four-byte result pointer, an address
of the input integer and length 4. Its input is a value snapshot, not a
retained userspace pointer. Module SHA-256:
`ef1b035c17eb031df91f96d4b84ccf95ac8bb8acde6b44d96885e2fcc3f6d298`.
The immutable read/InitVal and NonSys packet evidence remains in
[t2-regmgr.md](t2-regmgr.md).

### Missing user-template fact

Metadata-only enumeration with `tests/experiments/host/regmgr_keys.py
--indexed --family USER_01_16` establishes that
`0x07800100 + (slot << 16)`, slots 0–15, is `USER_01_16_user_id`, type
integer, size 4. The metadata module SHA-256 remains
`36a4528fdec0649a7be20d6c96187fc31296b716e58f52b75c1e29bb49654e0e`.
C+`0x5e61f5..0x5e621a` constructs this ID from the original service's
slot, reads it and returns on failure. This is not indexed by host UID,
caller PID or current login. No console value survey was performed.

**Exactly what is missing:** a sourced fresh/unallocated user-slot
initial/default value for `USER_01_16_user_id`, including whether such an
entry exists before UserService creates it. Its schema alone establishes
neither zero nor -1 as that value, nor an InitVal missing-value marker.
The immutable policy deliberately has no personal user template. Therefore
ordinary reads, InitVal reads and writes for every slot in this family
continue to return `SCE_REGMGR_PRM_REGID` (`0x800d0203`). No template entry,
user ID, user, login or successful UserService reply is fabricated.

### State, copies and provisional behavior

[sce_regmgr.c](../../kernel/sys/compat/sce/sce_regmgr.c) stores seven
presence flags and seven uint32 current values in one jail OSD object.
The domain is the top-level prison beneath prison0: services and nested
Sony sandboxes share it, other top-level jails and prison0 are isolated.
The syscall credential pins the ancestor chain; syscall references protect
an admitted domain across unlocked copies. A losing first-allocation race
frees its unused domain/reservation. OSD destruction releases the owner;
the final reference destroys the mutex and allocation. Exec and process
exit do not reset jail state. Destroying/recreating the jail tree or
unloading the module loses the overlay. This is strictly volatile state.

Ordinary getters prefer a present overlay value, otherwise the policy's
current baseline. All InitVal getters continue to use immutable policy
bytes, including existing measured markers. Unchanged keys and NonSys
reads retain their previous behavior. Repeated writes replace fixed slots;
caller IDs, lengths and values cannot grow an allocation or add a key.

Op 1 requires a known integer key, an allowlisted ID, policy size 4 and
setter length exactly 4. A NULL input returns PARAM, an unknown ID returns
PRM_REGID, a known non-integer returns PRM_TYPE, an unapproved integer
returns NOTSUPPORTED, and an invalid allowed-key length returns PRM_SIZE.
Input faults use COPYIN; getter output faults use COPYOUT. A bad result
pointer remains native EFAULT. Op 3/5 and the other mutation/lifecycle
operations retain their explicit unsupported behavior. No token-to-ID
write alias, reset, access-class enum or value-range rule is invented.

**ASSUMED, not retail setter measurements:** exact setter-length rejection,
the error ordering and this narrow write admission policy. Getter length
0/3/8 behavior is measured and remains intact; it is not extended to writes.
The kernel snapshots input before result publication, copies result status
outside the mutex and publishes the snapshot under the mutex only after
that copy succeeds. Thus input/result faults do not change current state,
even if result and value alias. Concurrent setters linearize at publication;
a getter copies a complete locked snapshot. No user copy or allocation
runs under a registry/prison mutex, and no user pointer is retained.

### Registry validation and current artifact

`PYTHONPATH=tests/orbis python3 -m unittest tests.orbis.test_sce_regmgr
tests.orbis.test_title tests.orbis.test_service_syscalls
tools.contracts.test_regmgr -v`: **40 tests pass**. Six new production-handler
tests cover all seven entries and 256 replacements, immutable initials,
integer type/size rejection, absent user slots, exact copy bounds and
canaries, input/result faults, aliasing, concurrent first publication and
whole-value visibility, nested-jail sharing, other-tree/prison0 isolation,
storage recreation and domain teardown during a gated setter copyout.
Checked doubles assert that allocation, free and user copies occur outside
mutexes and all domain/reservation allocations return after teardown.

The gate was deliberately updated: its label is now **"T3 registry:
original libSceRegMgr matches immutable initials and volatile currents"**.
The raw syscall and original-library fixtures snapshot pre-test currents
for the seven mutable keys, compare all immutable initial values and every
other baseline current, then write/read/check initials/restore all seven
entries. Missing user slots and unapproved writes must still fail. The
library summary must report `overlay 7` as well as every policy read and
all eight edge checks; the parser rejects the former read-only summary,
missing overlay checks, incomplete policy reads and duplicate summaries.
These VM-only fixtures remain outside console-probe discovery.

All **66 module C sources** compile and link. RegMgr additionally compiles
with INVARIANTS/INVARIANT_SUPPORT/WITNESS. CTF conversion/merge passes.
The modified raw Orbis guest image links; the original-library fixture
compiles with the pinned cross toolchain. Neither fixture nor a new S24
run was executed by this worker. Contracts check and `git diff --check`
pass. The three active supervisor harness files (`syscore_explore.py`,
`syscore_guest.sh`, `pad_trace.py`) are unchanged.

Current module: `/private/tmp/s27-regmgr/module/orbis.ko`.
SHA-256: `6df49351348b40492ea8e0a2669c71b43f34183fffdf25c6b67f8a6217f44b39`.
Reproduction and validation records: `/private/tmp/s27-regmgr/`
(`build_module.py`, `module/compile.json`, `module/ctf.json`,
`module-build.log`, `tests.log`, `contracts.log`, `guest/`).
This is a module/fixture compile check plus host tests, not a full VM gate.
The supervisor still needs the updated guest/title artifacts to exercise
the new gate and an S24 replay to establish the next first-boot boundary.

## Proposed chapter 08 amendment text

For the supervisor to apply to `08-services-ipc.md`; this worker does not
edit architecture chapters:

> **Amendment 2026-10-30 (op-hdt.8, `docs/research/s27-home.md`):** async
> IPMI response methods may differ from request methods. The original
> ShellUI recovery caller sends `0x150007` and retrieves `0x150008`;
> DbPreparation uses `0x160009` and `0x16000a` (READ, 11.00 userspace).
> Responses correlate by caller-owned connection and context and commit a
> separate response method for retrieval. Dispatcher acknowledgement stays
> tied to the original request method. Async receive controls carry the
> server KID forwarded by libSceIpmi to `444`; the payload retains the
> session object. Copy faults retain retryable state, and both successful
> result consumption and acknowledgement are required before reclamation.
> S24 eula2 had rejected responses and acknowledgements, then exhausted its
> slots during DB recovery; the repair has host regression and module-build
> coverage, with live recovery/home acceptance still pending. The owner's
> later decision admits only an in-memory RegMgr overlay for seven reached
> integer settings; persistence is separate work (`op-hdt.9`) and the
> compiled initial-value policy remains immutable.
>
> **Startup correction:** flag wait output is optional. Original ShellUI
> calls through libSceSystemService await async `0x30025/0x30027` with
> NULL output and mode `0x21` before retrieving `0x30026/0x30028` (zero
> output descriptors). Other ShellUI callers also omit output in mode
> `0x11`. Successful responses made an unconditional NULL snapshot copy
> reachable; it returned EFAULT and
> skipped consumption. NULL now omits that copy, while non-NULL faults and
> timeout/result copy faults retain the existing consumed-bit rollback.
> Response correlation, receive identities and reclamation remain intact.
> A no-draw replay passes AvContentDb but still faults in the original
> MusicCore OnAppKillEnd callback; startup/home acceptance remains open.

## Proposed chapter 07 amendment text

For the supervisor to apply to `07-files-devices.md`; no architecture
chapter or ADR was edited:

> **Amendment 2026-10-30 (op-hdt.8, owner decision,
> `docs/research/s27-home.md`):** RegMgr syscall 532 now has a bounded,
> in-memory current-value overlay for `SYSTEM_initialize` and the six
> reached BD/DVD playback-language integers. IDs are explicitly admitted;
> type, size, immutable initial values and current baselines come from the
> existing firmware-pinned policy. Ordinary reads prefer current overrides;
> InitVal reads always use the immutable table. One jail OSD domain belongs
> to a top-level Sony jail tree and is shared by its child sandboxes;
> separate jail trees remain isolated. Successful setters retain values only
> for that instance's lifetime: no file I/O, cross-boot persistence or
> durability is provided (`op-hdt.9`). Copies occur outside mutexes, input
> and result faults preserve prior state, and fixed slots bound storage.
> Unknown IDs, unapproved writes and absent user-template defaults remain
> errors. `USER_01_16_user_id` has a sourced slot-indexed four-byte integer
> schema but no sourced fresh-user default or pre-creation entry-existence
> rule; all its slots remain unsupported. Original UserService owns user
> creation and login. Setter errors/admission and commit ordering are
> provisional compatibility policies. Host, module-build and updated gate
> fixture coverage do not establish live home-screen acceptance.

### Additional proposed chapter 07 amendment (home3 VM calls)

> **Amendment proposal 2026-10-30 (`docs/research/s27-home.md`):** original
> Music Core startup maps 32 KiB and requires syscall 203/`mlock` before
> creating its libc mspace. The former ENOSYS took its cleanup branch and
> left a NULL mspace, causing a libc allocator fault and a later ShellUI
> kill-event callback fault. Syscall 75/`madvise` with advice 5 is used by
> that cleanup. Firmware-pinned 75/203/204 now delegate to FreeBSD's native
> madvise/mlock/munlock with native errors, accounting and lifetime rules.
> The supervisor's 2026-10-30 permission decision enables `allow.mlock` in
> the Sony jail for this measured startup requirement. FreeBSD's existing
> per-process RLIMIT_MEMLOCK and global vm.max_user_wired bound wiring;
> no new budget mechanism or limit increase is introduced (ADR-010).
> The guest gate requires a successful 32 KiB lock/unlock/relock/unmap
> sequence. Whole-process gates use invalid-flags EINVAL and an empty
> munlockall without wiring the entire process. Native errors and accounting
> remain intact; live Music Core and home-screen acceptance await S24.

## Tracking handoff

`bd prime`, `bd show op-hdt.8` and `bd update op-hdt.8 --claim` could not
open the shared Dolt database (`openat LOCK: operation not permitted`);
the workspace gate lock was also outside sandbox write access. No tracking
state changed. An attempted `bd create` for the remaining native MusicCore
fault also failed at the same gate/database locks; no follow-up bead was
created. The supervisor should append validation and replay results
to `op-hdt.8`, retaining it open until the actual home-screen acceptance.
