# S27 — user4: the exact AutoMounter overwrite and the remaining retail boundary

2026-10-30 · `s27/user`, base `f79a751d` · `op-hdt.10` follow-up.

**MEASURED (VM) / READ:** our **first, 64-byte payload copy** writes across
the saved canary and three saved registers. The two 8-byte copies are
ordinary descriptor actual-length writebacks in a lower frame. Neither
they nor the four-byte count/status writes overlap the canary.

**OPEN:** a differing retail transport rule is **not established** by this
capture or by userspace READ. Both capacity and actual are 64, descriptor
order agrees with the original client/server, and the original library
passes those descriptors through unchanged. Production transport remains
unchanged. The new executable frame reproduction verifies this diagnosis;
the prepared owned-endpoint comparison probe addresses the missing retail
64-byte/partial-actual measurement. No kernel inspection, original binary
patch, console run, worker S24 or commit is part of this change.

Labels below are **MEASURED (VM/HOST)**, **READ**, **ASSUMED**, and **OPEN**.
Original userspace was inspected privately; no original bytes, code or
disassembly are included. Module identities I (native ShellUI), C
(ShellCore), L (libSceIpmi), and libkernel_sys retain the pinned 11.00
identities in [user2](s27-user2.md) and [s27-user.md](s27-user.md).

## Captured exchange

**MEASURED (VM):** supervisor capture
`/Volumes/Dane/orbkit-dev/private/s27-user-r4/runs/user4/observer.txt`:
client **PID 2557**, main **100215**, worker **100920**, server **PID 2267**,
client KID **0x76**, request sequence **38275**, endpoint SceAutoMounterIpc.
At relative 102257 ms the request is enqueued and successfully delivered:
method **0x30022**, one 16-byte input, requested list size **16**, flags
**4**, output capacities **64/4**. The original server replies with
method result zero, actual lengths **64/4**, device count zero. All six
copyouts succeed; invoke returns errno zero. Four milliseconds later,
relative **102266 ms**, this same worker traps at libkernel_sys+0xfa14,
with caller I+0x57a2f5. Process exit reason 2 follows at 102411 ms.
The observer completes with its END marker and worker status zero.

## Frame arithmetic and every write

**READ:** I+0x57a230..0x57a2ef (`checkExternalHdd`) saves three registers,
reserves 0x38 bytes, stores its guard at **RBP-0x20**, and passes the list
at **RBP-0x40**, count at **RBP-0x44**. It checks the guard before restoring
the saved registers. The measured list address therefore determines
**RBP = 0x7ffff8d47440** and the following layout:

| Address, inclusive | READ role | Effect of the measured list copy |
| --- | --- | --- |
| `0x7ffff8d473fc..3ff` | count local, RBP-0x44 | separate four-byte count write |
| `0x7ffff8d47400..41f` | list start through byte 31 | first 32 bytes of output 0 |
| `0x7ffff8d47420..427` | saved stack canary, RBP-0x20 | **output 0 bytes 32..39 overwrite it** |
| `0x7ffff8d47428..42f` | saved RBX | output 0 bytes 40..47 overwrite it |
| `0x7ffff8d47430..437` | saved R14 | output 0 bytes 48..55 overwrite it |
| `0x7ffff8d47438..43f` | saved R15 | output 0 bytes 56..63 overwrite it |
| `0x7ffff8d47440..447` | caller's saved RBP | outside the 64-byte copy |
| `0x7ffff8d47448..44f` | return address | outside the 64-byte copy |

**READ / MEASURED (VM):** fault RSP **0x7ffff8d473e0** is consistent with
this frame: the wrapper's call stack is at RBP-0x50, the call to
`__stack_chk_fail` pushes eight bytes, and that helper pushes RBP before
the deliberate trap. No assumptions about a changed return address are
needed; the canary check is the observed fatal boundary.

**READ:** the marshaller I+0x579930..0x5799ba has RBP **0x7ffff8d473c0**,
derived from its method-result local at RBP-0x54 and descriptor start at
RBP-0x50. Each output descriptor is **24 bytes**:

| Address | Descriptor 0 | Address | Descriptor 1 |
| --- | --- | --- | --- |
| `0x7ffff8d47370` | data pointer = `0x7ffff8d47400` | `0x7ffff8d47388` | data pointer = `0x7ffff8d473fc` |
| `0x7ffff8d47378` | capacity = 64 | `0x7ffff8d47390` | capacity = 4 |
| `0x7ffff8d47380` | returned actual length | `0x7ffff8d47398` | returned actual length |

**READ:** those last fields are inline u64 output lengths, not pointers to
another length or to another payload. Their initial contents are not used
by this client and are not initialized by this marshaller. The following
input descriptor is at **0x7ffff8d473a0**, pointing to its own 16-byte input
at **0x7ffff8d47358**. The marshaller's own canary is **0x7ffff8d473b0**.
The two u64 writebacks overlap none of these other objects.

**MEASURED (VM) / READ:** all six copyouts, in the captured order:

| Destination | Bytes | Source/meaning | Overlaps checked canary? |
| --- | ---: | --- | --- |
| `0x7ffff8d47400` | 64 | descriptor 0 reply payload | **yes**, at destination+32 |
| `0x7ffff8d47380` | 8 | descriptor 0 actual = 64 | no |
| `0x7ffff8d473fc` | 4 | descriptor 1 payload: device count = 0 | no |
| `0x7ffff8d47398` | 8 | descriptor 1 actual = 4 | no |
| `0x7ffff8d4736c` | 4 | signed method result = 0 | no |
| `0x7ffff8d4727c` | 4 | raw syscall operation-result word = 0 | no |

**READ:** the last word belongs to L+0x46c0's local result at RBP-0x34;
its derived RBP is **0x7ffff8d472b0**. Thus the write is below that helper's
own guard at **0x7ffff8d47280** as well. Reordering these six same writes
cannot restore the outer guard: only the first write reaches it.

## What the original library and server actually promise

**READ:** I+0x575270 moves the caller's flags argument and inserts list
size **16**. I+0x579930 multiplies that size by four for capacity **64**,
and constructs the second count descriptor with capacity **4**. There is
no 32-byte capacity, hidden third output, or alternate descriptor order
in that call. L+0xb30..0xb9d passes the descriptor pointer to L+0x46c0;
the raw wrapper forwards it unchanged in the 48-byte op-0x320 block.
The two returned actual fields are not used to copy or repair the caller's
list afterward. The caller only uses count and the first list element,
then checks its saved canary.

**READ:** C+0xd41ae0 requires the requested size to equal 16. Its handler
C+0xd42e60..0xd42eba saves that requested size, invokes the enumeration,
then sets descriptor 0 actual to **4 * requested size** and descriptor 1
actual to four. The common-dispatch path C+0xd4343c..0xd43482 does the
same. These assignments do not depend on the returned device count.
L+0x3a60..0x3a7a forwards the same array to L+0x4790; the 24-byte raw
op-0x232 wrapper passes method result, count, buffer pointer and mode
without clamping lengths or discarding output 0.

