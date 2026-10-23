# T2 — r40: VNET passes NetCtl; NP environment lookup still prevents Push2 setup

2026-10-23; PS4 11.00; research only. **MEASURED** denotes the supplied VM
capture, **READ** denotes pinned orbdata/source or local firmware inspection,
and **ASSUMED** marks an unsettled choice. Conclusions combining measurements
and static control flow are explicitly identified as inferences.

R = `~/src/orbkit-dev/obj/s24/runs/r40-vnet/`; P =
`~/src/orbkit-dev/obj/s24/runs/r39-in6/`. Trace references below give physical
line numbers and the trace's millisecond timestamp, not time since exec.
Read [r39](t2-diag-r39.md) first. The supplied image provenance is
`tmp/integ7` **d8d2a6e**: main plus `t2/vnet` (op-mol.34),
`t2/evf-named` (op-gf6.30), and `t2/mbus` research (op-mol.25), with
`--pre /SceSysAvControl.elf:3`, wait 60. This is a combined integration
comparison, not an experiment isolating VNET's effects on timing or EVFs.

Firmware references use `read:<image>@11.00#<image-relative virtual offset>`.
H = SceShellCore, N = libSceNet, C = libSceNpCommon, W = libSceNpWebApi2,
and G = libSceRegMgr. These images were read from
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`; ShellCore's dynamic image starts
at ELF VA zero. References describe control flow in our own words, not copied
firmware code or new ABI definitions. Orbdata navigation is pinned in E10.

## Network: the r39 fatal privilege failure is gone

**[E1, MEASURED]** R/setup.txt:4–26 records `vnet=new` and distinct host/Sony
loopbacks: both already have `127.0.0.1` and `::1/128`, with different
link-local scope IDs. Only lo0 is listed inside Sony's VNET. It establishes
isolation and initial loopback state, not connectivity outside that VNET.

ShellCore is PID **1467**. Its relevant network calls are:

| R/trace.txt line / ms | Call | Captured result |
|---|---|---|
| 14171, 14177–14180 / 106449–106451 | `netcontrol(-1, 0x20000012, …, 0xa0)` four times; `0x20000025`, size `0x20`, once | Each `-1`, errno **78 ENOSYS** |
| 14204 / 106505; 14225 / 106575 | `socketex(name*, 2, 0xc, 0xf1)` | Both `-1`, errno **43 EPROTONOSUPPORT** |
| 14210 / 106534 | `ioctl(14, 0x80206919, …)` | `-1`, errno **49 EADDRNOTAVAIL** |
| No failure record in r40 | r39's `0x80206910` interface-flags ioctls and `0x8080691a` IPv6 configuration ioctl | Their r39 **EPERM** records are absent; individual successful returns are not logged |
| 14231–14233 / 106576–106578 | Syscall **125**, then creation of `SceNetCtlInet6` EVF | 125 is **ENOSYS**; EVF creation succeeds, handle `0x107` |
| 14243–14256 / 106584–106586 | Create `SceNetCtl` IPMI server and enter receive | Create returns zero, result32 **37** (`0x25`); dispatcher TID **100331** enters `0x201` |
| 15866 / 107559 | Syscall **125** again | **ENOSYS** |
| 15870 / 107560 | `bind(14, …, 0x10)` on another worker's stack | `-1`, errno **13 EACCES**; endpoint bytes are not captured |
| 15980–15983 / 107583 | `netcontrol(-1, 0x10000028, …, 0x40)`; EVF trywait | **ENOSYS**; **EBUSY** respectively |

For comparison, P/trace.txt:7502,7509,7512 (9048–9052 ms) records **three
EPERMs**, including the mandatory IPv6 request. R's aggregate confirms no
ShellCore ioctl EPERM: **25 ioctl calls**, with only four errno-25 failures
and the single errno-49 failure (R/trace.txt:17325,17418,17503).

**[E2, READ + MEASURED]** The errno-49 delete-address result is explicitly
accepted by N+0x13720, with the checks at +0x13799/+0x137b3 taking the
non-error cleanup/return path. It is not the r39 IPv6-set failure in disguise.
H+0x2dc210 checks the required `sceNetConfigSetIfaddr6` return before
continuing NetCtl initialization, as established in r39 E6.
R/terminal.txt:202–203 records **Net 169 msec** and proceeds without r39's
`Failed to initialize Net (0x80411307)`. PsnCore also gets past r39's
`0x80412181` callback-registration failure (E4).

**Inference, high confidence:** the mandatory IPv6 configuration now passes,
and VNET removes the r39 fatal EPERM path. This is supported by mandatory
return checks and downstream initialization, not a fabricated trace of
`ioctl = 0`. The remaining network failures above coexist with NetCtl
progress; none is established as feeding this run's abort. General network
support and external connectivity remain incomplete.

## Same assertion and abort, with a different upstream failure

**[E3, MEASURED]** R/terminal.txt:373 prints the same fatal diagnostic as
P/terminal.txt:204: `_sceNpWebApiInitializeImpl`, `np_webapi2.cpp:118`,
checking **`s_pushConfigs[group].npPush2LibCtxId > 0`**. At R/trace.txt:16023,
**107599 ms**, ShellCore sends itself signal **10**. R/klog.txt:369 confirms
signal termination and a core dump. Its core is
`/tmp/s24w/SceShellCore.elf.1467.core` (R/cores.txt:1,202–233).

The selected core thread is **TID 100133, SceShellCoreMain**, RIP
**0x800979954**, SIGBUS. R/trace.txt:6366 maps libc at `0x800944000`:
the PC is libc **+0x35954**, the abort site identified in r39 E4–E5.
This establishes a deliberate assertion/abort, not a new incidental bus
fault. Every thread listed with SIGBUS belongs to that stopped process;
it does not mean every worker faulted independently. Exit reason **3** at
R/trace.txt:16299, **110695 ms**, is the process-event reason, not exit(3).

The assertion appears in **terminal.txt**, not console.log or deci.txt.
The latter contains separate graphics/codec diagnostics (E7).
The ShellCore core text ends after thread #49 at cores.txt:281, without a
backtrace or the Push2 group values. It cannot prove which shared Web API
initializer entry/group supplied the final assertion.

**[E4, MEASURED + READ]** The newly exposed required dependency is the
**NP environment string lookup through RegMgr**, rather than network
interface privilege. The evidence chain is:

1. R/terminal.txt:224–235 explicitly names
   **`sceNpWebApi2ServiceInit() failed. ret = 0x80020002`**, followed by
   PsnCore cleanup and the same initialization error. P reported the earlier
   NetCtl-derived `0x80412181` instead (P/terminal.txt:104–107).
   The `termNetwork() Network resource is not created` warnings at R:229–233
   occur during this cleanup; they do not identify an earlier socket failure.
2. H+0x68b936 calls the service initializer +0x746450 → +0x81e410.
   Its call at +0x81e450 is `sceNpUtilGetEnv`; a negative return is propagated
   at +0x81e455…+0x81e4a3. H+0x68bbba is the corresponding diagnostic/error
   branch. This precedes the global Push2 initializer call H+0x68ba36.
3. C+0x26700 (`sceNpUtilGetEnv`) requires `sceRegMgrNonSysGetStr` at
   +0x26755; a failed read returns directly at +0x267c6 and does **not**
   mark its environment cache initialized. G+0x1640 issues RegMgr op
   **`0x1b`** at +0x16c8 and converts a failed syscall through errno.
   Symbol identities come from E10's pinned orbdata names; this is static
   consumer behavior, not a newly measured registry ABI.
4. R/trace.txt:14555, **106843 ms**, captures the main-stack RegMgr
   **`0x1b` → ENOENT**, immediately before the PsnCore unwind. Earlier
   occurrences are lines 8230 (**95205**, main stack) and 14314
   (**106619**, worker stack). R/klog.txt:273 decodes the earlier request's
   name token, matching C+0x26740, and reports **no registry, ENOENT**.
   The final generic trace record does not itself decode the request body
   or carry a TID; its attribution to this lookup combines the static path,
   main-stack address, error value and named initializer diagnostic.
5. This failure skips global Push2 setup H+0x68ba36 → W+0x4f30. That setup
   is the two-group initializer described in r39 E5; W+0x5bb0 → +0xb7a0
   obtains/stores a positive Push2 context. Later boot initialization still
   reaches the Web API consumer, which asserts because its context is absent.

**Inference, high confidence:** **RegMgr NP-environment ENOENT → Web API
service init fails → PsnCore unwinds before global Push2 setup → later
missing-context assertion → main-thread abort/SIGBUS**. RegMgr now has a
specific causal consumer, unlike the nonfatal Net emulation-key fallback
in r39. This does not establish the correct environment value, nor prove
that supplying that one value makes the remaining Push2 prerequisites work.
`0x19800000` string gets also fail (R/trace.txt:14258,14368); they are
distinct requests and should not be relabeled as this non-system lookup.

## Last failing calls and concurrent threads

**[E5, MEASURED]** All records below precede line 16023. These are the
**last explicitly TID-tagged failing returns for each ShellCore thread
having such a return** in the pre-abort trace; none of the tagged umtx
returns fails before the signal.

| TID / identity | Last tagged failure: trace line / ms | What follows |
|---|---|---|
| **100133**, ShellCoreMain | 15818–15820 / **107519**, UserService client `0x252`, kid `0x31`, **ENOSYS** | Continues creating services. Last tagged call is Lnc sync `0x320`, which returns zero/result32 zero at 16021 / **107598**, after a server reply at 16020. This transport success does not expose the method-result word. |
| **100253**, SceVideoCoreServerI… | 14196–14197 / **106497**, connect `0x400`, kid `0xf`, errno **35 EAGAIN** | Tries again at 14276 / 106599; that outstanding connect is interrupted only after the abort (16028–16029). |
| **100264**, SceMbusEventPolling | 16010–16012 / **107595**, `0x252`, kid `0x10`, **ENOSYS** | Recurrent unsupported queue polling, not an assertion on this thread. |
| **100278**, SceLncAvSettingEven… | 15835–15837 / **107551**, `0x252`, kid `0x12`, **ENOSYS** | Same missing queue family, on the AvSetting client. |
| **100408**, UserService dispatcher (from its create/connect sequence) | 15806–15808 / **107517**, `0x463`, session `0x32`, **ENOSYS** | Server still completes handshake at 15809–15816 and resumes receive. |

Core names for the first four are R/cores.txt:233–256. TID 100408 is beyond
the truncated core list; its service association comes from
R/trace.txt:15767–15816, not a guessed saved stack.

**[E6, MEASURED; attribution limits]** Generic `fail` and `path` records
omit TID, unlike IPMI and umtx records. A complete last-error census for
all 136 TIDs appearing in ShellCore's tagged records cannot be reconstructed
from this capture. The final untagged failures must remain visible:

| Trace line / ms | Failure before signal | Attribution supported by the capture |
|---|---|---|
| 15889–15892 / 107563–107564 | RegMgr key `0x78408400` **ENOENT**; open `/dev/devctl` **ENOENT** | RegMgr result pointer is on the main stack; AutoMount errors are terminal.txt:360–367. Main attribution is an inference, not a printed TID. |
| 15896–15898; 15919–15921; 15930–15933; 15955–15958 / 107566–107575 | Clock id 16 **EIO** and `/dev/srtc` open **ENOENT** | Logger activity. Clock argument stacks correlate with TIDs 100263/100262, but the path lines themselves do not identify a thread. Clock-16 behavior is the existing compatibility decision (r39 E11), not a new abort diagnosis. |
| 15978 / 107579 | `compat11.stat` **ENOENT** | No decoded path or TID; the printed zero arguments do not establish a NULL-path request. |
| 15980–15983 / 107583 | Netcontrol **ENOSYS**, EVF trywait **EBUSY** | Worker-stack arguments; no printed TID. |
| 15995 / 107587 | Semaphore `0x14` wait **ETIMEDOUT** | Worker-stack result pointer; no printed TID. |
| 16013–16014 / 107595 | EVF waits on `0x107` and `0x10a` **ETIMEDOUT** | Handles were created as NetCtlInet6 and NetLog at 14233 and 14263; no printed waiter TID. |

The earlier causal RegMgr error is E4, not whichever worker happened to
return the final error. The EINTRs starting at **107599 ms**, line 16024,
are signal consequences and are excluded from the table.

## r39 → r40 progress, unchanged blockers, and regressions

**[E7, MEASURED]** Comparing the complete server-create and Sony-exec
records, rather than just terminal timing lines:

| Area | Difference and evidence |
|---|---|
| App/App2 | Preserved success: App2 `0xaa120012` transport/result32 zero at R/trace.txt:9228–9250, **100851–100896 ms**; two session-PID queries and server reply. `Add event : pid=0x5bb` and AppMgr completion at terminal.txt:37–38. This already worked in r39. |
| NetCtl / NetService | **One new IPMI server: SceNetCtl.** Counting `ipmi create op 0x0` gives **27 → 28** distinct names over the whole run, **21 → 22** in ShellCore; all r39 names remain. Net and NetService lose their critical-error diagnostics (P/terminal.txt:99,110 versus R:202,236). NetService's timing line alone is not an end-to-end networking test. |
| PsnCore prefix | New `SceNpMgrVsh`, request/cache objects, five `SceNpMgrWorkerThread0…4` groups and community objects at R/trace.txt:14380–14554, **106661–106842 ms**. Names containing `IpcServer` here are named objects, not new IPMI server publications. PsnCore still fails, now at the later dependency in E4. |
| Original services | **SceVdecProxy PID 1491** and **SceVencProxy PID 1493** now exec at trace.txt:8998–8999 (**99470**) and 9172–9173 (**100731**). Neither exec appears in P. They subsequently self-signal 10 at R:16279 (**108455**) and 16284 (**108756**). Their cores identify TIDs **100131** (Venc) and **100126** (Vdec), libc abort PCs **0x8000c5954** and **0x800105954** (cores.txt:355–357,431–433). These are newly exposed service failures, not surviving services. |
| Codec evidence limits | `/dev/gc` opens fail for both (trace.txt:13303,13335); Vdec's `/dev/uvd` open fails at 13823–13824 (**105752**). deci.txt:68–72 gives tagged Venc/Vdec diagnostics, including the Vdec negative result. It contains no named assertion tying either abort conclusively to a particular open. ShellCore's assertion precedes both self-signals. |
| Shell UI / later init | Same endpoint: run-level **10 → 80**, `NPXS20001` launch attempted, **378 nmount ENOSYS** at trace.txt:15644 (**107441**), propagated as `0x80a40017` (terminal.txt:308–340). No Shell UI exec. AppContent/NpEntitlement still precede the same assertion; app.db opens successfully at 15979 (**107580**), as in r39. No later ShellCore initializer is demonstrated. |
| Other initializer errors | PfAuthClient, BGFT, DataTransfer, UpdateService, AutoMount and MediaEventListener remain failed (terminal.txt:211,253,262,271,363,367). PatchChecker changes from `0x80412181` to **`0x80559b21`** (P:140, R:278–280): a changed failure after getting past NetCtl, not a demonstrated new regression. |
| Additional unsupported calls | **638/639** are newly present twice each in ShellCore at trace.txt:15331–15356 (**107215–107218**); 616 grows **5 → 12**, 627 **2 → 4** failed calls. These are newly reached/repeated failures, not proof of a fatal dependency or changed syscall implementation. Do not infer argument arity from nosys zeros. |
| Observed slowdown | ShellCore exec → self-signal grows **3.339 s → 51.039 s** (P:1537/8708, **5894/9233**; R:6151/16023, **56560/107599**). SysCore exec → ShellCore exec grows **1.155 s → 47.982 s** (P:664/1537; R:817/6151). These are material measured timing regressions, but the capture does not isolate VNET, the other patches, VM load or tracing overhead as their cause. |

**[E8, MEASURED + READ]** Final survivors remain **5 AV, 27 SysCore,
23 audio and 2 compositor threads** (R/final.txt:5–69), the same counts
as r39. Their important wait-state difference is real:

- SysCore's **SYS_DAEMONS** wait times out at trace.txt:8697,
  **96854 ms**, *before* ShellCore's AppMgr completion. fs_cleaner execs
  at 96859 ms, exits at 105604 ms, and reports getfsstat ENOSYS
  (terminal.txt:106–110).
- SysCore main **100164** is in `evf_wait` in final.txt:16, not r39's
  UmdManager mutex wait. At capture cleanup, trace.txt:16845,
  **131093 ms**, its interrupted wait identifies handle **`0xa1`** and
  mask **`0x80000`**. That handle was opened as `SceBootStatusFlags`
  (trace.txt:5705). With the bit naming/control flow already read in
  r39 E9, this is **CPUSET**, not SYS_DAEMONS or VSH_READY. The final
  stack plus the subsequently interrupted wait support this attribution;
  a successful VSH_READY wait is inferred from reaching the later CPUSET
  call, not separately logged.
- Compositor remains in the boot EVF wait, mask **`0xa`**, handle **`0xb9`**
  (final.txt:68; cleanup trace.txt:16955, **131169 ms**). The trace does
  not reveal which requested bit is missing. Named sharing is not proof
  that the true producers of every boot bit exist.
- UMD-to-AV teardown still fails: trace.txt:16306–16308,
  **110704–110705 ms**, sends on fds 0/18 return **EPIPE**, then fd **3**
  returns **ENOTSOCK**. final.txt:197 identifies fd 3 as the console
  character device. terminal.txt:375–408 reports failed notification,
  event 5/phase 0 waits and UmdManager lock contention; watchdog TID
  **100261** is still on an umutex (final.txt:42). AV's deci log now also
  says `Ignore UMD event 0x5` (deci.txt:73). This does not prove delivery
  or completion of the failed fd-3 notification; fd provenance is needed.

## Ranked next blockers and routing

**[E9, proposals; ASSUMED implementation choices]** Rank favors ShellCore
survival, then actual service/Shell UI launch. Existing IDs below are the
supplied routing references and those documented in r39/IPMI research;
their current database status was not queried. None is closed by this note.

| Rank / existing bead where it fits | Next bounded work and acceptance evidence |
|---|---|
| **1 — op-mol.26, RegMgr** | Implement the real typed NP-environment lookup reached in E4, with firmware-backed values and missing-key behavior. Establish its value from registry metadata/defaults and existing orbdata evidence; do not invent an environment string or return success for every read. A later VM capture should show `sceNpWebApi2ServiceInit` and global Push2 setup completing and ShellCore surviving this assertion. Then address the other reached UserService/AV/PfAuthClient/DataTransfer/update keys. |
| **2 — op-5xv.8 / op-gf6.20, nmount/app0** | Decode the actual mount request and supply a real confined app0 view and cleanup, including jail mount authority. Acceptance is original `NPXS20001` exec after a successful mount, not an empty precreated directory or success-only syscall stub. E7 still shows the same hard launch barrier. |
| **3 — op-gf6.16, IPMI steps 3–8; op-mol.25, mbus** | Continue the existing [IPMI plan](t2-ipmi-plan.md#5-proposed-steps-28): actual queue transport (`0x252`), connection flags (`0x493`, still ENOSYS at R/trace.txt:9242–9244), bounded peer metadata (`0x463`), lifecycle/concurrency and original-service acceptance. `/dev/mbus` still fails (terminal.txt:12), while AV has `/dev/mbus_av` (final.txt:148); these are distinct endpoints. Keep op-mol.25's device/readiness work separate from the transport producing its events. Do not turn unsupported queue operations into fabricated empty queues. |
| **4 — op-mol.27 bootstrap / op-mol.32 AV follow-up** | Trace and repair the UMD-to-AV descriptor/inheritance/completion path behind fd-3 ENOTSOCK. Distinguish the failed send, the separate AV “Ignore” message, and the completion wait. Continue the real AV/device operations whose failures remain in pre.txt:5–27; an alive AvSetting IPMI server does not establish graphics readiness. |
| **5 — op-mol.34 / op-mol.5 network follow-up, including 125** | Retain the measured VNET improvement. Establish syscall 125's bounded enumeration contract against that VNET and investigate the remaining socket protocol/control operations and bind EACCES at their consumers. No external interface exists in the captured Sony namespace. None is the demonstrated r40 fatal chain; accepting all ioctls/sockets would conceal unfinished networking. |
| **6 — new readiness diagnosis** | Find the real CPUSET producer now that SysCore reaches that wait; separately identify compositor mask `0xa`'s unfulfilled condition. Reuse op-gf6.30 only if investigation finds an EVF implementation defect. Sharing named objects does not authorize preset readiness bits. |
| **7 — new syscall-contract follow-ups, 616 / 627** | Implement bounded thread/process-name queries and real CPU accounting only from established contracts (E10). Neither is the demonstrated assertion trigger. Classify the newly reached 638/639 separately before designing outputs; this capture supplies no decoded arguments or causal return check. |
| **8 — new codec-proxy diagnosis** | Resolve the first causal return check in each new Venc/Vdec abort using captured diagnostics and static callers. Missing `/dev/gc`/`/dev/uvd` are leads, not yet proven fatal branches. Route proven device/backend work to its owner after that diagnosis. |

Proposed **new bead titles**, not created; no dedicated matching IDs were
verified in the allowed inputs:

- **T2: identify CPUSET and compositor boot-readiness producers** — r40
  exposes the exact SysCore CPUSET wait while compositor still awaits mask
  `0xa`; the genuine producer paths remain unestablished.
- **Orbis 616: bounded thread and process name queries** — existing stub
  identity spans both name consumers; output/length/error behavior is missing.
- **Orbis 627: implement measured CPU-usage accounting** — repeated
  unsupported usage queries need real accounting and validated output bounds.
- **T2: diagnose original VdecProxy and VencProxy startup aborts** — both
  services now execute and core, with device failures whose causal checks
  have not yet been established.
- **T2: classify newly reached syscalls 638/639** — r40 reaches four
  unsupported calls absent from r39; identities and consumers need evidence
  before implementation or priority promotion.

The NP environment failure, app0 mount, mbus, IPMI transport, network/125
and bootstrap fd-3 path already fit the existing routes above; do not create
duplicate umbrella beads for them.

## Orbdata references and limits

**[E10, READ]** Orbdata was read through `git show` in
`~/src/orbkit-dev/orbdata` at
[contracts/orbdata.lock](../../contracts/orbdata.lock)'s
**f35563c2bf5ff4bf8baf0e474a01c445674bab7f**, never its working copy.
These are navigation references to the existing facts, not a transcribed
ABI dataset or new layouts:

- `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0xd50]`
  and `external/ps4libdoc/known-names.json#names.X86Q0qQJ1m0` anchor **125**
  (`__sys_netgetiflist`).
