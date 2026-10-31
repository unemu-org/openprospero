# T2 — IPMI after step 1: original service transport (op-gf6.16)

2026-10-22; `t2/ipmi-step2`. Step 2 is implemented below. **Owner decision:
no further IPMI console measurements.** Sections 1–8 preserve the research
and experiment history; §9 exhausts the supplied captures, §10 finalizes the
bounded implementation design, and Implementation records validation.
Historical requests to rerun C1/C2 are superseded by that decision.

**Step 3:**

Mode-0 synchronous invoke/reply alongside descriptor mode 1 is implemented in
[Step 3 — simple synchronous overload](t2-ipmi-step3.md). That note derives
the simple framing from existing userspace READ evidence, preserves C3's
capture gaps, records the provisional policies and validation, and contains
the proposed chapter 08 amendment and supervisor-owned S24 re-run placeholder.
No further console measurement has been performed or authorized.

**Result:** fix server-local callback identity, preserve the dispatcher's zero
session-config slot for nonzero clients, and separate connect discovery from
acceptance. Retail establishes absent-name zero/finite errors and pending
NULL destruction; delayed acceptance and nonzero field destinations remain
**ASSUMED**, not measured. Only a real server reply completes a connection.
ShellCore survival remains the supervisor's S24 acceptance target.

## Evidence, reproducibility and completeness boundary

**READ** = local source or firmware inspection. **VM** = recorded measurement
in OpenProspero, not a retail ABI measurement. **RETAIL** = an existing S22
console capture, with its original limits. **INFERRED** = causal conclusion
from those inputs. **DESIGN** = proposed implementation/test policy.
**UNKNOWN** = historical evidence gap; no success may be manufactured for it.
**MEASURED** = direct observation in a named capture (retail in §9; VM only
when explicitly qualified). **ASSUMED** = every unmeasured step-2 policy or
field mapping, with its conservative choice stated in §10.

Read first: [08](../architecture/08-services-ipc.md),
[M3 design](m3-ipmi-design.md), [step 1](m3-ipmi-step1.md),
[S22](s22-ipmi.md), [console results](s22-console-results.md),
[op 0x10](t2-ipmi-op10.md), [r32 diagnosis](t2-diag-r32.md),
[dmem plan](m3-dmem-design.md), `CLAUDE.md`, and the owner-supplied
**op-mol.27 mini-syscore/AV bootstrap note dated 2026-10-22**. That note is
an input to this report, not a new observation by this worker.

Orbdata is referenced, not copied into a second ABI dataset. It was read with
`git show` at [contracts/orbdata.lock](../../contracts/orbdata.lock)'s
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, in
`~/src/orbkit-dev/orbdata`. Relevant selectors:

- `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x2010]`
  and `measured/ps4/libkernel/core.json#functions.Hk7iHmGxB18` identify the
  transport stub. They do not establish its kernel arity or every op layout.
- `measured/ps4/images/libSceIpmi.sprx/kernel.json#kernel` supplies the pinned
  image's imports/call analysis; `external/ps4libdoc/known-names.json#names`
  and `external/ps4libdoc/system/common/lib/libSceIpmi.sprx.json#libraries`
  supply symbol identities. Export names are navigation aids, not measurements
  of kernel behavior. The AV executable's static copy has no separate measured
  image dataset at this pin.
- Existing implementation layouts remain referenced through
  [types.toml](../../contracts/orbis/types.toml),
  [sce_ipmi.h](../../kernel/sys/compat/sce/sce_ipmi.h) and generated
  [layout assertions](../../kernel/sys/compat/sce/sce_ipmi_layout.h).
  New static findings below do not silently amend those contracts.

Firmware was read only from `~/src/orbkit-dev/obj/ps4fw-11.00/11.00`.
`I+`, `C+`, `S+`, `H+`, `V+`, and `A+` mean image-relative virtual offsets in
libSceIpmi, libSceSysCore, SceSysCore, SceShellCore, libSceAvSetting, and
SceSysAvControl respectively, all at 11.00. For the static AV executable,
subtract `0x400000` from ELF VAs. Dynamic executable/library offsets follow
the convention in S22/r32. A reference such as `I+0x2487` expands to
`read:libSceIpmi.sprx@11.00#0x2487`.

| Expanded image | SHA256 of inspected file |
|---|---|
| libSceIpmi.sprx | `e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743` |
| libSceSysCore.sprx | `9dda941b6da2cf00744dd3377c831080ab37d14cfa53735f7ac0a25144aa4ed1` |
| SceSysCore.elf | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| SceShellCore.elf | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| SceSysAvControl.elf | `dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7` |
| libSceAvSetting.sprx | `97be2b6d5e4c95edb4d4b6e560866e4558970370297d3a5196037866309e8a38` |

Inspection used LLVM objdump, ELF dynamic symbols/relocations, and temporary
annotations resolving PLT and virtual-table calls against pinned names.
Temporary analysis is under `/private/tmp/op-ipmi-plan/`; no Sony bytes,
disassembly or decompiled implementation is included in this repository.

**Completeness boundary:** the table below exhausts the **47 distinct op
numbers** in the inspected libSceIpmi wrapper surface and AV's static copy.
It separates the measured boot prefix from conditional library paths. It is
not evidence that all 47 execute at boot. Conversely, r30–r32 stop before the
first successful service handshake; they cannot establish a complete set for
a successful original boot or exclude private operations in other modules.
There is no honest measured full-boot census yet. The proposed acceptance
trace closes that remaining gate instead of declaring imports to be calls.

## 1. Transport and operation inventory

**READ:** syscall **622**, six arguments
`(op, kid, result32*, args*, args_size, cookie)`; op numbers below are **hex**,
block sizes and offsets **decimal** unless prefixed `0x`. The syscall errno,
operation result, connect server result, and invoke method result are separate
channels. Method/context cookies are not necessarily the usual diagnostic
magic. The kernel must not translate errno into a Sony error word.

No second IPMI transport syscall was found in this library, its callers or
AV's static copy. AV's raw 622 stub is A+0x38750; its wrapper calls span
A+0x352ec..+0x36e3b and reproduce the same 47 op numbers. Sony event flags
538–546, semaphores 549–556, umtx 454, threads 432/455, kqueue/kevent
362/363, RegMgr 532, and Mbus device I/O are dependencies, not additional
IPMI multiplexer operations. In particular 557 namedobj names do not publish
622 servers.

### Per-op arguments and coverage