**READ:** L+0x25e0..0x2789 constructs output buffers from the received
capacities and zero-fills their reserved space for the signed kind 0x8041.
The VM's zero device count therefore does not establish a zero transfer
length. The actual contents of the device-list output were intentionally
not captured; no list identifiers or other payload bytes were added here.

**MEASURED (VM):** unlike the earlier runs, both the requested size/flags
and actual reply descriptors are present. They agree with this READ.
Our transport did not change 4 into 16, reorder the descriptors, substitute
a capacity for a different actual, or manufacture the 64/4 server reply.

**OPEN:** whether retail would perform the same 64-byte payload write at
this boundary. It cannot be deduced just from userspace passing length 64
to a syscall whose large-output copy semantics have not been measured.
Since **capacity == actual == 64**, selecting either as the length gives
the same result in user4. Neither that choice nor output order explains a
different extent. The 8-byte writes have the expected descriptor-field
addresses and widths. No evidence establishes a rule that derives four
times the later count value instead, or a generic 32-byte clamp.

**MEASURED (retail, prior fixtures):** the complete `s22_ipmi_all.app.expected`
two-descriptor cases establish full supplied output copies at lengths
0/1/15/16/17 per descriptor, plus returned u64 actual fields. C7e establishes
a 16-byte changed reply with negative method result -37. They do **not**
measure a 64-byte descriptor or select between capacity 64 and shorter
actual lengths. **ASSUMED:** extending full-actual copying to larger
buffers is the current implementation policy. This VM capture does not
convert that extension into a retail measurement.

## Executable reproduction and missing oracle

**MEASURED (HOST):** the new `test_user4_copyouts_in_an_owned_frame_image`
in [test_ipmi.py](../../tests/orbis/test_ipmi.py) runs production
`sce_ipmi.c`, with all advertised buffers inside one owned byte allocation.
It places payload, canary marker, saved-register markers, count, both
24-byte descriptors and both result words at the captured relative offsets.
For server actual lengths **0/16/32/40/64**, capacities stay **64/4** and
count stays zero. It compares the **entire** allocation to the exact
expected write regions. At 40 the canary marker changes; at 64 it and
all saved-register markers change; saved RBP/return markers remain intact.
The two actual fields change only at their expected eight-byte locations.
This is a reproducer of the observed behavior, **not a claimed retail fix**.

**READ (prepared comparison):**
[s27_ipmi_output_extent.c](../../tests/experiments/s27_ipmi_output_extent.c)
creates fresh own endpoints in a parent/child pair, mirroring user4's
cross-process transport. It requests method 0x30022 only on that owned
endpoint, with the same input/capacity shape and zero count, and varies
actual0 independently through **0/16/32/40/64**. Its fake canary is wholly
inside a real 64-byte output allocation. It records changed-byte masks,
returned lengths, guards, raw result channels and cleanup, without
touching a real stack guard, any Sony service or any device/user data.
The [runbook](../../tests/experiments/s27_ipmi_output_extent.md) defines
the exact records, acceptance checks and conditional expectations.
No measurement is prelabelled as the expected retail result.

**MEASURED (HOST):** production IPMI host regressions pass, including the
new frame image. Five probe-collector/child-validation tests run against
raw-call doubles: full copies, a synthetic 32-byte clamp, server output
length validation, refusal of an unexpected peer PID, and failed-fork
cleanup without signalling another process. The probe builds through the
experiment host with `-Wall -Wextra -Werror`. These are host/build facts;
neither the comparison probe nor Sony userspace was run by this worker.

## Next checks and disposition

**READ / OPEN:** first obtain the owned cross-process retail extent
comparison. If it copies 64 and overwrites the internal marker just like
our model, a general clamp/descriptor-order fix is contradicted by that
measurement; investigate why healthy original userspace avoids this
over-advertised caller span, including active module identity and the
state/caller path leading to this invocation. If it copies less, compare
actual0, changed-byte mask and 8-byte descriptor writebacks across all five
cases before deriving a generic rule and adding a retail-backed regression.
The precise 64-byte case cannot be inferred from the smaller fixtures.

**READ:** the next supervisor S24 after an evidence-backed implementation
change should retain this observer and verify the resulting exact copy
extents, stable caller canary/no I+0x57a2f5 trap, managed SelectUser scene
dispatch, actual UserService login and device binding, then responsive
ShellUI. Repeating the same S24/module before resolving this boundary is
not expected to change the demonstrated overwrite. No production fix or
successful login is claimed in this job.


## Follow-up: why the external-HDD query runs after initial setup

2026-10-30. Scope: the existing supervisor `user4` capture and private READ
of original **userspace only**, plus the compatibility sources. No retail
kernel was opened. The earlier sections and pre-existing test/probe changes
are preserved.

**READ — answer:** normal Farsight UI startup initializes
`ExternalHddFreeSpaceChecker`; its constructor unconditionally posts an
external-HDD warning check to the task pool. The check first asks whether
an external HDD exists. It does not require an attached drive, a USB/devfs
notification, or an external-HDD status transition. Thus executing
`checkExternalHdd` is not itself evidence that our kernel reported a drive.
The first-boot console's lack of a worker crash does not establish that it
skips this query.

**MEASURED (VM) / READ-derived attribution:** user4 reaches exactly this
startup transition, and the dying worker's managed return PC identifies
the posted warning callback. The constructor route explains why the query
is reached then. The capture does not retain the task's enqueue-time
producer stack or the live boot-flag word; it cannot independently exclude
a subsequent status callback cancelling/reposting the initial task.
**ASSUMED:** attributing this particular task instance to the initial
constructor post, rather than such an unrecorded repost, uses the startup
ordering and the one observed AutoMounter request. No such repost is
needed by the READ path or demonstrated by the capture.

### The preceding 30 seconds and the clock conversion

**MEASURED (VM):** `trace.txt:1` sets origin uptime to **46,670 ms**.
`observer.txt:8` starts at uptime **825,700 ms**. The enqueue at observer
relative **102,257 ms** (`observer.txt:116`) is therefore uptime
**927,957 ms**, trace time **881,287 ms** (millisecond rounding). The window
is **trace 851,287..881,287 ms / uptime 897,957..927,957 ms**, not uptime
850..880 seconds. Numeric trace records in that window number **116,039**;
original trace line numbers are used below.

**MEASURED (VM), USB/storage/mount/devfs/notification inventory:**