- `measured/ps4/libkernel/core.json#functions.3YnXspQNyw8` anchors
  **378 nmount**.
- `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1f70]`
  and its `kernel.stub_calls` at functions +0x15120/+0x15160 anchor **616**;
  name resolution is described in r39 E10. Likewise stub +0x20b0 and
  stub-call functions +0x14f20/+0x150c0 anchor **627**'s usage consumers.
- `external/ps4libdoc/known-names.json#names.kBON3bAtfGs`
  (`sceNpUtilGetEnv`), `#names.DKWSr89zMsI`
  (`sceRegMgrNonSysGetStr`), `#names.zXaFo7euxsQ`
  (`sceNpWebApi2IntInitialize`), `#names.ZoXUrTiwKNw`
  (`sceNpPanic`) and `#names.L1SBTkC+Cvw` (`abort`) anchor the symbols
  used in the static E3–E4 chain. These names identify imports/exports;
  they do not measure a registry value or the kernel's error policy.
- `measured/ps4/images/libSceNet.sprx/kernel.json#kernel`,
  `measured/ps4/images/libSceNpCommon.sprx/kernel.json#kernel`,
  `measured/ps4/images/libSceRegMgr.sprx/kernel.json#kernel` and
  `measured/ps4/images/libSceNpWebApi2.sprx/kernel.json#kernel`
  are the pinned image import/kernel-call datasets. Static internal
  branches not represented there retain the explicit `read:` references
  above; no new ABI contract is asserted from their absence.

**[E11, MEASURED limits / disposition]** R/results.log:59–60 reports trace
and aggregation buffers reduced to **2 MiB**; no drop diagnostic was found.
The capture prints failures plus selected successful name/IPMI/umtx records,
not every successful ioctl, decoded syscall buffer, user stack or method
result. Appropriate future **VM** evidence is the NP-environment return and
Push2 setup returns, successful network ioctl arguments/results, a complete
abort backtrace/group state, nmount iovecs, and UMD fd provenance. No new VM
run or console contact was made for this diagnosis.

Only this research note was written. Per the task restrictions, `bd` was
not run, no beads were created/updated, no architecture/ADR/ABI files were
edited, and no commit, push or sync was attempted. Validation: evidence
cross-checks against both captures and `git diff --check`.