These are **READ wrapper layouts**, not a newly measured kernel contract.
`p` denotes a local 64-bit user pointer; `q` a u64; `w` a u32/i32.
Unlisted padding has no established semantics. All nested buffers require
checked copying. Known config and descriptor layouts are referenced above
and in [S22 §3](s22-ipmi.md#3-argument-blocks-buffers-and-objects), rather
than transcribed from orbdata. DataInfo is the input descriptor; BufferInfo
is the output descriptor with capacity and actual length.

`S1` means implemented in the current
[sce_ipmi.c](../../kernel/sys/compat/sce/sce_ipmi.c), with the restrictions
below; `missing` means explicit ENOSYS. `VM` means an entry actually occurs
in **each** r30/r31/r32, not just a wrapper being present.

| Op | Block | Argument layout / wrapper evidence | Coverage and role |
|---|---:|---|---|
| `0`, `2` | 24 | object@0, name p@8, config p@16; I+0x3ee0/+0x3fd0 | S1; VM server/client create |
| `1`, `3` | 0 | no block; I+0x3f60/+0x4050 | S1; client `3` VM; server destroy conditional |
| `4` | 16 | session object@0, config p@8; kid −1; I+0x40c0 | S1; server acceptance; not reached in these VM runs |
| `5` | 0 | no block; I+0x4140 | S1; session destruction |
| `10` | 0/64 | diagnostic record; kid is event ID, not object KID; I+0x5070 | implemented/traced; VM dispatcher startup |
| `201` | 32 | data p@0, capacity q@8, control p@16, optional p@24; I+0x41b0 | S1 optional NULL only; VM receive |
| `202` | 24 | w@0, q@8, q@16; I+0x4270 | S1 only `{1,0,0}`, B0 wake |
| `400` | 32 | data p@0, size q@8, server-result p@16, timeout p@24; I+0x42f0 | S1; VM all connects fail; see §3 |
| `212`, `222` | 4 | signed answer w@0; I+0x43f0/+0x4610; kid identifies peer client | S1; connect/disconnect replies |
| `302` | 8 | output PID p@0; I+0x4470 | S1; session peer PID |
| `303` | 0 | no block; I+0x44f0 | missing; no caller established; do not guess its effect |
| `310` | 8 | timeout p@0; I+0x4560 | S1; VM disconnected-client cleanup fails ENOTCONN |
| `320` | 48 | method w@0, input count w@4, output count w@8, DataInfo p@16, BufferInfo p@24, method-result p@32, mode w@40; I+0x46c0 | S1 mode 1 only; no VM invocation reached |
| `232` | 24 | result w@0, **buffer count w@4**, BufferInfo p@8, **mode w@16**; I+0x4790, +0x3a60/+0x3b20 | S1 mode 1 only; corrects S22's tentative parameter/count labels |
| `241` | 48 | method w@0, event index w@4, event bits q@8, input count w@16, DataInfo p@24, context-out p@32, mode w@40; I+0x4850 | missing; async submit |
| `242` | 32 | context w@0, second identifier w@4, method result w@8, descriptor count w@12, DataInfo p@16, mode w@24; I+0x4920/+0x3ac0 | missing; async completion; identifier meaning/correlation unresolved |
| `444` | 4 | context w@0; separate method/identifier travels in cookie; I+0x49f0, +0x2be2..+0x2bed | missing; dispatcher calls after async callback; not interchangeable with 242 |
| `243` | 40 | context w@0, second identifier w@4, method-result p@8, output count w@16, BufferInfo p@24, mode w@32; I+0x4a60 | missing; async result retrieval |
| `251`, `252` | 40/32 | queue index w@0, data p@8, size-out p@16, capacity q@24; blocking 251 adds timeout p@32; I+0x4b30/+0x4c00 | missing; client receive/try-receive |
| `253`, `254` | 32/24 | queue index w@0, data p@8, length q@16; blocking 253 adds timeout p@24; I+0x4cc0/+0x4d80 | missing; session send/try-send |
| `456`, `457` | 40/32 | same receive fields as 251/252; blocking 456 adds timeout p@32; I+0x4e30/+0x4f00 | missing; session receive/try-receive; producer route unresolved |
| `255` | 4 | queue index w@0; I+0x4fc0 | missing; session empty queue; direction/scope needs measurement |
| `463`, `464` | 8 each | local destination p@0; I+0x50f0/+0x5170 | missing; peer metadata / isPeerPrivileged; 464's library destination is a 32-bit word (I+0x3e72..+0x3eb4); 463 output extent unknown |
| `465` | 8 | server-object output p@0; I+0x51f0 | S1; returns server-local object, not KID |
| `466`, `467`, `468` | 8 each | userData output p@0; I+0x5270/+0x52f0/+0x5370 | S1; owner-local server/client/session data |
| `469`, `46a`, `46b` | 8 each | local destination p@0; I+0x53f0/+0x5470/+0x54f0 | missing; diagnostic getters; nested output sizes/semantics not established by outer size |
| `490`, `491` | 40/32 | index w@0, bits q@8, mode w@16, result-bits p@24; wait 490 adds timeout p@32; I+0x5570/+0x5640 | missing; connection flags wait/poll |
| `492` | 24 | index w@0, q@8, p@16; I+0x56d0; client virtual slot +0x78 → I+0x10f0 | missing; client flag operation, exact q/p semantics unknown; do not assign it to the session or invent clear/cancel behavior |
| `493` | 16 | index w@0, bits q@8; I+0x5750 | missing; session sets client-visible flags |
| `520` | 0 | no block; I+0x57d0 | S1 provisional A0/termination; not a completed disconnect |
| `271`, `372` | 8 each | output PID p@0; selector in kid; I+0x5840/+0x58c0 | missing; blocker queries; conditional SysCore/ShellCore diagnostics |
| `473` | 16 | q@0, w@8, target selector in kid; I+0x5940 | missing; exception action, not a harmless getter |
| `12d` | 4 | w@0, kid 0; I+0x59c0 | missing; start dump; conditional SysCore diagnostic path |
| `12e` | 0 | no block, kid 0; I+0x5a40 | missing; pause dump; conditional SysCore diagnostic path |

The 242 fields are identified by argument flow through the public session
method, not by a successful async capture. In particular, do not infer the
second identifier's semantics from its position. These uncontracted layouts
need independent assertions and retail replay before implementation.

### Which boot consumers require which families

**READ**, except where marked VM/RETAIL. Construction, callback and worker
paths matter more than an IPMI import. IPMI virtual tables were checked via
relocations: client +0x10/+0x80 are default/explicit-timeout connect,
+0x40/+0x58 simple/descriptor sync, +0x48/+0x60 async,
+0x50/+0x68 result, +0x30/+0x38 queue receive, +0x20/+0x28 flags.
These offsets must not be applied to unrelated C++ classes.

| Consumer / stage | Required transport path and evidence | Observation limit |
|---|---|---|
| SysCoreApp/App2 servers | S+0xd2be/+0xd378 → common create S+0xc04b; 0, 10, 201; acceptance callback S+0xc520 → session create S+0xc85a → 4/212; sync callback/reply 320/232, session PID/data getters, disconnect 310/222/5 | VM: each has eight dispatchers waiting; no acceptance callback observed. Source has multiple session slots, not one session per endpoint. |
| ShellCore's initial SysCore clients | C+0x3a0 creates App then App2 through +0x220; 2/400, failure 3; opens ordinary `SceSysCoreEventSemaphore`; first intended request C+0x38d0/+0x3928 is **0xaa120012**, one DataInfo containing a NUL-terminated string, no output buffers, separate method result; 320 mode 1 | VM: fails before 320. C+0x3cd/+0x3e4 pass client config parameter 8; public flag +0x19 is 1. |
| SceAvSettingIpc server in original AV | A+0x32e1 → +0xf6e0 → +0xf7af/+0x32860; 0, diagnostic/dispatcher startup 10/201, acceptance 4/212, callbacks/replies and cleanup. A+0xf8ac enters the dispatcher, not a replacement service | Not running in r30–r32. Firmware has the complete static IPMI wrapper surface, which does not prove every wrapper executes. |
| AvSetting clients in SysCore/ShellCore and AV consumers | V+0x90f/+0x930: 2/400 with explicit **NULL** timeout; sync descriptors, e.g. V+0x6a00; wait flags V+0x12f3..+0x13f9 use 490, mode `0x21`, repeated 10,000,000-us budgets; async methods `0x22`/`0x24` at V+0x7c48/+0x7d21 use 241; result helpers +0x7bd6/+0x7cb6 use 243 with second argument `0x21`/`0x23` | Which setting/update paths execute first after connection remains conditional. A transport-only flag implementation cannot publish AV's missing server. |
| LncService in ShellCore; SystemService clients | H+0x33b359/+0x33b438 server, +0x33b481 dispatcher. SystemService+0x6210/+0x622e creates/connects; +0x63df consumes sync `0x30013`, no input/12-byte output. Server routes through H+0x333ef0/+0x12d80/+0x337830 and session PID/appinfo; additional queue configuration at SystemService+0x61f2 | RETAIL: read-only 0x30013 succeeded with actual 12 and separate results zero. VM: ShellCore never publishes Lnc. Kernel must not answer this method itself. |
| UserService | H+0x5f25ca server; libSceUserService+0x1bee/+0x1c1d create/connect; +0x1c40 drains queue 0 via +0x1dea (**252**, 8-byte events) before creating its worker; later 251/flags/sync APIs | Initial empty-queue behavior is a boot requirement once this initializer is reached, not optional event polish. RETAIL queue subcase never ran. |
| Mbus IPMI | S+0x7f059 registers SceMbusIpc; libSceMbus+0x33a1/+0x33e1 create/default-connect, up to 50 attempts with 100-ms sleeps; config has two queues; message/notification paths need queue operations | `/dev/mbus` and `/dev/mbus_av` remain separate transports. r30–r32's third server is associated with SceMDBG0SRV, not evidence that Mbus published there. |
| AppContent/SaveData/NetCtl/NP/AppMessaging/ShellCoreUtil/SystemStateMgr | Endpoint create flows in S22 §4–5; ordinary create/connect/sync plus service-specific queue/event/async workers. SaveData passes 20-byte connect data; AppContent init has two inputs and one output; SystemService conditionally creates additional clients | Conditional expansion after ShellCore lives. Do not prescribe identical config, null connect data or constant method replies for all services. |
| audiod | orbis_audiod+0x292ea names SceSysAudioSystemIpc, +0x2934a creates its server; original AV also has its client | VM: no audiod 622 entries in these captures. Codec/compositor/proxy IPMI imports or UserService dependencies do not establish successful server startup. |
| SysCore diagnostics | Imports and call paths include blocker query 271, StartDump 12d, PauseDump 12e; ShellCore imports blocker-by-app 372 | None of those ops is present in r30–r32. They cannot be declared successful no-ops merely because they are diagnostics. |

ShellCore contains **44 static calls to IPMI::Server::create** in the inspected
image, including the S22 endpoints and other conditional services. None is a
ShellCore op-0 entry in these captures. Thus S22's endpoint list is a useful
bootstrap subset, not a claim that its eleven names exhaust ShellCore's
service inventory. The shared transport families above cover those create
sites; individual service readiness and handler methods remain userspace.

## 2. What r30–r32 actually establish

Evidence root R is `~/src/orbkit-dev/obj/s24/runs/`; run directories are
`r30-budgets`, `r31-rdup`, `r32-services`. Counts below come from explicit
`ipmi op` entries/returns in each `trace.txt`, not the duplicate generic
`fail orbis_ipmimgr_call` lines or end-of-run aggregations.

| Op / process | Entries in **each run** | Returns in **each run** |
|---|---:|---|
| SysCore `0` | 3 | success; result32 KIDs 1, 2, 3 |
| SysCore `10` | 17 | success, result32 0 |
| SysCore `201` | 17 | 17 EINTR (**4**) on harness teardown, result32 −1; no successful receive |
| ShellCore `2` | 10 | success, KIDs 4..13 |
| ShellCore `400` | 60 | **59 EAGAIN (35)**, **1 EINTR (4)**; result32 −1 |
| ShellCore `310` | 2 | **ENOTCONN (57)**, result32 −1 |
| ShellCore `3` | 7 | success, result32 0 |

There are **no entries** for 4/212, 320/232, async, queues or connection flags,
and **no IPMI ENOSYS return** in these three runs. Missing operations cannot
be identified as an encountered failure from this evidence. 201's EINTR
occurs around 62 seconds when the harness kills SysCore, not before the
client failures: r30 lines 2688 onward, r31 3079 onward, r32 3193 onward.
The remaining ShellCore connect (client 10) is interrupted at ShellCore's
death. SysCore's final snapshot still contains its sleeping dispatchers.

| Event | r30: trace line / ms | r31: trace line / ms | r32: trace line / ms |
|---|---|---|---|
| First connect, client 4 | 1094 / 4326 | 1485 / 4483 | 1600 / 5590 |
| First final SysCore connect, client 12 | 2107 / 9534 | 2500 / 9675 | 2613 / 10773 |
| Second final SysCore connect, client 13 | 2118 / 9535 | 2510 / 9676 | 2623 / 10774 |
| ShellCore SIGSEGV generated | 2128 / 9536 | 2517 / 9676 | 2631 / 10775 |

Client 11 makes 50 connect attempts, with roughly 100-ms sleeps; client 10
makes two much longer attempts. They are distinct from the two main-thread
clients immediately preceding the crash. The first chronological client 4
is adjacent to NpMgr initialization (r32 1592–1602), not the fatal SysCore
initializer. Adjacency is **INFERRED** endpoint association, not a decoded
622 name. Likewise a successful library-load return next to a connect does
not identify that connect's endpoint.

**Tracing limit:** r30/r31/r32 do **not** contain `ipmi create ... name` or
separate handshake-result records. The later harness on `t2/mbus` adds name
copying at create+8 and return TIDs/handshake values; reading that source does
not add those fields retroactively to old captures. Later r28/r29 AV captures
under R do contain named SceMbusIpc server and SceAvSettingIpc client records;
those are separate runs/configurations, not a replacement for r32's missing
fields. No new run was made here.

## 3. ShellCore's destroyed client and the first repair

### Measured failure and intended successful path

**VM + READ:** [r32 E10–E14](t2-diag-r32.md#shellcore) establishes the fatal
chain. C+0x3a0 initializes **App first, App2 second**; the two calls to
C+0x220 are at +0x3cd and +0x3e4. Each creates a client, calls default
connect at +0x2d4, and on transport error logs `app_ipc_client.cpp:116`.
C+0x2fe destroys the client, +0x306 frees its backing allocation; the stored
pointer remains. The destroy return replaces the connect error at +0x304.
With successful destruction the initializer returns zero and continues.

The main-thread op-400 failures for clients **12 then 13** are EAGAIN;
their op-3 destruction succeeds (r32 2609–2630). **INFERRED, strongly matched
by ordering, stack and two error logs:** these are the App/App2 clients.
The name itself was not recorded. The first failed fatal-initializer
operation is **connect to App**, followed by App2; no preceding IPMI invoke
is recorded. Both initial connects are expected to produce real accepted
sessions and server-result zero before C+0x433.

The first intended invoke is method **0xaa120012 through the App2 client**:
C+0x424 loads global +0xc060, the client slot of the second record starting
at +0xc050. At C+0x3928 its virtual call hits PC 0; the saved return is
+0x392b. Registers retain the method number and the freed/reused allocation
described in r32. Thus this method did **not** fail in syscall 622: the call
never entered 622. The interrupted umtx/semaphore worker is a consequence.

**READ:** I+0x710's error translation maps raw connect EAGAIN to public
`0x8002003c`; the jump-table entry for errno 35 leads to +0x759 with that
error selected. The terminal's `0x8002003c` is therefore consistent with raw
35, not evidence that the kernel returned errno 60. Returning an error
through a different result channel to evade destruction would alter the ABI.

### Three concrete step-1 gaps

1. **Default connect versus deadline — READ / INFERRED.** I+0x6c0 constructs
   a local **u32 zero timeout** at +0x6db and forwards its address through
   the explicit-timeout virtual method. C+0x2d4 uses this default overload.
   Current `ipmi_deadline()` turns zero into an already-expired absolute
   deadline; `ipmi_connect()` uses the same deadline for name lookup and
   `ipmi_await()` after queueing. An available endpoint can therefore enqueue
   then cancel before its userspace dispatcher gets scheduled. This is a
   concrete incompatibility candidate for the immediate final connects.
   **MEASURED retail update:** the default overload, whose private zero input
   is READ, returns public `0x80020003` for the absent endpoint after about
   30 ms, leaving the handshake unchanged. Raw NULL discovery remains pending
   through the observation interval. Thus zero and NULL must not be treated
   as interchangeable. **UNKNOWN:** raw zero errno/result32 and the behavior
   when an endpoint exists but acceptance is delayed. The missing-name EAGAIN
   with a finite 100-ms timeout remains separate evidence; it does not justify
   applying EAGAIN to the default-zero case.
   Capture the actual block and publication/dispatch stages before assigning
   the entire r32 failure to this candidate or changing all timeout semantics.
2. **Missing callback object — READ, definite source gap.** `ipmi_receive()`
   initializes control size/kind/KID but leaves control+16 zero. The real
   dispatcher takes its callback receiver from **control+16**: I+0x24a8
   (connect, callback +0x20), +0x2761 (descriptor sync, callback +0x10),
   +0x2bb7 (async), +0x1ec8 (disconnect), +0x1e4b (A0). The receiver is the
   server's configured handler, captured at server-config+48 (I+0x1959),
   **not** the client object or the session pointer in the payload. Step 1
   stores that handler but never returns it. Correct delivery must echo the
   opaque **server-local** handler only to that server's address space. The
   raw S22 fixture used a null handler, so its measured zero control field
   does not justify always returning zero for original servers.
3. **Nonzero connect config packing — READ, definite source gap.** The
   current connect packer places client-config parameter/flags into
   payload+`0x148/+0x14c`. I+0x222c requires the **whole u64 at +0x148 to be
   zero**, otherwise replies with rejection `0x8002000d`; at +0x248e the
   dispatcher replaces it with **session config size 0x10**. The SysCore
   clients explicitly use parameter **8** and flag **1** (C+0x279/+0x280,
   +0x3cd/+0x3e4; I+0x5a1..+0x5b2 maps public config to raw fields).
   Step 1's packing consequently takes the rejection branch, even after
   fixing timing and callback delivery. The zero-field S22 fixture could
   not distinguish these mappings. **UNKNOWN:** the retail destinations
   and meanings of nonzero client parameter/flags; unused +0x38/+0x3c is
   a hypothesis, not permission to move them there without evidence.

**DESIGN — minimum correct behavior:** let both real SysCore servers receive
the genuine connect records, call their actual handlers, create separate
server-owned sessions and answer 212. Only then return successful transport
and operation result plus their actual handshake result. Deliver App2's
first descriptor invocation to its userspace handler and return its actual
method result. This keeps the client allocation alive on the successful
path; it does not fix Sony's error-path bug or promise boot if its server
legitimately rejects the request. No kernel special case for ShellCore,
fabricated accept, retained zombie client, or invented method reply is needed.

## 4. State, concurrency and what step 1 already does

**READ:** current code already supports multiple client connections and
server-owned sessions, separate endpoints and dispatchers, queueing of
connect/sync/disconnect records, 4/212 binding, per-session PID/server/data
getters, 202/B0, and provisional 520/A0. It is not merely create/connect.
One outstanding sync request is admitted **per connection**, even when the
client requests more. Session creation is restricted to exactly one delivered
unbound connect on the current dispatcher TID. Those are explicit provisional
restrictions, not measured Sony limits.

Sync transport uses copied descriptors/data with reserved output storage;
there is no explicit timeout field in 320. Step 1 only accepts mode 1 and
emits 8041. The library also implements simple mode 0 and dispatch kinds
41/51/8051 plus async 43/53. Simple client I+0x965 supplies mode 0; simple
session reply I+0x3b52 supplies mode 0. Supporting only descriptor callbacks
does not cover the library's other overloads.

Current exec/exit detach closes incomplete calls with provisional
ECONNRESET, removes names and wakes waiters; completed replies are retained
for their active client. Delivered sync EINTR retains the request/reply and
matches a retry by logical input/output shape, not by a measured transaction
token. Queued undelivered interruption cancels. These are tested design
policies, not retail proof of idempotence/restart semantics. An abandoned
retained call makes disconnect EBUSY until destruction; a later legitimate
identical call and a retry must not silently execute twice or consume the
wrong response. This becomes more serious with several service threads.

Message queues and flag words need connection generations and ownership,
not a process-global fake readiness bit. Async needs independent submitted,
dispatched, acknowledged, completed and consumed state until 444/242 ordering
is established. Reply arrival, event publication and result consumption
must not race into data loss. No path may save another image's user buffers
for later access; result retrieval supplies fresh local pointers.

## 5. Proposed steps 2–8

These are **DESIGN**, not new contract/policy decisions. Each slice uses
**two Orbis processes** in one VM jail tree: one own server process and one
own client process, with threads and several clients inside those processes
where needed. The native launcher supplies a bounded watchdog, diagnostics
and reap; Sony code stays unchanged. Use the actual 11.00 library dispatcher
and public overloads as well as raw 622 replay. Existing raw-only tests remain
valuable but do not validate callback delivery. Record image/kernel hashes.

Every slice must preserve prior step-1 tests, include real cross-address-space
buffers and error-channel canaries, account credits through teardown, and
trace unsupported cases. Unknown operations/modes remain **ENOSYS**;
malformed known layouts use **EINVAL**, invalid local pointers **EFAULT**,
unknown/stale KIDs **ENOENT**. Other errors below are provisional unless
the cited retail fixture establishes them. Success requires the peer's actual
work and reply, never a placeholder. New ABI facts belong in orbdata first;
generated layouts must reference them.

| Step | Small implementation boundary | Two-process VM acceptance / exit criterion | Evidence gate and errors |
|---|---|---|---|
| **2 — original-library connect** | Final design in §10: pending-connect lifetime/EBUSY, owner-local handler, zero/NULL/finite discovery rules, and explicitly ASSUMED nonzero packing and acceptance waits. Keep 4/212 and descriptor sync. | Two Orbis processes exercise gated zero/finite acceptance, NULL discovery with pending destroy EBUSY, 8/1 config, server-local callbacks and descriptor sync. Host checks also cover two endpoints/eight dispatchers. Original-library/S24 acceptance remains supervisor work. | §9 supplies all available measurements; no further console experiment is authorized. Unmeasured policies are ASSUMED, with no fabricated acceptance or method reply. |
| **3 — simple sync overload** | Add mode-0 client/reply and corresponding measured simple receive kinds/packing, while retaining mode 1. | Public simple and descriptor calls on the same sessions: empty, 1/15/16/17-byte input; zero/nonzero output; separate negative method result; repeat after EFAULT/short output. An own callback models the shape of Lnc 0x30013 but computes its own answer. Real originals subsequently answer their own methods. | C3: mode-to-kind and output-size rules. EMSGSIZE is provisional for insufficient receive/excess response; no truncation-as-success. No hidden 320 deadline. |
| **4 — connection flags** | 490/491/493 for measured index/predicate/consume modes, including AvSetting's 0x21; 492 only after its semantics are established. | Client waits; server sets flags before/after entry. Verify index isolation, poll failure, finite timeout, returned bits/remaining time, simultaneous waiters and peer exit. Repeat with two sessions in these same processes. | C4: modes, index bounds, initial/reset state, 492. Until known, 492/unmeasured modes ENOSYS; timeout EAGAIN only if measured for this op. Do not reuse ordinary event-flag error rules automatically. |
| **5 — async round trip** | 241/201 async/444/242/243 as one complete transaction; descriptor mode first, simple mode only with its packing established. Connect flags supply optional completion notification. | Submit two distinct contexts, reverse completion order, retrieve through fresh output buffers, reject wrong-session context, exercise reply during callback and after 444. Event bits become visible only with the measured ready condition. EFAULT retrieval must not lose a result under the selected measured policy; disconnect/exit releases all slots. | C5: first valid public async submission, none-notifee index −1, context/second-ID/cookie and 444 semantics. EINVAL on the old S22 block is not a successful async measurement. Empty-result/full-slot errors must be measured; absent support stays ENOSYS. |
| **6 — message queues** | 253/254 → 251/252 and 255, bounded per configured queue/session; add 456/457 only with a proven producer and direction. | UserService-shaped 8-byte queue-0 initial drain; two queue indices, FIFO, full/empty, blocking wake, timeout, EFAULT and short buffer with retained head according to measured policy; two clients cannot drain one another. Confirm progress after peer exit/full queue. | C6: queue capacity units/rounding, full/empty errors, 255 scope and session-receive producer. Unknown direction remains ENOSYS rather than inventing a symmetric client send op. |
| **7 — close, death and restart semantics** | Reconcile existing 310/222, 520/A0, 202/B0, destruction and delivered-call EINTR with measured lifecycle. Basic cleanup belongs in every earlier slice; this step settles their full cross-operation matrix. | Kill/exec either peer in connect, queued/delivered sync, async and queue/flag waits; release a late reply after client EINTR; reconnect to a newly published same name without reviving old contexts. Stop dispatchers before/while receiving, check A0 handler object and server EBUSY versus disconnect completion. | C7: cancellation/results/EINTR/writeback. ECONNRESET/ECANCELED are proposals until measured. Keep old output addresses untouched after return and never replay an accepted method merely to obtain success. |
| **8 — concurrency and original-service acceptance** | Lift one-sync-per-connection or same-dispatcher session restrictions only where a measured correlation rule requires it; add needed 463/464/diagnostic getters only with exact bounded output/policy evidence. Retain explicit ENOSYS for unneeded unknown diagnostics. | Two processes, many clients/sessions/dispatchers, out-of-order replies, exhaustion plus recovery and jail isolation; no reply-by-last-thread shortcut. Then a separate original SysCore/ShellCore integration trace must show App/App2 accepted, real 0xaa120012 answered, ShellCore surviving the former crash, and its own servers publishing. Once original AV prerequisites exist, prove actual SceAvSettingIpc publication, acceptance and a legitimate response. | C8: parallel-sync correlation and metadata privilege contract. If no transaction token is established, keep EBUSY single-flight restriction documented; do not claim full original compatibility. Blocker/dump/exception ops remain ENOSYS unless specifically evidenced and scoped. |

Steps 2/3 target the current ShellCore failure. Step 2 is also required for
original AV's nonnull dispatcher handler. Flags then async are placed ahead
of the wider service queue work because AvSetting explicitly uses both.
If a new integration trace reaches UserService's initial queue drain first,
step 6's client-receive subset can move ahead of step 5; record that measured
ordering rather than assuming a universal service initialization sequence.
No later step postpones safe failure, bounded memory or peer wakeup for a
facility introduced earlier.

**Step-2 implementation order after the retail captures:**

1. Add a reference-backed **connect-in-flight** state before waiting for a
   name, not only after allocating a connection. `3` on that client returns
   **raw errno 16 / EBUSY**, preserves result32, and leaves the pending call
   intact. Clear the state when the active connect finishes or its image
   detaches; every error/copy rollback must release the reservation. This
   implements the measured case that the current code gets wrong: a missing
   name has no connection yet, but its client is nevertheless busy.
2. Return the saved **server handler** in 201 control+16 for callback-bearing
   records. Retain existing owner checks and copied session identity in the
   payload. Test a real nonnull library handler and existing finite/descriptor
   transactions. This correction is supported by READ dispatcher flow, not
   falsely attributed to an unobserved C2 receive.
3. Complete timeout/error behavior and nonzero packing **before calling step
   2 compatible with SysCore/ShellCore**. A default absent-name client must
   expose public `0x80020003`, not the EAGAIN→`0x8002003c` path seen in r32.
   However raw ENOENT and raw ESRCH can both map to that public error (READ
   I+0x795 and +0x79c), so do not freeze its raw channel before revised C1
   case 3. Preserve measured finite absent-name EAGAIN and model NULL as
   interruptible discovery waiting without an invented deadline. Available
   endpoint acceptance with zero, timeout writeback, and the destinations of
   8/1 await the missing C1/C2 records. Neither returning success before 212
   nor zeroing the offending fields is an acceptable way around those gates.

The first slice therefore repairs existing **3/201/400 lifecycle and
dispatch identity**, rather than implementing async, queues, session flags,
new methods or Sony services. It does not on its own establish the successful
8/1 handshake needed to retain ShellCore's client. No kernel change is made
in this research/probe revision.

Host checks for each implementation slice should compile production C with
the existing lock/copy/CV doubles; use the existing
`tests/orbis/test_ipmi.py` and guest runner/oracle. Meaningful tests are
behavioral (real callback, actual reply, isolation, deadlines, rollback),
not assertions that merely mirror the new switch cases. Run contract checks
when contracts change and the VM IPMI group for the affected two-process
matrix. Original boot is an additional acceptance run, not a replacement
for transport oracles.

### Required VM instrumentation for step 2 and acceptance

Reuse the later `t2/mbus` harness's create-name and return-TID logging in a
future authorized implementation run. Extend bounded logging to include
create config size/known fields, op-400 data size, timeout **pointer and
pointed-to value before/after**, server result and all result channels.
Correlate by `(pid, tid, call)`; associate returned KIDs with names and image
generations. At receive/reply capture control kind/KID/handler, sizes,
session creation/binding and 212 answer. Kernel trace points should distinguish
name found, request enqueued, delivered, accepted/rejected and timed out,
plus domain identity without exposing host pointers. This separates wrong
name/domain, deadline expiry, malformed record and genuine handler rejection.
Capture config at the syscall boundary; a nearby namedobj string is not it.

## 6. Console measurements needed (owner only; none executed here)

Keep the firmware, host process/auth context, hashes, raw carry/errno,
result32, handshake/method result, actual lengths, guards, elapsed monotonic
time and timeout writebacks. Existing captures were in an elevated GoldHEN
host; they do not prove ordinary-title permissions. Record each subcase
independently so an early failure does not erase the rest.

Read-only **Sony-service** probes and active **own-endpoint** experiments
are different scopes. The latter create/change only observer-owned IPMI
objects and buffers; they are not literally zero-write probes. Existing
S22 own-endpoint tests can obtain these transport measurements without
changing Sony services or opening AV/Mbus devices. There is no instruction
here to connect automatically, restart services, issue unknown getters or
mutate service methods.

| ID | Needed observation | Existing starting point / boundary |
|---|---|---|
| **C1, first** | Default public connect and raw 400 with NULL, pointer-to-zero, small finite budgets; own endpoint absent, published with dispatcher asleep, then delayed acceptance/rejection. Separate discovery from handshake timing, preserve error channels and remaining time. | Partial retail result and full rerun in §8 (sixteen non-NULL cases); NULL cases are deferred because destruction is not cancellation. No Sony-service connection is authorized for this round. |
| **C2, first** | Full create config and connect 201 record with parameter/flag values matching SysCore (8/1), plus one field varied at a time; nonnull server handler and distinct server/session object/userData sentinels. Capture control+16 for all kinds. | The capture in §8 has only baseline client configs and server config before op 0. Server-create return, all 201 records and cases 2–4 remain missing; do not move parameter/flags into guessed slots. |
| **C3** | Public simple versus descriptor sync/reply, mode 0/1, receive kinds and exact lengths/capacities; missing one-descriptor 0/1/15/16-byte capture; oversize/exact-fit admission. | `s22_ipmi_all` sync portion; keep the documented capture gap rather than reconstruct it. |
| **C4** | 490/491/493 and public wrapper corresponding to 492; index bounds/config parameter relationship, wait modes including 0x21, set-before-wait, consume/reset, timeout and disconnect. | `s22_ipmi_flags` did not run in the supplied round. These flags are distinct from SceBootStatusFlags/SceAvSettingEvf and the ordinary EVF experiments. |
| **C5** | One successful async public invocation before a matrix; no-notifee defaults, valid notification index/bits, context and second identifier, 201 bytes, 444 before/after 242, 243 pending/ready/consumed, cancellation and limits. | `s22_ipmi_async`/`s22_ipmi_all`: prior 241 used index 0/bits 0 and got EINVAL; I+0xcf8 supplies **−1** for no notifee. This is a candidate correction, not proof that −1 alone fixes the test. |
| **C6** | Own queue empty/full/short-buffer/fault, capacity versus payload, queue index isolation, send/receive timeouts, 255 and 456/457 roles. | `s22_ipmi_queue` did not run; do not try service queues or guess a missing send syscall to make it pass. |
| **C7** | Accepted/rejected handshake, orderly disconnect, A0 after 520, release condition for destroy-server, signals before/after delivery and late replies; creator exit/exec from two processes. | `s22_ipmi_handshake`, `s22_ipmi_recreate`, `s22_ipmi_wake`; existing A0/EBUSY capture is incomplete. Two threads do not prove cross-process lifecycle. |
| **C8** | Two clients/sessions and several dispatchers, then two concurrent sync calls on one connection; correlate exact reply fields/cookie/TID and out-of-order completion. Validate permitted metadata sizes and errors before querying 463/464/469–46b. | Extend the own-endpoint experiment in separate stages. Do not infer privilege bits from UID 0/GoldHEN or issue dump/raise operations. |

The owner-supplied mini/AV flag and holder snapshots already establish
settled object/device presence with their stated layout qualifications.
Repeating those read-only snapshots cannot reveal the 622 connect record,
callback identity or async correlation. A read-only service query also does
not prove the ABI of mutating AV methods. Prefer observer-owned transport
experiments for those questions.

## 7. Risks, external prerequisites and remaining gates

- **Original AV publication is an external dependency.** The op-mol.27 READ
  finding is a **server** in SceSysAvControl, not merely another client in
  SysCore. Mini creates SceBootStatusFlags at zero, launches AV before normal
  mounts/SysCore, and passes AV fds 3/4 and SysCore fd 3. AV's core attempts
  `/dev/mbus_av`, then `/dev/hdmi`; missing HDMI returns before server create.
  The outer worker can still set boot bit 0x400 after core failure. Neither
  0x400 nor settled retail 0x7fffde proves endpoint readiness. Do not seed
  those completion bits or publish an ersatz AV server in the kernel.
- **Bootstrapping mini/AV is not supplied by IPMI.** Static ET_EXEC
  classification/entry/CRT, credentials/budgets, named object sharing, rdup,
  real storage/mount contracts, registry events (filter −19), shared memory,
  HDMI/scanin/display/audio/DCE dependencies remain separate gates. Original
  AV without its inherited sockets and devices is not a valid server test.
  Its full normal path need not wait for audiod's independent boot-bit worker.
- **r32 is a truncated prefix.** Endpoint strings/timeouts were not captured;
  name/domain mismatch and publication lifetime must still be excluded.
  Fixing the three READ gaps may expose legitimate rejection or further
  userspace failures. It does not prove all 47 ops are boot requirements or
  that IPMI alone completes T2. The codec proxy failures diagnosed in r32
  are separate device/CPU dependencies.
- **Authorization and metadata remain partial.** 463 output extent and
  464's privilege decision require evidence, never an always-true answer.
  Handlers, session objects and userData are opaque addresses returned only
  to their owner image. PID reuse, guessed foreign KIDs, jail-tree isolation
  and privileged diagnostic targeting must not bypass existing ownership.
- **Correlation/lifetime remain partial.** Same-TID session creation,
  one-sync-per-connection, retry-by-logical-bytes, coalesced wakes, A0 close
  behavior and errno choices are OpenProspero designs. More dispatchers do
  not prove a reply correlation scheme. Fork/rfork must not inherit a usable
  foreign image's KIDs; a common jail domain permits discovery, not ownership.
- **Resource and copy races grow with new families.** Reserve bounded async
  results/queue storage before publication; keep reply/control credit when
  saturated. Copyout failure, timeout, cancellation and exec must each release
  or retain exactly the measured object/message/result, without late writes
  into old VM addresses, unbounded sleepers or leaked jail/domain references.
- **Unmeasured diagnostics remain visible errors.** 10 is already traced
  with its bounded record. StartDump/PauseDump, exception actions and blocker
  queries are neither boot readiness nor permission for no-op success. Keep
  ENOSYS and traces until an encountered path and its semantics justify work.

Local validation for the initial research delivery: re-counted all three trace
inventories, checked key caller/virtual-table flows against the inspected
images and pinned names, and ran whitespace/link checks on this document.
No implementation tests, payload builds, kernel build or new runtime
measurement are claimed. That initial research delivery changed only this
document (subsequently committed by the supervisor as `ff8b60f`).

## 8. C1/C2 payload delivery and reading the output

2026-10-22 follow-up, owner-authorized **own-endpoint** measurements only.
Sources are [t2_ipmi_c1.c](../../tests/experiments/t2_ipmi_c1.c),
[t2_ipmi_c2.c](../../tests/experiments/t2_ipmi_c2.c), and shared
[t2_ipmi_probe.h](../../tests/experiments/t2_ipmi_probe.h). This revision is
**BUILD/READ only; neither payload was executed by this worker**. No kernel,
contract or FreeBSD source changes, deployment, Beads operation or commit.

### First captures and historical rerun instructions (superseded by §9)

Full owner-supplied captures are under
`~/src/orbkit-dev/logs/console-2026-10-22/`, named
`2026-10-22-t2_ipmi_c1.log` and `2026-10-22-t2_ipmi_c2.log`.

- **C1:** case 1's public default connect to an absent name returned
  `0x80020003`, TLS errno snapshot 3, unchanged handshake, about 30,600 us;
  client destruction completed. Case 2's raw NULL connect remained pending
  through the approximately 727-ms observation interval; destroying that
  client returned raw errno **16 / EBUSY**, result32 −1. The host then ended
  abnormally. Destruction is not cancellation; neither later cases nor clean
  process teardown were established.
- **C2:** case 1 created its client and printed baseline configs. Server
  creation with `OpT2Ipc...` raised a fatal IPMI manager exception: this host's
  system-process names must start with **`Sce`**. No server-create return,
  successful 201 record or 8/1 result was captured.

The historical next step was to rerun C2 then C1. Those reruns are now
captured in §9, and the owner has stopped console work. Both now construct only fresh `SceOpT2` names with a run nonce
and case suffix (21 characters). The shared helper checks that prefix before
issuing either create. These names belong exclusively to the experiment.
C1's optional `-DT2_IPMI_C1_LAST_CASE=5` build isolates the four absent-name
cases; the default is **20**, covering all sixteen non-NULL cases below.
No `.expected` fixtures can be inferred from the partial captures.

Both payloads require PS4 11.00 and the designated GoldHEN experiment host.
They create, connect and destroy only their own IPMI objects within that
process. All mutable state, object identities, buffers, thread handles and
resolved function pointers live on the invocation's stack. Receiver code
never follows a received pointer or calls the opaque handler marker.

### C1: matrix and public-method boundary

`case.begin` supplies ID, state, mode and exact owned name. IDs remain
`state * 5 + mode + 1`; each executed case owns fresh KIDs.

| State | IDs | Behavior |
|---|---|---|
| 0 | 1–5 | Endpoint absent; no server is created. |
| 1 | 6–10 | Server published; receiver gated before 201 until at least 100 ms after the controller observes client entry, then accepts. `receive.release` records time and whether connect already returned. |
| 2 | 11–15 | Receiver immediately available; after receiving the connect record it delays 100 ms, creates a session and replies 212 with zero. |
| 3 | 16–20 | Same receive/delay arrangement, then 212 with **−7**, without session creation. |

| Mode | Connect form |
|---|---|
| 0 | Real default libSceIpmi `ClientImpl::connect(data,size,result*)`; its implementation supplies a private pointer to u32 zero. |
| 1 | **Deferred** raw NULL timeout: IDs **2/7/12/17** print `case.defer` and create no objects. No bounded cancellation has been measured. |
| 2 | Raw 400 with pointer to **u32 zero**. |
| 3 | Raw 400 with **20,000-us** budget. |
| 4 | Raw 400 with **200,000-us** budget. |

C1 takes one raw-594 loader reference to libSceIpmi and resolves its real
ClientImpl constructor, default connect and non-deleting D1 destructor via
`ps4abi_call`. Raw loading relocates the library without a module-start call.
For mode 0, the constructor supplies the genuine virtual table; raw op 2
publishes that object and its returned KID is installed at object+8. This
exercises the public **connect implementation**, without asserting public
`Client::create` initialization or error-cleanup behavior. After worker join
and successful raw destruction, object+8 is reset to −1 before D1. The owned
loader reference is released via 595 after all selected cases. Unavailable
exports yield per-case SKIP/anomaly records; raw cases still proceed.

`public.end` reports public return code, an `__error()` TLS snapshot and
`raw_observable 0`. It cannot expose internal carry/result32 or the library's
private timeout writeback. The pre-call errno sentinel is `0x5a5a`; the
snapshot need not be the errno of the final internal syscall. The public
case's printed observer timeout storage is unused. Compare the separate raw
zero case without conflating public error mapping and raw errno.

### C2: configs, records and identities

C2 independently runs Gray order **(parameter,flag) = (0,0), (8,0), (8,1),
(0,1)**: one field changes between adjacent cases. Raw client config fields
are **0x140/0x144**; case 3 supplies the SysCore **8/1** values. Other config
fields are constant; names, KIDs and local addresses may differ. Each case
uses state 1's 100-ms receive gate and a finite **1,000,000-us** connect budget.

Every create prints the full config before/after: server **56 bytes**, client
**336 bytes**, session **16 bytes** if attempted. The server's nonnull handler
is a distinct local marker, never invoked by the raw receiver. This measures
an echoed identity; it does not establish a public callback execution.

| Identity | Comparison |
|---|---|
| Server object | `create kind server ... object`; compare getter 465 on its session. |
| Server handler | `create kind server ... handler`; compare control+16 independently of server object. |
| Session object | `session.create object`; compare disconnect payload+0. |
| Server userData | `0x5352565553455231`; getter 466. |
| Client userData | `0x434c495553455231`; getter 467. |
| Session userData | `0x5345535553455231`; session config+8 and getter 468. |

For **every successful 201 in C2**, the receiver immediately copies the full
256-byte control and 1,024-byte payload windows before acting on the record.
It replies promptly; after both workers join and objects are destroyed,
`receive.snapshot INDEX kind ... kid ... t ...` introduces each saved record,
followed by the two windows in 32-byte offset-labeled chunks. This moves slow
serial hex output out of the handshake and disconnect deadlines. Up to four
records are retained (connect, disconnect, own wake and a spare); exhausting
the receive limit without an orderly stop marks an anomaly. Buffers start A5
with outer canaries; unchanged tails do not establish write boundaries.

Select snapshot **kind 1** to compare connect payloads. Inspect **+0x38/+0x3c,
+0x148..+0x14f**, queue fields, length at **+0x150**, and **control+16** across
all four cases. Do not assign 8/1 to guessed slots. Getters 465/468 are issued
after reply publication, before disconnect; only successful getters can
corroborate identities. C2 marks a missing receive or an unsuccessful handshake
as an anomaly rather than reporting an empty config measurement as complete.

### Result channels, bounded waits and cleanup

Every raw operation prints `raw.begin`/`raw.end` with a unique run-wide
sequence and case ID. Begin gives role **0 controller / 1 client / 2 receiver**,
op, KID, pointers, size, cookie and relative time. End gives RAX, carry, errno
(**RAX only when carry is set**), result32, syscall duration and guard status.
`connect.before`/`connect.after` preserve handshake sentinel/result and explicit
timeout input/writeback. Sentinel **0xa5a5a5a5** means unchanged storage.
Transport success with handshake −7 differs from a transport error. Require
the **212 return**, not just `reply.before`, to establish acceptance/rejection.
Failed session creation records an experimental −7 fallback rejection.

Compare connect duration with `receive.release`, `receive`, and `reply.before`.
Snapshot `t` retains the receive timestamp even though the dump appears later.
A userspace entry flag or sleep does not prove when the kernel queued/slept.
Finite connect may expire before delayed acceptance; later 4/212 errors remain
independent observations. The probe does not retry connect.

Every cleanup path releases the receive gate and waits for its connect worker
to finish: the immutable input budget plus **500 ms**, or **1.5 s** for
zero/default. It never reads timeout writeback while the worker can change it.
NULL calls are deferred, and the worker also refuses them defensively. Client
join **always precedes op 3**. No destroy-to-cancel path exists.

With the receiver alive, cleanup allows up to **200 ms** for a late reply,
queries C2 session identities, then tries orderly 310 with **500,000 us**.
This is also attempted after a failed connect to close a late acceptance;
ENOTCONN then remains a cleanup observation. A disconnect error on an accepted
connection marks an anomaly. Cleanup sets receiver stop, sends owned-server
202 wake if the receiver is still active, joins it, and attempts **all three**
destroys in order **5/3/1**. No server thread means no unnecessary wake.
Only the matching owned client KID and recognized kinds are answered.
Recoverable setup errors still clean up and advance to the next fresh case.

Joins have a one-second absolute realtime limit. A watchdog checks monotonic
time without logging: outstanding calls have a **2-s** ceiling and joins a
**1.5-s** ceiling. Matrix watchdogs are **45 s C1 / 40 s C2**; exp-host comments
request **55 s / 50 s**, both below 60 s. These are configured bounds, **not a
new retail timing result**. Broken guards, failed joins/destruction or a call
that violates its bound request `_exit(1)` in this same host and invalidate
the run. The old pending-NULL capture did not prove exit completed; no deferred
NULL case relies on that fallback. No clean completion is claimed on that path.

Require **16** matching C1 `case.begin`/`case.end ... cleanup 1` pairs, four
`case.defer` records (2/7/12/17), and
`matrix.end last_case 20 executed 16 deferred 4 incomplete 0`. The optional
absent-only build requires IDs **1/3/4/5**, defer **2**, and
`last_case 5 executed 4 deferred 1 incomplete 0`. C2 requires **four** matching
pairs, successful connect snapshots/handshakes for each, and
`matrix.end cases 4 incomplete 0`. Retain SKIP/anomaly records and missing tails
as incomplete evidence. `run.end` alone is insufficient; deferral is an
explicit scope limit, not a NULL-timeout result.

Both payloads were rebuilt with `tests/orbis/build.py`'s `build_payload` and
`check_payload`, pinned LLVM **22.1.8**, the ps4-abi-console-run runtime and
`-Wall -Wextra -Werror`. ELF checks passed: entry **zero**, **no relocations**,
**no allocated writable sections**; only `.text`/`.rodata` contain allocated
bytes. Artifacts: `/private/tmp/op-ipmi-c1c2/t2_ipmi_c1.elf` and
`/private/tmp/op-ipmi-c1c2/t2_ipmi_c2.elf`. Clang static analysis reported no
findings. No payload execution or console contact was performed.


## 9. MEASURED — all four supplied captures; console work closed

Evidence root **L** is `~/src/orbkit-dev/logs/console-2026-10-22/`.
Names below expand to `L/2026-10-22-t2_ipmi_<name>.log`; line numbers are
one-based. These are measurements in the GoldHEN host **SceSpZeroConf**, not
in ShellCore, a normal title, or OpenProspero. Serial timestamps batch output;
probe-relative `t` and `us` are the useful timing observations. Successful
raw operations below have RAX/carry/errno **0/0/0**; result32 is the KID for
create and zero for successful destroys/getters. Every returned raw call
prints `guards 1`. An entered call with no return establishes no output.

### MEASURED — C1 first run (`c1`, lines 508–540, 542–570)

- Firmware query succeeds, version `0x11008001`. Watchdog/worker creation
  succeeds. Raw 594 succeeds with loader handle **64**; constructor/default
  connect/D1 resolve through handle **34** at `0x800354260`,
  `0x8003546c0`, `0x800354290`. These exports were available; that does not
  establish successful public factory initialization or module-start.
- Case 1: absent `OpT2Ipc000d7bae066f01`, config parameter/flag **0/0**,
  client object `0x7ecb535c0`, userData `0x434c495553455231`, null handler.
  Op 2 returns KID **0xe595** in **26 us**. Public default connect returns
  **0x80020003**, TLS errno snapshot **3**, handshake remains
  **0xa5a5a5a5**; observer timeout zero is unused. Reported duration
  **30,600 us**, `t=56093→86691`, includes wrapper/logging overhead;
  internal syscall/result32/private timeout are unobservable. Join succeeds;
  op 3 returns success/result32 zero in **19 us**. Case 1 cleanup completes,
  with received/accepted/cancelled/anomaly all zero.
- Case 2: absent `OpT2Ipc000d7bae066f02`, same object/config/userData.
  Op 2 returns KID **0x576** in **17 us**. Raw 400 begins with NULL timeout,
  unchanged handshake at **t=71555**; no return is captured. Controller tries
  op 3 at **t=727491**, about **655,936 us after raw entry**, not a measured
  727-ms syscall duration. Manager logs `destroyClient(0x576)`,
  `sessionKid(0xffffffff) flags=0x02010001`. Destroy returns **RAX 16,
  carry 1, errno 16 (EBUSY), result32 −1**, **11,687 us**, intact guards.
  This did not cancel or remove the pending connect; there is no successful
  later destruction/join/400 return/matrix completion.
- **Fatal tail correction:** this particular file prints **signal 12
  (SIGSYS)** on **GoldHENLoader**, TID **103763**, PID **198**, PC
  **libkernel_sys+0x342c**, after that failed cancellation. It contains no
  `0xa0020320` exception or `_ipmimgrRaiseException` record. **READ:** the
  old helper's unsuccessful cancellation fallback calls `_exit(1)`;
  **ASSUMED:** SIGSYS is on that fallback path. The capture alone does not
  decode the offending syscall or establish that process exit completed.
  It would be incorrect to label this a measured manager fatal exception.

### MEASURED — C2 first run (`c2`, lines 10–51)

- Firmware succeeds with `0x11008001`; watchdog creation succeeds. Only
  case 1, parameter/flag **0/0**, begins. Client object `0x7eed975d8`,
  name **OpT2Ipc0007e6c5d19f01**, userData `0x434c495553455231`.
  Op 2 returns KID **0x2198** in **19 us**. Its full **336-byte** config
  is unchanged after create: size `0x150`, sync count **1**, sync input/output
  **256/256**, async count/input/output **0/0/0**, queue count **0**, all
  queue sizes zero, parameter/flag **0/0**, userData as printed; padding zero.
- Server input config: size **56**, input/output **1024/1024**, flags
  **{0,1,0}**, zero padding, userData **0x5352565553455231**, handler
  **0x7eed977f8**, server object **0x7eed974c8**. These are input bytes,
  not an accepted server config or receive output.
- **Trigger:** raw op **0**, sequence **2**, on GoldHENLoader with that
  non-`Sce` server name. Manager explicitly logs **Bug #140942**:
  `IPMI server name created by the system process must be given "Sce" prefix.`
  It raises **0xa0020320 (SYSTEM_INTERNAL_SERVICE_CALL_FATAL)**,
  **opt32=0x00000003, opt64=0**, TID **103773**, PID **203**.
  No server-create return, connect, receive, session or later case exists.

### MEASURED — C1 second run (`c1-run2`, lines 37–119)

Firmware, loader handle and the three resolved addresses match first C1;
watchdog/worker creates and completed joins succeed. Matrix announces last
case 20 and NULL deferral. Cases 1/3/4/5 complete cleanup with zero received,
accepted, snapshots and anomalies; case **2 is explicitly deferred**, with
no objects. All executed cases use parameter/flag **0/0** and client object
**0x7eedba198**, userData **0x434c495553455231**. Their names are
`SceOpT20007e766f584` plus the two-digit case suffix.

| MEASURED case | Create KID / raw us | Connect result and timing | Destroy raw us |
|---|---|---|---|
| 1, absent/default | `0x43d4` / 24 | Public `0x80020003`, TLS errno snapshot 3; 29,273 us, `t=53053→82324`; raw channels unobservable | 15 |
| 3, absent/raw zero | `0x8154` / 23 | RAX **3**, carry **1**, errno **3/ESRCH**, result32 **−1**, raw **36 us**; outer 45,388 us | 14 |
| 4, absent/raw 20,000 us | `0x83d4` / 23 | RAX **35**, carry **1**, errno **35/EAGAIN**, result32 **−1**, raw **19,211 us**; outer 64,831 us | 20 |
| 5, absent/raw 200,000 us | `0xc154` / 17 | RAX **35**, carry **1**, errno **35/EAGAIN**, result32 **−1**, raw **199,508 us**; outer 246,123 us | 21 |
| 6, published/default | `0xc3d4` / 19 | Public call enters, **no return before fatal** | none |

For all four completed connects the handshake stays **0xa5a5a5a5**;
raw zero's timeout remains **0** and both finite timeouts become **0**.
Default's printed observer storage is unused. Destruction succeeds with
result32 zero. Thus raw zero discovery is immediate ESRCH, not EAGAIN or
a guessed 30-ms delay; the longer public duration is not a kernel deadline.

Case 6 publishes same-name server **0xa317** successfully in **44 us**,
server object **0x7eedba088**, userData **0x5352565553455231**, null handler.
Default connect entry is **t=106974**. Receive gate releases at **t=227933**
with **client_done 0**: pending about **120,959 us after public entry**.
Raw **201**, sequence **14**, starts at **t=234907**.
**Trigger:** that receive raises **0xa0020320**, **opt32=0x02010009,
opt64=0x400**, on **OpT2IpcReceive**, TID **103804**, PID **205**.
There is no 201 return or public connect return, 4/212, record snapshot,
late-acceptance/rejection result, or matrix end. Cases 7–20 are unmeasured.

### MEASURED — C2 second run (`c2-run2`, lines 66–122)

Firmware succeeds with `0x11008001`; watchdog and both workers are created
successfully. Only case 1, parameter/flag **0/0**, executes. Name is
**SceOpT200071ca49e8b01**. Client object **0x7ee5861b0**, KID **0x4150**
(op 2, **18 us**), with the same full unchanged baseline config as first C2.
Server object **0x7ee5860a0**, handler **0x7ee5863d0**, KID **0xa577**
(op 0, **44 us**); full 56-byte config before/after is identical to the
first C2 input except that local handler address. Getters **466/467**
succeed, result32 zero, **5/4 us**, returning respectively
**0x5352565553455231 / 0x434c495553455231**.

Raw 400 sequence **5** starts at **t=494353**, with **1,000,000-us** timeout
and handshake sentinel **0xa5a5a5a5**. Receive releases at **t=592502**,
**client_done 0**, about **98,149 us** later. Raw 201 sequence **6** starts
at **t=599583**, about **105,230 us after connect entry**.
**Trigger:** receive raises **0xa0020320**, **opt32=0x02010009,
opt64=0x400**, on **OpT2IpcReceive**, TID **103793**, PID **204**.
No 201/400 return, record window, session creation, 212, 465/468 getter,
disconnect, cleanup or subsequent **8/0, 8/1, 0/1** case is captured.
No callback identity or nonzero packing was measured in either C2 run.

### What the manager failures establish about this caller

**MEASURED:** the manager classifies this elevated host as a **system
process** and enforces `Sce` on **server creation**, even though op 2 accepted
non-`Sce` client names. It can terminate the test process for a manager rule
violation instead of returning an ordinary errno. GoldHEN elevation and own
objects do not exempt the caller. Prefix-correct creation, stored userData
and getters are permitted; they do not establish that a receive is valid.
Pending client destruction is a separate observable EBUSY rule, not a
cancellation primitive or proof of a fatal manager action in first C1.

**MEASURED:** both reruns fail on 201 with identical options, before exposing
a record, with null and nonnull handlers respectively. **READ:** the probe
advertises **1024** receive bytes against **1024/1024** server capacities;
the real library allocates `max(input,output)+0x100` scratch. **ASSUMED:**
the receive fatal may enforce that larger envelope; `opt64=0x400` equals
the supplied capacity but its meaning/reason **9** is undecoded. Neither a
blanket ban on same-process peers, a required credential/capability, nor a
new general authorization rule follows from these options. Do not implement
a guessed privilege bypass, prefix-based process classification, or Sony
fatal signals in OpenProspero. Existing owner/jail checks remain enforced.

## 10. Final step-2 design (console measurements closed)

**READ:** callback receiver is control+16, from server-config+48; connect,
descriptor sync, disconnect and A0 all use it. It belongs exclusively to the
receiving server image. Return that opaque identity, never the client object,
session object, userData or a dereferenced peer pointer. B0 carries no callback
and keeps its step-1 zero identity. This repairs a definite source mismatch.

**READ:** the dispatcher rejects nonzero u64 at payload+**0x148**, then writes
session config size **0x10** there before calling its handler. The queue
count/sizes and data length remain at **0x40/0x48/0x150**, data at **0x154**.
The READ diagnostic label for +**0x38** is `numEventFlag` (I+0x23d5);
+**0x148** is labelled `memorySize` (I+0x2459); +0x3c is not decoded.
SysCore's public clients supply parameter **8**, flag **1**.
**ASSUMED:** put the raw parameter at **0x38**, raw flags at **0x3c**,
preserve both values, leave +**0x148..0x14f zero**. This is the conservative
source-compatible packing hypothesis, not a retail layout amendment.
Do not invent flag side effects or implement event flags/queues in this slice.
Keep measured zero-config framing, no config size/userData/client addresses,
and all existing checked copies/admission limits. Contracts are unchanged.

| Connect phase | Final policy / evidence |
|---|---|
| Non-NULL u32 zero, absent name | **MEASURED:** immediate **ESRCH**, result32 **−1**, handshake unchanged, timeout zero. No timed sleep or queued phantom record. |
| NULL, absent name | **MEASURED:** can remain pending; destroy gets **EBUSY/result32 −1**. **ASSUMED:** wait interruptibly until publication or teardown, without an invented cancellation deadline. |
| Finite, absent name | **MEASURED:** **EAGAIN/result32 −1**, exhausted timeout becomes zero, handshake unchanged. Use one monotonic deadline, immune to spurious wakes. |
| Zero, published name | **MEASURED:** public default remained pending through the receive gate. **ASSUMED:** zero limits discovery only; await the actual 212 interruptibly without a deadline. This keeps the default overload usable with a scheduled dispatcher. No success before acceptance. |
| NULL, published name | **ASSUMED:** await actual 212 interruptibly without deadline, using the same peer lifetime as discovery. |
| Finite, published name | **MEASURED:** still pending after about 98 ms in C2's 1-s case. **ASSUMED:** the original budget covers lookup, enqueue and acceptance; success writes remaining microseconds, expiry EAGAIN writes zero/−1 and cancels/closes the pending request. Late 4/212 cannot accept an expired connection. |
| 212 zero/nonzero | **READ + step-1 evidence:** require the server's real session/answer. **ASSUMED:** preserve current rejection, copy-fault and teardown policy: nonzero server result is transport success with that separate result; no fake accept, error-channel substitution or invented service response. |

**ASSUMED:** explicitly reserve one in-flight connect on the client from
lookup through final copyout, including unlocked allocation/copy intervals.
Concurrent connect returns EBUSY (existing policy); op 3 returns the measured
EBUSY/−1 without cancellation, removal or success writeback. Release the
reservation on every returned error and success. Recheck under the domain
mutex after destroy's unlocked copyout so a racing connect cannot be removed.
Image detach still closes/wakes pending work; active references keep objects
alive. Keep the step-1 result policy for errors other than the measured
connect ESRCH/EAGAIN and pending destroy EBUSY; faults return EFAULT.
No claim is made about retail EINTR/retry semantics, finite acceptance
writeback, or exact credit/error boundaries.

**ASSUMED scope:** retain same-dispatcher unambiguous 4 binding, one active
sync per connection, copied descriptors, immutable completed replies,
owner-local getters, 202/B0, 520/A0 and jail-tree isolation. All step-1 tests
remain. Unimplemented operations and modes remain visible ENOSYS. Receive
buffer failure policy stays step 1; VM fixtures provide a generous scratch
envelope and do not reproduce the retail fatal path. No process-name or
service-method special cases are added. The intended r32 fix is real App/App2
acceptance followed by App2 method **0xaa120012** without freeing the client.
No T2 boot or ShellCore survival is claimed without the original-service run.

## Implementation

Production changes are in `kernel/sys/compat/sce/sce_ipmi.c`: reserve pending
connects across discovery/acceptance/copyout; reject pending op 3 with measured
EBUSY/−1; apply the table's timeout/result channels; echo the server handler
for connect/sync/disconnect/A0; pack nonzero parameter/flags according to the
explicit hypothesis above. Kernel code never invokes a user callback.

Host tests execute the production C with checked locking/copy doubles and
allocation accounting. They retain step-1 byte-window, descriptor, teardown,
retry, jail and fault tests, and add measured error channels, NULL destruction
without cancellation, zero delayed acceptance/rejection, finite expiry with
stale late reply, busy through handshake copyout, nonzero 8/1 packing and
callback identity, plus **two endpoints/eight dispatcher threads** in one
server image. The eight-dispatcher case is host execution, not a VM result.

Guest changes extend the existing **two independently exec'd Orbis processes**
in `tests/orbis/images/ipmi_{client,server}.c`, shared `ipmi_test.h` and
`ipmi_guest.py`. Modes `step2-zero`, `step2-null`, `step2-finite` gate receive
and acceptance separately, use 8/1 config and a nonnull local callback object,
check the zero session-config slot and invoke that object's callback for all
13 connect/sync/disconnect records, then run the existing descriptor matrix.
NULL's separate client thread attempts destroy while the main connect sleeps
before publication; the server subsequently accepts naturally. The launcher
bounds waits, kills/reaps on failure, and the oracle requires all new markers,
exact record counts and both process statuses. These are own raw-622 fixtures;
they do not execute the original libSceIpmi dispatcher or prove retail policy.

Validation (2026-10-22, **HOST/VM**, never new retail evidence):

- `python3 -m unittest discover -s tests/orbis -p 'test_*.py'`: **446 tests,
  four skipped, passed**. Focused production-IPMI/runner suite: **40 passed**.
- `python3 -m unittest discover -s tools/contracts -p 'test_*.py'`: **98
  passed**. `python3 tools/contracts/contracts.py check`: **passed**, 365
  syscalls/28 structs at the existing orbdata/orbsdk/FreeBSD pins. Existing
  unrelated Python ResourceWarnings do not fail these suites.
- All **32 module translation units** compiled/relocatable-linked using the
  actual FreeBSD module compile command and warning flags, including
  `-Werror -Wall -Wstrict-prototypes -Wmissing-prototypes -Wpointer-arith
  -Wcast-qual -Wundef -Wmissing-include-dirs -Wswitch` and the kernel's own
  existing exceptions. No blanket warning suppression was added. Production
  IPMI also passed with **INVARIANTS/INVARIANT_SUPPORT/WITNESS** defined.
  The build reads the shared FreeBSD source/headers without modifying them;
  objects/module/logs are in `/private/tmp/t2-ipmi-kernel/`.
- Both guest images built with pinned **LLVM 22.1.8**, `-Wall -Wextra
  -Werror`. A cloned existing image stage under `/private/tmp` supplied the
  base kernel/world; only the newly compiled module, guest images and current
  command table were overlaid there. Shared source, build objects and image
  stage were not edited.
- **VM:** `IMAGE=/private/tmp/t2-ipmi-vm/openprospero.raw python3
  tests/orbis/run.py --no-build --no-image --only ipmi --out
  /private/tmp/t2-ipmi-vm`: **21/21 passed**, exit **5**, the runner's expected
  **partial-pass** status, not the full merge gate. All nine pair modes
  (the six step-1 cases plus zero/NULL/finite step 2), both EINTR cases and
  native ABI rejection passed; clean VM poweroff, no reported kernel panic.
  The final NULL pair has both process statuses zero, measured EBUSY/−1
  during absent discovery, then real session acceptance and all required
  callback/sync/disconnect/error-channel checks. Artifacts:
  `/private/tmp/t2-ipmi-vm/{run.log,console.log,results.log,checks.txt,hashes.json}`.
  Earlier NULL fixture runs timed out because the test reused its NULL pointer
  for a later finite absent-name check; the fixture now resets that pointer.
  The runner also observes individual thread wait channels and retains logs
  on failed teardown. Those earlier runs are not counted as passes.
- `git diff --check`: **passed**. No console contact, Beads, commit, remote
  sync, architecture/ADR, `tools/pins`, build-patch or shared FreeBSD edit.

SHA256 of VM artifacts (firmware references remain in the earlier READ table):

| Artifact | SHA256 |
|---|---|
| Base kernel, cloned `boot/kernel/kernel` | `1b503d3dd93acd14ff3991c6ff7cb100b957e75fc3cc2be66e8e3aa59c1e5fe1` |
| Loaded `orbis.ko.full` | `de3437bd178477ce9f210034792d71794e1ad9d6e133f92e9df5de19abcbaa37` |
| `ipmi_server` | `2270847a62a1f5fbd46b5b37d7b5f9cf667d071ecdf8681615f84f0f763d6dd2` |
| `ipmi_client` | `0b740dcff6209100286c583088b9586cbc0326757b2e6187b32a9650edf9ac96` |

## S24 re-run (supervisor, 2026-10-22)

Runs r34–r39 used this branch together with the AV devices, named event flags,
the mbus `--pre` harness and (from r36) the measured system-service authinfo,
with SceSysAvControl started before SysCore. Captures are under
`~/src/orbkit-dev/obj/s24/runs/`.

- r34/r35, **MEASURED:** the r32 PC-0 path is gone. SceSysAvControl publishes
  SceAvSettingIpc; SysCore publishes SceMbusIpc, SceSysCoreApp, SceSysCoreApp2 and
  SceMDBG0SRV and connects to SceAvSettingIpc; audiod publishes
  SceSysAudioSystemIpc. ShellCore connects App and App2 (transport and handshake
  zero) and App2 receives the synchronous method `0xaa120012`. With the assumed
  zero caps SysCore rejected the method and ShellCore aborted
  ([r34 diagnosis](t2-diag-r34.md)).
- r39, **MEASURED:** with the measured authinfo (op-mol.33) the App2 method succeeds
  (transport and result zero, server reply on its session). ShellCore later aborts
  for an unrelated network reason ([r39 diagnosis](t2-diag-r39.md), op-mol.34).
  Mbus client op `0x252` and SysCore's op `0x493` still return ENOSYS; they are
  steps 3+ of this plan.

## S28 amendment: shared-client sync admission (2026-10-31)

The measured need required by §8 is now present: the owner's title5/home2e
captures show `OWNERCHG` waking ShellUI's CtrlScanner while another thread's
sync call still owns its shared SceMbusIpc connection. Immediate `EBUSY`
prevents the device-owner table refresh; the public library has no lock and
retries only `EINTR` (**READ** userspace). The owner authorized model (a) in
`op-hdt.23`: serialize admission interruptibly, count/reserve the connection
sync slot explicitly, and permit retained retries only from the same caller
TID with identical packed bytes. Preserve measured disconnect-pending `EBUSY`
and existing async semantics.

Blocking versus concurrent in-flight scheduling remains **ASSUMED** until
C8, tracked by `op-hdt.24`; this is an authorized compatibility policy based
on userspace evidence, not a claim that C8 has run. The implementation keeps
one executing sync method even for larger `sync_count`, which bounds the
number of allocation-free admission sleepers. Exhaustion `ENOSPC` and the
one-second retained-request grace with waiter `ECONNRESET` are provisional
**DESIGN/ASSUMED** policies. They avoid indefinite waits on an abandoned or
exited owner's retained request without reassigning a late session-only reply.

The evidence chain, unresolved owner-field link, tests, limitations and a
proposed chapter-08 amendment are in
[s28-ipmi-concurrent.md](s28-ipmi-concurrent.md). No architecture/ADR file is
changed by the worker, and no S24 acceptance run is part of this session.