| Evidence | Event in the window |
| --- | --- |
| trace 3363444, 3374563, 3385662, 3397086, 3408647, 3419709, 3430775, 3441957, 3453305 | ShellCore opens `/dev`, fd 39, errno 0, at trace **854183, 857196, 860209, 863223, 866234, 869245, 872258, 875272, 878287 ms**. These are recurring directory opens; the log does not record returned directory entries. |
| trace 3455945, **878943 ms** | ShellUI PID 2557 opens `/dev/notification1`, flags 0; **ENOENT (2)**. Terminal 4660–4662 reports the same database initialization failure and continues. |
| terminal 4596–4673 | Initial-setup Settings scenes unload; ShareBlockingCache finishes recovery; AppDb receives event 12; database preparation has user -1/eventType 0; AutoLogin finds no candidate and ends (4). |
| terminal 4675–4680 | Theme `OnLogin` with anonymous user `ffffffff`, followed by theme “Mount”/Blue/background setup. This is a theme log, not a measured filesystem mount or external-drive attach. |
| terminal 4681 | Opens the AV-content database read-only. |
| terminal 4682, 4701–4730 | Missing heartbeat warning; LaunchNoDeviceScene and LoginMgr event-watch startup, controller initialization, and SelectUser posts. These surround the transition; these terminal lines have no per-line monotonic timestamps, so their exact placement relative to the query is not established. |
| terminal 4562, 4583, 4699 | AV log uptime anchors approximately **907093, 917223, 927349 ms**, bracketing setup completion and the following startup messages. The preceding anchor at terminal 4541 is **896967 ms**, just outside the window. |
| both logs, bounded scope | No named USB attach/detach, external-storage mount/unmount, DEVFS CREATE/DESTROY, AutoMounter insertion/status notification or devctl record is retained in this window. This is an inventory of recorded evidence, not proof no such event was delivered. |

**MEASURED (VM), direction and completeness:** the trace retains **45**
ShellUI-origin IPMI requests and **44** matching server finishes in the
window. Those finishes are the recorded replies **to ShellUI**; they are
not unsolicited storage notifications. The following table lists every
retained pair, with request/reply trace times and original line references.
`other` means the observer did not retain an endpoint name. Kind-3 rows
have no method, rather than a meaningful method zero. The separate boundary
observer resolves sequences 38167/38170 to **SceUpdateService**, and 38185
to **SceAppContent** (`observer.txt:109–111`). No endpoint is inferred just
from a shared method number.

| Sequence | Request/reply time (ms) | Endpoint | Method or kind | Method result | Trace request/reply lines |
| --- | --- | --- | --- | --- | --- |
| 38030 | 877036/877038 | SceUserService | 0x3000f | 0 | 3448555/3448563 |
| 38032 | 877055/877062 | SceUserService | 0x30008 | 0 | 3448584/3448601 |
| 38035 | 877094/877098 | SceUserService | 0x30009 | 0 | 3448705/3448726 |
| 38036 | 877107/877112 | SceUserService | 0x30009 | 0 | 3448769/3448782 |
| 38037 | 877126/877131 | SceUserService | 0x3000f | 0 | 3448837/3448842 |
| 38038 | 877139/877143 | SceUserService | 0x3000f | 0 | 3448861/3448875 |
| 38040 | 877166/877170 | SceUserService | 0x30009 | 0 | 3448954/3448961 |
| 38052 | 877301/877305 | SceUserService | 0x3000c | 0 | 3449521/3449535 |
| 38060 | 877415/877420 | other | 0xac0000 | 0 | 3450012/3450034 |
| 38107 | 878366/878381 | other | 0x160004 | 0 | 3453675/3453723 |
| 38109 | 878387/878390 | other | kind 3 (no method) | 0 | 3453750/3453751 |
| 38113 | 878410/878416 | other | 0x160006 | 0 | 3453813/3453828 |
| 38115 | 878433/878438 | other | kind 3 (no method) | 0 | 3453883/3453913 |
| 38119 | 878468/878525 | other | 0x160002 | 0 | 3454004/3454233 |
| 38122 | 878530/878540 | other | kind 3 (no method) | 0 | 3454248/3454284 |
| 38123 | 878548/878552 | other | 0x3000c | 0 | 3454319/3454329 |
| 38128 | 878574/878581 | other | 0x30009 | 0 | 3454411/3454434 |
| 38130 | 878603/878610 | SceUserService | 0x3000f | 0 | 3454551/3454580 |
| 38146 | 878946/878952 | other | 0x3298006 | 0 | 3455954/3455962 |
| 38147 | 878953/878960 | other | 0x3298006 | 0 | 3455972/3455981 |
| 38152 | 878987/878992 | SceUserService | 0x3000f | 0 | 3456092/3456124 |
| 38167 | 879262/879268 | SceUpdateService | 0x30036 | 0 | 3457173/3457225 |
| 38170 | 879307/879311 | SceUpdateService | 0x30037 | -1 | 3457392/3457412 |
| 38171 | 879323/879325 | other | 0x30039 | 0 | 3457467/3457471 |
| 38172 | 879341/879349 | SceShellCoreUtil | 0x7a | 0 | 3457601/3457643 |
| 38173 | 879364/879368 | SceUserService | 0x3000f | 0 | 3457729/3457732 |
| 38174 | 879370/879374 | SceUserService | 0x30006 | 0 | 3457733/3457748 |
| 38175 | 879379/879383 | SceUserService | 0x30006 | 0 | 3457767/3457787 |
| 38177 | 879393/879400 | SceUserService | 0x3000f | 0 | 3457810/3457846 |
| 38180 | 879405/879411 | SceUserService | 0x3000f | 0 | 3457868/3457894 |
| 38182 | 879415/879420 | SceUserService | 0x3000f | 0 | 3457912/3457920 |
| 38185 | 879500/879505 | SceAppContent | 0x20000 | 0 | 3458267/3458268 |
| 38191 | 879588/879592 | SceUserService | 0x30004 | -2137652987 | 3458638/3458653 |
| 38240 | 880807/880812 | SceUserService | 0x3000d | 0 | 3466319/3466326 |
| 38241 | 880823/880831 | SceUserService | 0x30006 | -2137652987 | 3466366/3466390 |
| 38254 | 881020/881032 | SceMbusIpc | 0xce11001d | 0 | 3467231/3467268 |
| 38257 | 881034/881038 | SceMbusIpc | 0xce11001d | 0 | 3467283/3467301 |
| 38258 | 881041/881045 | SceMbusIpc | 0xce11001d | 0 | 3467305/3467312 |
| 38259 | 881049/881055 | SceMbusIpc | 0xce11001d | 0 | 3467321/3467352 |
| 38260 | 881059/881066 | SceMbusIpc | 0xce110028 | 0 | 3467360/3467413 |
| 38261 | 881069/881072 | SceMbusIpc | 0xce110041 | 0 | 3467429/3467432 |
| 38262 | 881074/unrecorded | other | 0x12340022 | unrecorded | 3467434/unrecorded |
| 38266 | 881115/881119 | SceMbusIpc | 0xce11001d | 0 | 3467646/3467664 |
| 38268 | 881131/881133 | SceMbusIpc | 0xce11001d | 0 | 3467696/3467706 |
| 38270 | 881214/881219 | SceShellCoreUtil | 0x38 | 0 | 3468371/3468381 |

**MEASURED (VM), limit:** `pad-ipmi-summary.json:4759–4781` reports only
3,203/56,541 request and 2,817/49,586 finish records admitted, and explicitly
sets `absence_claims_supported=false`. Generic asynchronous notification
payloads and successful devctl read contents are not available here.
Consequently, this capture cannot supply a complete list of messages
actually delivered to ShellUI. Sequence 38262's missing finish is missing
metadata, not proof its call remained pending. AutoMounter **38275** is
outside the retained generic request table but captured by the dedicated
observer: enqueue/delivery 881287, server header/count 881288, reply 881289,
copyouts 881292, invoke return 881293, fault 881296 ms. Count is **zero**.
The terminal's AutoMounter session-loss/removeLock/getFdAny messages at
4742–4748 belong to process teardown, not the preceding trigger.

### Original userspace caller chain and startup gates

**READ, identities and method joins:** native I and ShellCore C retain the
hashes above; rechecking the files reproduces them. `app.exe.sprx` (A),
under `system_ex/app/NPXS20001/psm/Application`, has SHA-256
`ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c`.
`system/common/lib/Sce.Vsh.AutoMounterWrapper.dll.sprx` (W) has SHA-256
`61897fd380754727a16372e9c3e6fc12d119ca8042ca94f70cf8ad2df2d88b99`.
Addresses below are relative ELF virtual addresses. MethodDef ownership,
AOT method-address entries and PLT/GOT method references were joined;
address proximity alone was not used to name wrappers.

**READ, startup producer:** `BootManager.Evaluate` (A+0x1204720) executes
its evaluator delegates. `BootManager.EvalFarsightUI`
(A+0x1204930..0x12049da) tests its internal flags, rather than USB inventory
or a fixed 880-second deadline. If already started (0x400000), it returns.
Otherwise it requires **0x2000000**, **0x2000000000**, and **0x400**, sets
0x400000, obtains the base plugin and dispatches
`IBasePlugin.StartFarsightUI` at A+0x12049c7. That interface target is
MethodDef **73790**, identified by the method reference for GOT
A+0x2a1d070. The prerequisites have these original producers:

- `BackgroundInitBeforeFarsightUI` (A+0xbbe230..0xbbe253) waits for preceding
  initialization and sets **0x2000000** at A+0xbbe24d.
- `BackgroundInitBackgroundAutoLogin` (A+0xbbe260..0xbbe288) waits for its
  predecessor, calls `LoginMgrUtil.BackgroundAutoLogin` at A+0xbbe273,
  then sets **0x2000000000** at A+0xbbe282. A successful user login is not
  required; the observed no-candidate AutoLogin completion fits this gate.
- Base-plugin loaded callback `<EvalBase>b__42_0`
  (A+0xbc0a90..0xbc0aa4) clears the initial power lock and sets **0x400**.

**READ, query producer and execution chain:**

| Module location | Caller/operation |
| --- | --- |
| A+0xb3da50, call at +0xb3db6c | `BasePlugin.StartFarsightUI` calls `ExternalHddFreeSpaceChecker.Initialize` without testing for a USB device. Nearby initializers include theme, event watching, notifications and disc free space. |
| A+0xb36a10, call at +0xb36a28 | `ExternalHddFreeSpaceChecker.Initialize` allocates the singleton and calls its constructor. |
| A+0xb36a70, call at +0xb36aa5 | Constructor **unconditionally** calls `PostExternalHddWarning`, before subscribing to `UsbStorageMonitor.ExternalHddStatusChanged` at +0xb36b04. |
| A+0xb36be0, call at +0xb36c63 | `PostExternalHddWarning` cancels an older task if present, constructs the callback and calls `AppSystem.Utility.PostCancellableTask` (A+0xb9d9a0), second argument zero. GOT +0x29d9368 identifies callback MethodDef **73530**, not a timer callback. |
| A+0xb36c90, call at +0xb36d65 | `<PostExternalHddWarning>b__13_0` calls W's `checkExternalHdd`; its return PC is A+0xb36d6a. No previous positive drive count is a prerequisite. |
| W+0x410, return +0x419; wrapper return +0x5c3e | `Sce.Vsh.AutoMounterWrapper.checkExternalHdd` enters the native `checkExternalHddNative` transition. |
| I+0x57a230, call +0x57a266 | `sce::AutoMounterWrapper::checkExternalHdd(uint32_t*)` queries the list with flags 4, through I+0x575270 and marshaller I+0x579930, method **0x30022** on **SceAutoMounterIpc**. |
| C+0xd42e60 / handler +0xd41ae0; +0x193740, +0x1a2ef0, +0x1a2f10 | Original ShellCore dispatch/USB-list enumeration. The initialized empty list writes count zero; the dispatcher still reports output lengths 64/4, as established above. This handler answers the query; it does not schedule the UI task. |

**MEASURED (VM):** `trace.txt:3468831` and the following numeric stack
include runtime PCs **0x803fa6d6a**, **0x80f9f8419**, **0x80f9fdc3e** and
**0x97a2f5**. Module mappings at trace 91051/197989 give A base
0x803470000 and W base 0x80f9f8000; these resolve exactly to the callback,
managed wrapper/native transition and native canary-failure caller above.
The deeper stack joins `Task.InnerInvoke`, `Task.Execute`,
`ExecutionContext.RunInternal`, `Task.ExecuteEntry`,
`ThreadPoolWorkQueue.Dispatch` and `PerformWaitCallback` in mscorlib.
This is the posted warning task running on worker **100920**.

**READ, alternative producer:**
`ExternalHddFreeSpaceChecker.OnExternalHddStatusChanged`
(A+0xb36bd0..0xb36bdf) posts the same work only when its argument equals 1.
That is a real second route, but there is no retained status=1 notification
or callback-producer stack in this run. Its existence does not make it a
necessary explanation for a call that the constructor already schedules.
The live producer distinction remains subject to the capture limit above.

### Kernel-answer audit and disposition

**READ — step 3:** no sourced anomalous kernel answer was identified as
causing the demonstrated startup query. The relevant state is **initial
setup having yielded to ordinary base-UI startup, with AutoLogin finished**.
It is managed userspace initialization state, not a kernel-reported
external HDD. The inspected candidate boundaries are:

| Source | What it establishes and its limit |
| --- | --- |
| `kernel/sys/compat/sce/sce_icc.c:142–156` | USB power query: `data[0] = 1`, explicitly documented as a prior measured retail power response. Power enabled is not a device-list entry. No new call/result to this ioctl is identified as this task's producer. |
| `kernel/sys/compat/sce/sce_fs.c:65–78` | `kern_getfsstat` supplies native jail-filtered mounts, then the handler converts/copies records and returns count. No artificial USB mount is added here; this capture does not include a causal mount-list response. |
| `kernel/sys/compat/sce/sce_mount.c:652–681` | Devfs links added here are `console`, `deci_stdin`, `deci_stdout`, `deci_stderr`; no external-drive link is fabricated by this function. |
| `config/devfs.orbis.rules:14–17` | Explicit `add path devctl unhide`: host devctl events are intentionally visible. This is a possible different event source, not a captured offending record. Original ShellCore C+0x1774b4 onward accepts particular `!` DEVFS/CDEV `da...`, optical and UMASS events; ordinary host attach text is not by itself an HDD insertion. See [the existing reader analysis](t2-devctl.md#notifications-and-startup-requirements). |
| `kernel/sys/compat/sce/sce_event.c:93–100` | Unbacked filter -19 remains idle; the source explicitly says no initial notification/hardware transition is inferred from EV_ADD. It does not fabricate this startup's USB status. |
| `kernel/sys/compat/orbis/orbis_sysent.c:75` | `open` uses native `sys_open`. `/dev/notification1`'s measured ENOENT is a missing node, not an inserted-drive answer. The original caller logs the failure and continues; no causal edge from that error to the warning task is established. |

**READ / MEASURED (VM) — step 4:** **no code or host test added**. Neither a
fake attached-drive answer nor a retail-backed replacement for one has been
found. Removing the constructor's ordinary inventory query by inventing a
kernel result would not follow the caller evidence. All IPMI copy rules
and the three protected files remain unchanged.

**ASSUMED / missing measurement:** the task's “healthy first-boot console
does not do this” establishes a behavioral comparison, not a trace proving
that the same original modules skip the query. Missing is a time-correlated
healthy retail startup comparison retaining this managed producer/query
and reply/copy extent with no external drive. For the separate devctl
hypothesis, the missing observation is an actual consumed record and the
status callback it produces in this VM, plus its no-drive retail counterpart.
No such input/output pair can be reconstructed from these budgeted logs.
The earlier note's missing **64-byte retail IPMI extent** remains missing;
this follow-up neither substitutes a transport workaround nor prepares a
console experiment.

**MEASURED (HOST), validation for this follow-up:** the 45 retained request
rows join to 44 finishes by exact sequence; clock/PC arithmetic and the
MethodDef/AOT/PLT/GOT joins were checked privately. Documentation whitespace
and append-only preservation checks pass. No production code changed, so
no code test, console experiment, VM run or S24 was run for this follow-up.

## Follow-up: six-write audit against the original caller and IPMI client

2026-10-30. Read-only userspace analysis; only this section was added.

**READ:** independently reread the original 11.00 native ShellUI prologue,
epilogue, adapter and marshaller, and libSceIpmi's client/raw wrappers.
ShellUI's SHA-256 agrees with I above; libSceIpmi's SHA-256 is
`e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743`.
The captured **0x97a2f5 is a runtime PC**: subtract image base 0x400000
to obtain I+0x57a2f5, immediately after the guard-failure call in
`checkExternalHdd` (I+0x57a230). This function saves R15/R14/RBX, reserves
0x38 bytes, saves/checks the guard at RBP-0x20, and passes local outputs
at RBP-0x40 and RBP-0x44. From measured out0, **RBP = 0x7ffff8d47440**;
the guard is **0x7ffff8d47420..427**, the list's local span before it is
**0x7ffff8d47400..41f (32 bytes)**, and count is **0x7ffff8d473fc..3ff**.
The advertised 64-byte span exceeds that local span and also covers the
three saved registers at 0x7ffff8d47428..43f.

**MEASURED (VM) / READ-derived classification:** these are the six writes
for worker 100920, not writes from a different concurrent request. A
destination below the *later fault's* RSP was not necessarily dead when
the kernel wrote it. All addresses below share prefix `0x7ffff8d4`.

| Destination / bytes | At copyout, while invoke is active | At fault RSP 0x7ffff8d473e0 |
| --- | --- | --- |
| `7400..743f` / 64 | Advertised output 0; first 32 bytes in list local, next 8 on caller canary, final 24 on saved registers | Still in `checkExternalHdd`'s live frame |
| `7380..7387` / 8 | Output descriptor 0's inline u64 actual length, in live marshaller frame | Dead returned-frame storage below RSP |
| `73fc..73ff` / 4 | Output 1, exactly the caller's count local | Still in caller's live frame |
| `7398..739f` / 8 | Output descriptor 1's inline u64 actual length, in live marshaller frame | Dead returned-frame storage below RSP |
| `736c..736f` / 4 | Signed method-result local, in live marshaller frame | Dead returned-frame storage below RSP |
| `727c..727f` / 4 | Operation-result local, in live libSceIpmi raw wrapper | Dead returned-frame storage below RSP |

**READ:** the marshaller's derived RBP is 0x7ffff8d473c0; descriptors
start at RBP-0x50, have stride 24 and actual fields at +16. Its method
result is RBP-0x54. L+0x46c0's derived RBP is 0x7ffff8d472b0 and its
operation result is RBP-0x34. The outer frame's RSP is 0x7ffff8d473f0;
the guard-failure call and libkernel_sys+0xfa10's saved RBP account for
the observed fault RSP 0x7ffff8d473e0 without reclassifying earlier writes
as writes into dead stack.

**READ — client contract / step 4:** I+0x575270 inserts list size 16;
I+0x579930 advertises capacities 64/4. L+0xb30 forwards the two descriptors
unchanged to L+0x46c0, which passes their pointer, output count 2, mode 1
and a separate method-result pointer in the 48-byte op-0x320 block. It
also supplies its own four-byte operation-result destination separately.
For the measured reply actuals 64/4, the descriptor contract requests
64 payload bytes at out0, four at out1, u64 actuals in the two descriptor
fields, and the two separate four-byte results. The **first payload write**
reaches the canary at out0+32; it is not an extra write, wrong destination
or an eight-byte length/status write. No kernel fix or new regression is
justified by this audit; `sce_ipmi.c` and `test_ipmi.py` were left unchanged.

**ASSUMED / limit:** interpreting the descriptor's full actual length as
the transfer extent remains the existing transport policy, not a new
retail-kernel measurement. READ establishes the advertised span and the
absence of a library-side clamp or deferred payload copy; it does not
resolve the earlier missing 64-byte retail extent oracle.

**MEASURED (HOST):** `python3 tests/orbis/test_ipmi.py` passed all **70**
tests, including the pre-existing owned-frame reproduction. No console
experiment, VM run, S24, Beads operation or commit was performed.

## Follow-up: exhaustive server exits for the size-16, flags-4 query

2026-10-30. Read-only analysis of original 11.00 **userspace**, the existing
user4 capture and compatibility sources; this section is the only change.
No retail kernel, console experiment, VM run, S24 or Beads operation was
used. Original bytes and disassembly remain outside the repository.

**READ — principal finding:** there is **no shorter-success or no-device
error branch** in this handler. Its normal no-match result is success/count
zero, followed by an advertised **64/4** reply. Even its ordinary method
errors pass through the same reply-length assignments. Therefore the
healthy-retail observation does **not establish** that this original server
must choose another branch. A differing retail reply remains **ASSUMED**;
no such reply or causal wrong VM answer is identified here. This conclusion
does not change the demonstrated VM overwrite or any IPMI copy rule.

### 1. Exact handler and reply-length join

**MEASURED (VM):** `observer.txt:116–133`, under the user4 capture directory
named above, joins worker **100920**, caller **2557**, server **2267**,
client KID **0x76**, sequence **38275**: one **16-byte input**, requested
slot count **16** (u64), filter/flags **4** (u32), two output capacities
**64/4**, successful delivery, result **0**, actuals **64/4**, count **0**.
The input byte length and requested slot count are distinct fields.

**READ:** rechecked C at
`~/ps4-abi-store/ps4/firmware/11.00/system/vsh/SceShellCore.elf`, SHA-256
`5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`.
The common synchronous dispatcher C+0xd43080 indexes method minus 0x30000;
entry **0x22** of its relative jump table at C+0x1054544 resolves to
C+0xd4343c, which calls **C+0xd41ae0**, named by its own diagnostic metadata
as `sceAutoMounterIpc::getUsbDeviceList3`. This establishes method **0x30022**
on **SceAutoMounterIpc**, rather than matching another service's method
number. The method-specific adapter C+0xd42e60 calls the same handler.
Both routes save the requested slot count before calling it and afterward
assign output actuals **four times that saved count** and **4**
(C+0xd42e8d..0xd42ea8 / C+0xd43475..0xd43482). Neither reads the returned
device count to size output 0; neither tests method result before sizing.

**READ:** the handler ignores its Session argument and calls
C+0x193740, then C+0x1a2ef0, then
`AutoMount::UsbDeviceManager::getDeviceList` at **C+0x1a2f10**.
The forwarding functions add no policy gate. The manager is the singleton
at **C+0x14072e8**; the final boolean argument is fixed to false.
Its imported lock/unlock targets were resolved through ELF relocations
and the pinned known-name dictionary, not guessed from call proximity.

### 2–3. Every method exit and the input that selects it

**READ:** all ordinary method exits are below. “64/4” means the descriptors
submitted by original userspace for this exact saved slot count; it does
not assert what an uninspected retail kernel transfers on an error.

| Original branch | Input and outcome (READ) | What user4 supplies / establishes |
| --- | --- | --- |
| C+0xd41ae7..0xd41b3b | Requested **slot count != 16**: result **0x80f40002**, no enumeration. Adapter still computes actual0 from that request, even on error. A different slot count can advertise a different length, but changes this request. | **MEASURED:** slot count is exactly 16 (`observer:118–119`); rejected-size branch not taken. |
| C+0x1a2f2b..0x1a2fbf | Null **server-side count-output pointer**: **0x80f40002**; returns before list access. For saved size 16 the adapter still sets **64/4**. | **MEASURED / READ-derived:** valid two-output exchange and successful count write (`observer:120–122`) exclude this return. This is the server's BufferInfo pointer, not a caller-authentication test. |
| C+0x1a2f3b..0x1a2fed | Manager **status != 1**: **0x80f40009**; no enumeration, still **64/4** at adapter. | **MEASURED / READ-derived:** result zero excludes this branch and entails status 1 at this check; status memory was not independently captured. |
| C+0x1a2f65..0x1a2fa0 | **scePthreadMutexLock(manager+8)** returns nonzero: propagate that result; still **64/4** at adapter. | **MEASURED / READ-derived:** result zero excludes a lock-error return. An uncontended userspace lock need not issue a syscall, so no individual kernel lock answer is inferred from trace silence. |
| C+0x1a308a..0x1a3090, C+0x1a30d0..0x1a30d6 | List initially empty, or traversal reaches its sentinel: write accumulated count, unlock, return **0**; still **64/4**. Zero accumulated entries is not a zero-byte reply. | **MEASURED:** count 0/result 0 (`observer:120–122`). **READ-derived:** no entry was accepted. The capture cannot distinguish an empty container from a nonempty container whose entries all fail the filters. |
| C+0x1a32e9..0x1a332c | **scePthreadMutexUnlock** succeeds or fails: failure is logged, but method result remains **0** and actuals remain **64/4**. | **MEASURED:** result 0 does not distinguish these two paths. No per-call unlock result is retained; neither path avoids the payload. |

**READ — device branches:** after a successful lock, each record whose
16-bit flags at record-data+0x3b8 have bit 15 set is skipped because the
final boolean is false (C+0x1a30e4..0x1a30f1). For **filter 4**, jump-table
entry 4 at C+0xed23f0 resolves to C+0x1a3129: accept only records with
classification at record-data+0x460 equal to **3**, then with the state
word at +0x464 **nonzero** (C+0x1a30b9). Each accepted record contributes
its u32 device ID. These are userspace record fields, not on-demand
sysctl/ioctl answers. Their precise mount-state names are not established
by these comparisons. **MEASURED / READ-derived:** user4 accepted none;
the logs contain neither the individual records nor the rejected values.
It is therefore unsound to assign a particular per-record skip branch.

**READ — remaining control flow:** when another matching record would
exceed 16 accepted IDs, C+0x1a32a0..0x1a32de logs and finishes with count 16
and success, still advertising 64/4. Unsupported filter values above 6
reach a fatal diagnostic/trap if traversal reaches the filter switch;
they do not return a shorter reply. Other filter arms (0/1/2/3/5/6) are
unreachable for input 4. The basename/string helpers in filter 1 are thus
not dependencies of this request. Stack-guard failure likewise terminates
instead of replying. Diagnostic-enable tests in C+0xd41ae0 and error-log
branches in C+0x193740 change logging only. No other normal method exit or
assignment of a shorter actual length occurs on either dispatch route.

**READ — startup status is not device presence:** the singleton's
constructor C+0x1a53d0..0x1a54d0 creates an empty list and initializes its
mutex. Successful mutex initialization sets status **1**; failure sets
**2**. Its preceding time-query failure is fatal. Consequently the
unready-manager error is not the ordinary “nothing plugged in” result.
**MEASURED / READ-derived:** user4's successful enumeration excludes that
initialization failure as the explanation of this invocation.

### Caller checks, registry, devices and the library boundary

**READ:** L's captured SHA-256 remains
`e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743`.
The descriptor request dispatcher **L+0x25e0** parses the input/output
descriptors and calls the original event-handler virtual method at
L+0x2789. Descriptor counts above ten, overlarge individual lengths,
input traversal past the receive buffer, and excessive total temporary
output storage take fatal diagnostic paths, not permission-error or
short-success replies. The exact valid 1-input/2-output exchange reaches
the method (**MEASURED**, observer delivery and server reply), excluding
these malformed-message paths. Request kinds other than the captured
descriptor-kind **0x8041**, dispatcher shutdown/receive errors, and an
unknown method are different pre-dispatch cases, not alternative device
inventory answers after this handler is entered.

**READ — actual authinfo check:** L+0x67a0 queries the request's caller PID
with `get_authinfo`. It returns -1 on query error, 1 for authids
**0x3800000010000004 / 0x3800000010000011 / 0x3800000010000012**, and 0
otherwise. L+0x2747..0x2761 uses this solely to choose whether to clear the
temporary output area: clear when the predicate is 1, or when the request
kind's high bit is clear. It dispatches in every case; it does not reject
the caller, alter the slot count or shorten actuals. For kind 0x8041 and
predicate 0 or -1, the clear is skipped. **READ (VM policy):**
`runtime/policies/authinfo.toml` supplies ShellUI authid
**0x380000000000000f**; `sce_authinfo.c:242` returns the target profile.
That authid agrees with **MEASURED (retail)**
`tests/experiments/t2_authinfo_shellui.expected:1–2`, and selects predicate
0 on a successful query. **ASSUMED:** applying the current policy to this
particular uncaptured syscall return; user4 does not retain its authinfo
payload or a joined return. Either a query failure or success for this
authid leaves kind 0x8041 on the same skip-clear path. No caps, attrs,
appinfo, ptype or `isPeerPrivileged` result gates this method's list reply.

**READ:** the Session vtable's +0x30 reply target is **L+0x3a60**;
it forwards the signed method result, descriptors, output count and mode
1 to **L+0x4790**, op **0x232**. Neither function suppresses descriptors
for nonzero method result or count zero. Syscall failure/retry and error
translation here concern sending the reply; they do not resize it.
Retail-kernel transfer behavior remains outside this userspace audit.

| Candidate external input | Source and VM value; relationship to reply length |
| --- | --- |
| RegMgr **0x78408400**, external-HDD policy | **READ:** AutoMount startup reads it at C+0x176cc0 onward (see [devctl analysis](t2-devctl.md)). **MEASURED (VM):** `terminal.txt:1255–1256` says `enable_exthdd=0`. It is absent from the request's call chain; disabling the feature did not prevent the measured 64-byte reply. No first-boot retail value for this key is established here. |
| Device namespace / inventory | **MEASURED (VM):** `trace.txt:65173` opens `/dev/devctl` successfully, flags 4; terminal 1266–1269 reports unavailable `/dev/cd0` optical query. The preceding-window `/dev` scans are listed above. None establishes a fabricated external HDD. The request consumes the existing manager list, not a new device ioctl. |
| Mount state | **READ:** no getfsstat/statfs/mount call occurs in this method chain. Per-record state filters can affect the count, never the fixed output extent. **MEASURED:** no per-record mount-state values are captured. |
| Sysctl or another IPMI answer | **READ:** neither is called by this handler/enumerator. **MEASURED:** trace 3468822/3468825/3468827's `machdep.rcmgr_debug_menu` failure is at 881296 ms, after the reply; it is not a prerequisite of this query. |

**MEASURED (VM) — which path was taken:** `observer.txt:116–122` shows
enqueue/delivery at trace **881287 ms**, server header/count at **881288**,
and successful reply at **881289**. Combining result zero with the READ
branches proves valid size, nonnull count output, ready manager,
successful lock and zero accepted IDs. It does not prove empty-container
versus all-filtered traversal, or successful versus failed unlock.
`trace.txt:3468831` independently records this worker's canary trap at
**881296 ms**, after the six successful copies/invoke return at observer
123–129. Terminal 4742–4748's session-killed/removeLock messages are later
teardown; they are not a denied-caller branch preceding this response.
The generic trace's record budgets, documented above, prevent treating
missing syscall/request records as a complete execution trace.

### 4–5. Retail conclusion and code disposition

**ASSUMED, conditional retail prediction:** with these same modules and
this exact request, successful initialization/locking and no enumerated
USB storage, a healthy first boot takes the normal empty-list success:
**count 0, result 0, advertised actuals 64/4**. **READ:** those are the
handler's consequences of these preconditions, independent of registry
policy or external-drive presence. **ASSUMED:** the preconditions and the
exact invocation on that first boot; no retail server trace establishes
them. “No crash” alone selects none of the error branches and cannot
establish a shorter server reply. This audit therefore cannot name a
different retail branch or a VM answer that incorrectly selects 64 bytes.

**READ / MEASURED — disposition:** no VM answer is proven wrong against a
sourced retail value. The relevant sourced retail authid already matches
the VM policy. **No kernel code or host test was added or changed.**
IPMI copy rules and all three pre-existing test/probe changes were
preserved. No console experiment was written or run; no S24, commit,
architecture/ADR edit, protected-source edit or Beads action was performed.

**MEASURED (HOST):** verified the ELF identities, both relative jump-table
joins, import/vtable targets, and append-only preservation; documentation
diff/whitespace checks pass. No code tests were needed for this note-only
change. Private navigation helpers/baselines are under
`/private/tmp/s27-user4-server-audit/`.

## Follow-up: zero-device payload, guard source and saved-register survival

2026-10-30 · `op-hdt.11` · `s27/user`. Read-only analysis of the existing
user4 capture, original 11.00 **userspace**, and compatibility/native FreeBSD
sources. Only this section was appended. No retail kernel was read, and
no code change, console experiment, VM run or commit was made.

**MEASURED (RETAIL):** the now-committed
[`s27_ipmi_output_extent.expected`](../../tests/experiments/s27_ipmi_output_extent.expected),
records 5–8, establishes full 64-byte copying for actual0=64 with method
results 0, -1, 0x80020003 and +1. Records 1–4 establish actual0-dependent
extents 0/16/32/40. This supersedes the earlier sections' missing-retail-
extent qualification. The fixture's server deliberately supplies its own
pattern; it does **not** measure ShellCore's untouched output or ShellUI's
real stack guard. Checks below were performed in the requested order;
none establishes a complete explanation of healthy retail survival.

### 1. The zero-device reply has no userspace-initialized list bytes

**READ:** the same C/L identities pinned above were rechecked.
C+0x1a2f10 saves the list pointer; the only device-list store is the
accepted-ID write at C+0x1a32b0. Empty-list completion and a traversal
accepting no records both reach C+0x1a32e5, which writes **only count 0**,
then unlocks and returns success. There is no memset of the list in this
handler or its forwarding adapters. Thus zero devices initialize **none
of the 64 list bytes**; the separate four-byte count is initialized.

**READ:** L+0x2688..0x273a builds output pointers from the advertised
capacities. For signed kind **0x8041**, L+0x26e7 takes the path using the
receive area immediately after the parsed request, rather than selecting
the separate output area used for an unsigned kind. For this request,
output0 starts after the **52-byte** parsed wire message; output1 follows
its 64-byte capacity. L+0x2747..0x2761 clears the aggregate output area
only for the authinfo predicate's privileged IDs or an unsigned kind.
ShellUI's sourced authid **0x380000000000000f** is not one of those IDs;
a successful query returns predicate 0, and a failed query returns -1.
Both skip clearing for 0x8041. The earlier blanket statement that this
kind's output space is zero-filled is therefore incorrect for ShellUI.

**READ / ASSUMED boundary:** these are **untouched receive-area contents**,
uninitialized by the enumerator/library for this invocation, not a
guaranteed zero reply or a partially populated list. Their prior contents
and any retail kernel population/mapping of that area are not established
by userspace READ. Calling them known zero bytes, or known arbitrary
garbage on retail, would go beyond this evidence.

**MEASURED (VM):** `observer.txt:116–129` records count 0, actuals 64/4 and
the successful 64-byte copy. It records **no output0 bytes**, no overwritten
canary value and no saved-register slot values. This omission is explicit
in `tests/experiments/s27_automounter_boundary.d:180–181`; its copyout
observer at lines 242–252 prints payload addresses/lengths, inspecting
only the two typed result words. The generic trace's joined fault record
at `trace.txt:3468831` also contains no list dump. A concrete zero/stale/
preserved-stack payload cannot be reconstructed from these records.
Step 1 consequently does not yet explain retail survival.

### 2. The guard comes from kern.arandom, not auxv or a shared guard page

**READ:** libkernel_sys (SHA-256 pinned in user2), at **+0xf9b0..0xfa0e**,
tests whether its first guard qword is already nonzero. Otherwise it calls
raw **syscall 202**, sysctl MIB **{1,37} / kern.arandom**, requesting **64
bytes directly into +0x61490**, the exported `__stack_chk_guard` storage.
It aborts on syscall failure or a returned length other than 64; it neither
forces a terminator byte nor rejects an all-zero returned value. Startup
calls this initializer at +0x2a31e. The ordinary libkernel has the same
initializer at +0xee40 and guard storage +0x61410. `libc.sprx` and
`libSceLibcInternal.sprx` **import** the guard; neither supplies its value.
ShellUI's GOT I+0xb33380 imports that same guard symbol. No auxv entry,
TLS guard slot or kernel-provided guard page supplies this check.

**READ (VM implementation, file:line):**
`kernel/sys/compat/orbis/orbis_sysent.c:272` routes 202 to
`sys_orbis_sysctl`; `kernel/sys/compat/sce/sce_sysctl.c:666` passes this
unhandled native MIB to `sys___sysctl`. In the shared FreeBSD source,
`freebsd-src/sys/kern/kern_mib.c:181–197` registers kern.arandom and
supplies `MIN(oldlen,256)` bytes through **read_random** at line 188,
then SYSCTL_OUT at line 190. Here that is 64 bytes. This is distinct from
the Sony `kern.rng_pseudo` adapter at `sce_sysctl.c:653–655`. The native
random implementation normally supplies seeded random bytes; its explicit
pre-seeding bypass can supply zeros (`freebsd-src/sys/dev/random/randomdev.c`,
`read_random`). No claim about that knob in retail follows from this READ.

**MEASURED (VM) / READ-derived:** `trace.txt:3468831` retains RAX and RCX
**0x03fe3788a00e840d** at the deliberate guard-failure trap. I+0x57a2d9
loads the current global guard into RAX immediately before comparison;
the failure call and libkernel_sys+0xfa10..0xfa14 do not change RAX.
This therefore recovers the VM's **nonzero current guard**, not the
overwritten saved guard or output0 bytes 32..39.

**MEASURED (RETAIL):** `s05_init_values.expected:6` measures kern.arandom
success and length **64** only. `s05_init_values.c:53–55` deliberately
does not print its returned bytes and queries again after startup. No
measured retail `__stack_chk_guard` value was found in the repository's
experiments; synthetic extent/frame markers are not such a measurement.
**ASSUMED:** retail could accept zeros if its sysctl supplied them, since
the initializer does not reject them. There is no measured support for
that value, no reason from this initializer to expect a fixed zero, and
no known server bytes to compare against it. An accidental guard match
therefore remains unestablished, and cannot finish the explanation.

### 3. Saved R14 is still needed after a hypothetical matching canary

**READ:** output0 bytes **40..47, 48..55 and 56..63** overwrite the saved
**RBX, R14 and R15**, respectively, at RBP-0x18/-0x10/-0x8. Saved RBP
at RBP and the return address at RBP+8 are **outside** the 64-byte copy.
The measured frame addresses remain those in the first table above.
The overwritten stack slots contain incoming caller register values, not
the native function's later live RBX/output pointer or R15/guard pointer.

**READ:** the immediate caller is W's native transition wrapper at
**+0x5be0**, with measured return **+0x5c3e**. Before calling the native
function, W+0x5c1b puts a helper-returned pointer in **R14**, reads the
previous transition link through it, saves that link at W's RBP-0x48 and
installs the current link. After native return, the ordinary path at
**W+0x5c54..0x5c58 writes the saved link through R14**, before restoring
R14 from W's own frame. This dataflow proves that the incoming R14 saved
by I is a live transition-link-slot pointer. RBX is restored from W's own
frame without intervening use on that path; R15 is immediately replaced
with the native return value at +0x5c3e.

**READ, conditional consequence:** if the guard happened to match but
the payload zeroed saved R14 (output0 bytes **48..55**), I would return
with R14=0 and W's normal transition-link restoration would attempt a
**null write**. A different invalid value likewise faults; a writable
wrong pointer could corrupt memory instead. **ASSUMED:** which consequence
would occur on retail requires the actual payload and pointer values.
Neither all-zero output plus a zero canary nor an arbitrary matching
canary alone explains healthy completion. Survival also requires the
necessary caller state to remain usable. No retail payload or register
snapshot establishes that here.

**READ / disposition:** all three candidates remain insufficient on the
available evidence. The outstanding boundary is the actual initial/final
reply-area contents and preservation of the client's guard/live R14;
full-actual reply copying is now measured and does not settle that boundary.
No transport change is justified by this analysis. Private navigation
helpers are under `/private/tmp/s27-user4-payload-guard/`.

**MEASURED (HOST):** append-only preservation and `git diff --check` were
verified; no code tests were needed for this documentation-only change.
`bd prime` and `bd show op-hdt.11` could not access the shared Dolt database
because its LOCK/workspace-gate writes are outside the sandbox's writable
roots (`operation not permitted`). No Beads status was changed or closed.
