# T2 — r45: ShellCore finishes its startup table, requests reboot; SysCore aborts preparing suspend

2026-10-23; PS4 11.00; diagnosis only; branch `t2/diag45`, base
`ba6728c`. Read [r44](t2-diag-r44.md) first. **MEASURED** identifies the
supplied OpenProspero capture; **READ** identifies our source, pinned
orbdata or original Sony **userspace**; **INFERRED** connects that evidence;
**OPEN** marks what it cannot establish. Priorities and proposed acceptance
criteria are **ASSUMED**, not retail contracts or audited bead statuses.

**Result:** ShellCore's original startup policy requests safe-mode reboot
when **any startup-table initializer returns nonzero**. DataTransfer, AutoMount and
MediaEventListener all do so here. It finishes the table before taking
that policy branch. BGFT's later **“Nas Abort” belongs to pre-shutdown**,
not the reboot trigger. SysCore receives the reboot request, then asserts
because **sceKernelPrepareToSuspendProcess (#614)** returns **ENOSYS**.
The subsequent process-suspend syscall **#561 is not reached** on this
path. ShellCore itself survives, with 242 threads and PPID 1 in the final
snapshot; this does not satisfy T2 because SysCore dies and Shell UI never
executes.

Two supervisor observations need correction: there are **86 timing rows,
83 without a critical report and three with one**, not 83 total stages.
There is **one named-object failure**, ENAMETOOLONG for a 32-byte name;
there are **no capacity failures**. Neither correction changes the reboot
or SysCore assertion diagnosis.

## E1 — Capture, identities and evidence conventions

R = `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/r45-namedobj/`;
P = adjacent `r44-npdrm/`. Citations use physical file lines;
`trace:line / ms` includes the trace clock. Terminal lines can interleave
and do not carry individual trace timestamps. The supervisor identifies
image `tmp/integ12` as main plus `t2/namedobj-limit` and `t2/evf-named`;
this note does not infer its exact integration commit from the diagnosis
checkout, where the named-object change is now merged.

**MEASURED:** R/setup.txt:1–5 records eight CPUs, wait 60, no workarounds,
isolated VNET, and orbis.ko SHA-256
`3660509204006e9cdd939ce5ae7aed78a09006e9f424181f68bdfbecc874b966`.
R/setup.txt:62 records prelaunch `/SceSysAvControl.elf`, PID **1371**, lead
**3**. SysCore is PID **1373**, ShellCore **1380 = 0x564**.
ShellCore exec-success is trace:1514 / **6158**; SysCore's self-directed
signal 10 is :11113 / **23527** and exit is :11220 / **23663**.
Thus the SysCore fatal event is **17.369 s after ShellCore exec-success**;
it is not a ShellCore death or a 23.527-second ShellCore lifetime.

H/S/K/L below mean SceShellCore/SceSysCore/libkernel_sys/libSceLibcInternal.
Addresses are image-relative ELF VAs, not file offsets. H/S load bias is
**0x400000**, K **0x800000000**, L **0x800090000**
(trace:1512–1513, :1530; cores.txt:2–12). The fatal RIP
**0x8000c5954 = L+0x35954** is the `int 0x44` inside original libc `abort`,
not a missing-provider trampoline. R/klog.txt:66 records SysCore's
signal-10 core. R/cores.txt:163–202 contains **27 threads and an actual
backtrace**; unlike r44, this core's `head -80` allowance reaches `bt`.
There is still no raw core/stack-memory artifact in the supplied run
directory and no captured ShellCore call stack at the reboot decision.

**MEASURED capture boundary:** after the final live snapshot, the harness
sends ShellCore **SIGKILL** (trace:67959 / **77302**); its exit follows at
:68383 / **77329**. R/iso/guest.sh:390 explicitly kills remaining jail
processes after snapshots. That teardown exit is not another startup
crash. final.txt:864–865 reports primary-program status **138** and
`left=0` after cleanup; it does not contradict the preceding ShellCore
snapshot. SysCore is the primary program that already died on signal 10.

## E2 — Why LNC requests reboot, and what “Nas Abort” means

**MEASURED:** terminal:143,228,232 reports exactly three critical
initializer failures. Execution continues through later stages to
**“Completed initialization”** (:383), then **“systemReboot start.”**
(:384), “force suspend all apps” (:386), and **“Start pre-shutdown tasks”**
(:387). BGFT's “Nas Abort” / “Nas Aborted” (:409,412) lies inside this
shutdown work and is followed by **“BGFT OK”** (:413).
Only later does LNC print **“CALL sceApplicationSystemReboot();”** (:1172).
The terminal also records an independent Shell UI mount failure (:200–205),
but no top-level ShellUI critical-error report.

**READ, original H startup table and caller:**

| Userspace location | Control flow |
|---|---|
| H+0x13aa9f0…+0x13ab1e8 | 86 ordered 24-byte entries: name, initialization callback, termination callback. Every initialization callback is nonnull. The names match all 86 timing rows in E5, including repeated ModuleLoaderSync and AppInstaller entries. |
| H+0x608875…+0x6088e6 | Clears an error latch; calls each initializer, preserves its result in R13D, prints its elapsed time, then tests the result for **nonzero**, not merely negative. Zero advances to the next entry. |
| H+0x6088e8…+0x608923 | For nonzero result, formats/prints the exact critical-error message, calls H+0x60fb40 with result/message, sets the local latch, and **continues** the startup loop. |
| H+0x608928…+0x608942 | Sets the end-of-initialization event and prints “Completed initialization.” This print does not mean every initializer succeeded. |
| H+0x608947…+0x608957 | If the latch is set, calls **sceKernelSetSafemode(1)** through H+0xe20dd0, then **H+0x32e270**, the LNC reboot entry. It does not test the safe-mode setter's return before requesting reboot. |
| H+0x32e274…+0x32e288 → +0x30bbc0 | Checks LNC initialization, obtains its manager, enters the function printing “systemReboot start.” |

**INFERRED, high confidence:** this is the captured reboot's direct cause:
the exact three table errors, completion message and immediate reboot
message match the original deterministic caller. **Each of the three
nonzero results independently suffices to set this latch.** Fixing only
DataTransfer, or only AutoMount/its listener, leaves another reboot trigger.
There is no evidence requiring a watchdog expiry, NAS failure, user request,
or “ShellUI launch failed, therefore reboot” explanation for this request.
A watchdog thread exists later; its presence is not evidence it selected
this branch. A dynamic H+0x608947 stack/latch snapshot would independently
confirm the caller, but the static branch plus captured sequence is stronger
than a diagnosis based only on temporal proximity.

**MEASURED + READ:** trace:7166–7168 / **12504–12505** shows the attempted
`kern.init_safe_mode` name lookup failing ENOENT at this point. K+0x1e6e0
implements sceKernelSetSafemode with a four-byte write via sysctlbyname to
that exact name. Consequently the **safe-mode write itself is not accepted**,
but its failure does not prevent the original reboot call. Do not “fix”
the boot by clearing this latch or returning success from failed initializers.

## E3 — The three critical failures and the dependencies actually established

All three are **boot-fatal by E2's deferred policy**, not immediate
process aborts. Their prerequisites differ:

| Initializer / observed result | Evidence for the reached failure | Required surface and limits of this diagnosis |
|---|---|---|
| **DataTransfer — 0x80020002** | terminal:138–143 prints internal source lines **170**, then **546**, followed by the top-level critical error. Trace:5267–5269 / **12190** records name2oid `kern.backup_restore_mode` → **ENOENT**. H+0x205a65 calls +0x232d40; that helper first calls **sceKernelGetDataTransferMode** (H+0xe1ee80), then **sceKernelGetBackupRestoreMode** (+0xe1def0). Its second failure logs line **170 / 0xaa** and returns the error; H+0x205c86 logs line **546 / 0x222** and returns it. | **Immediate blocker is a missing sysctl name/boot-state contract**, not an absent transfer file, device, mount, or failed transfer IPMI invocation. K+0x1e8a0 reads `kern.backup_restore_mode` as **four bytes** via sysctlbyname; K+0x1eb70 obtains data-transfer mode through typed RegMgr **0x02110000**. Reaching the second call establishes that the first lookup passed this error check. Implement coherent supported boot modes and sysctl name/OID/read semantics; derive normal/recovery meanings rather than choosing a mode solely to bypass code. |
| **AutoMount — 0x80020002** | terminal:224–228 shows `enable_exthdd=0`, then **Cannot open /dev/devctl**. Trace:5973–5974 / **12394** confirms open flags **0x4**, **ENOENT**. H+0x176d5f…+0x176dd1 opens that path and returns the open error immediately. | Needs a functional **devctl device interface visible in the personality jail**, including its actual notification/read/readiness behavior. A regular empty file or a symlink to an unrelated host devctl would not establish compatibility. This run does not reach its notification stream or storage attach/mount behavior. The earlier registry read **0x78408400** supplies the external-HDD availability policy; zero was accepted and did not skip opening devctl. Merely enabling external HDD, creating a mount directory, or publishing AutoMounter's IPMI server cannot repair this open failure. |
| **MediaEventListener — 0x80f40009** | terminal:229–232 says **“eventSorter is null.”** H+0x34c425 calls +0x173f50; +0x174014 tests global sorter **H+0x1404960**, and +0x174044 returns the exact domain result when null. | This is **original AutoMounter's userspace EventSorter**, not an errno-9 fd error or evidence of missing standalone “MEL” IPMI service. AutoMount normally calls **H+0x173cc0 at +0x176f9b**; that routine creates the sorter via +0x18e470 and subscribes event IDs **0x310006/0x320006**. The earlier devctl-open return skips this entire route. Repairing AutoMount should allow sorter construction; successful construction/subscription and actual media-event delivery still need validation. Do not add a dummy nonnull pointer or unconditional listener success. |

**READ — later DataTransfer storage, conditional rather than current
requirements:** after mode resolution succeeds, H+0x205a8a onward constructs
its host/target state and calls +0x207a30. The mode-6 branch creates
**`/mnt/backup`**, calls the backup-mount helpers +0x204510/+0x204690 and
uses **`/system_data/nobackup/data_transfer_host2.dat`**. Other modes reach
+0x205cea, which stats that host-state file; a failed stat goes to the
zero-result path (+0x205fa3), and an existing regular file is unlinked.
Thus **preseeding that file or provisioning a backup mount is not a
justified cure for this normal startup failure**. Backup/transfer-mode
mounts and persisted metadata need mode-specific acceptance later.

**MEASURED + READ — registry/IPMI boundaries:**

- `DataTransferPre` already logs the same line-170 error (:56–58), but no
  critical error. H+0x203fc3 calls the mode helper without checking its
  result before examining the mode output; the wrapper returns zero on
  the captured path. The later full `DataTransfer` wrapper preserves its
  failure (H+0x6098d0…+0x6098f9). The pre-stage timing is not proof of a
  functioning transfer backend.
- Despite DataTransfer failing, **DataTransferServer** later starts:
  trace:6347–6373 / **12429–12430**, original named mutex, event flag and
  `SceIpmi00_SceDataTransfer`; its server-create returns KID **0x49**
  immediately afterward. This is endpoint publication, not successful
  initialization of the transfer engine or acceptance of its methods.
- **AutoMounterIpcServer** has its own later timing at terminal:248 and
  server prefix at trace:6266; that does not create the missing sorter.
- AutoMount's subsequent external-HDD controller, storage/device inventory,
  notification delivery and mount operations remain **OPEN**. The separate
  **app0 nmount failure** is E6, not the return producing devctl's ENOENT.
- `sce_sysctl.c`'s declared personality OIDs contain neither
  `kern.backup_restore_mode` nor `kern.init_safe_mode`; unknown cases fall
  through to native sysctl. RegMgr writes, user inventories, AV state and
  per-user DBs remain separate reached dependencies, not an explanation
  for this named sysctl's ENOENT.

**INFERRED:** AutoMount → missing sorter explains two critical results from
one earlier failure; DataTransfer supplies another independent policy
trigger. **OPEN:** successfully opening devctl is not yet evidence that
AutoMount will complete or that these are the last failed initializers
under corrected boot modes.

## E4 — SysCore's suspend assertion: #614, before #561, inside a delivered IPMI request

**MEASURED:** terminal:1173–1186 prints `Start SystemReboot`, then
`Suspend App : 0x60000100 NPXS20000`, process **0x564**, result
**0x8002004e**, and assertion **application.cpp:1152, ret==SCE_OK**.
The accompanying app dump calls that process RUNNING with title NPXS20000.
The PID equals **1380, the actual SceShellCore process**, not a separately
launched Shell UI (NPXS20001). Both the identity and title are observed;
there is no need to guess from the hex number alone.

| Trace line / ms | Observation |
|---|---|
| 11102 / 23523 | ShellCore main TID 100132 invokes **IPMI 0x320**, client **0x12**, cookie/method **0xaa120016**. |
| 11103–11105 / 23523–23524 | SysCore receive **0x201** completes; its fatal dispatcher **TID 100229** obtains **0x302** successfully. The request reached original SysCore. |
| 11106–11108 / 23525 | SysCore mdbg-service **op 14** and **#573** return ENOSYS. |
| **11109–11110 / 23525** | **#614 returns errno 78 / ENOSYS**. |
| 11111–11112 / 23526 | Another #573 returns ENOSYS during cleanup. |
| **11113 / 23527** | SysCore sends itself signal 10; original assertion/abort follows the failed prepare path. |
| 11192–11193 / 23655 | Waiting ShellCore IPMI **0x320** returns **errno 54 / ECONNRESET** during server death. LNC prints the corresponding **0x80020036** (terminal:1200–1201). |
| 11220 / 23663 | SysCore exit; ShellCore later remains alive, PPID 1 (final.txt:7). |

**READ, identities and return propagation:** libSceSysCore's
sceApplicationSystemReboot is **+0x1430 → +0x3a90**; +0x3aa4 loads
**0xaa120016** for its synchronous virtual invoke. This matches the trace's
method cookie. It is a userspace-to-SysCore operation carried by IPMI
syscall #622, not the kernel reboot syscall itself.

The captured backtrace (cores.txt:190–202) is:
`L+0x35954 ← S+0x2d767 ← S+0x2233e ← S+0x1b0c9 ← S+0x11d5d ←
S+0xeed4 ← S+0xc4c2 ← 0x8002b278c ← 0x8002b1e93 ← 0x8002b2096 ←
S+0xd298`. The three 0x8002b… frames lie in SysCore's original IPMI
provider. S+0x22339 calls the assertion helper with the result of
**S+0x14e40**, and S+0x2d762 calls original libc abort. This is a captured
assertion stack, not only a signal-name inference.

| Original path | Meaning |
|---|---|
| S+0x14e8e…+0x14ea7 → +0x4410/+0x4420 | Logs the PID and enters SysCore's process-suspend orchestration. It only changes the recorded process state after success; ESRCH is specially tolerated, ENOSYS is not. |
| S+0x44cc → +0x3b6e0 | Attempts debugger notification through mdbg_call; the caller does **not** test this helper's result before continuing. This explains adjacent mdbg diagnostics without assigning them the assertion's return. |
| **S+0x44d4/+0x44d7 → +0x90e70** | Passes the process PID to imported **sceKernelPrepareToSuspendProcess**. A negative result branches at +0x44de to cleanup +0x453a, retains the result in EBX, and returns it. |
| **K+0x36190 → +0x29e0** | Prepare wrapper invokes **#614 / 0x266**; failure goes through errno → K+0x159c0, producing **0x80020000 + 78 = 0x8002004e**. |
| S+0x44e0…+0x4531, **not reached after this failure** | Original intermediate suspend-event work (+0x84a0), suspend callbacks and **S+0x32090 → imported sceKernelSuspendProcess** (+0x91430), then further event work. |
| K+0x361b0 → +0x24a0 | Actual sceKernelSuspendProcess would invoke **#561 / 0x231**. No #561 entry occurs in R. |
| K+0x361d0/+0x361f0 | Matching prepare-resume and resume wrappers invoke **#651 / 0x28b** and **#562 / 0x232**; these are also absent from this failure path. |

**READ source:** `orbis_sysent.c` routes **#614, #561, #651 and #562** to
`nosys`; `orbis_sysvec.c:63–84` explicitly returns ENOSYS for unimplemented
calls. Their `sy_narg=0` means trace's `#614(0,0,0,0)` is **not evidence the
retail caller passed PID zero**. The original call site passes the PID.
The implemented **thr_suspend #442** is a different, thread-level API and
does not satisfy process suspend/preparation.

**Answer on errno:** here **0x4e = 78 = ENOSYS**, while
**ENOTCONN is 57 = 0x39**, encoded **0x80020039**. The AvSetting diagnostics
contain both classes; their printed 0x4e must not be relabeled ENOTCONN.
The fatal prepare result is not an IPMI connection failure: request delivery
succeeded, and only the later waiting caller receives ECONNRESET after the
server aborts.

**INFERRED requirement:** a usable lifecycle needs the **one-PID prepare,
process suspend, prepare-resume and resume surfaces**, authorization,
actual process quiescence/resumption, exit/race handling, and the original
SysCore event/callback orchestration. The present fatal gate is prepare;
returning zero there alone would merely expose unimplemented #561 and the
intermediate contracts. Merely sending SIGSTOP, satisfying pthread suspend,
or manufacturing a successful IPMI reply does not establish those semantics.
**OPEN:** detailed prepare-state effects, synchronization guarantees,
notification payloads and retail error/race behavior require a clean-room
contract; the userspace wrappers establish the ordering and syscall
numbers, not the retail kernel's internal implementation. Real hardware
reboot is unnecessary for the immediate T2 goal of preserving original
services during startup.

## E5 — Complete startup-stage census (observations, without success ratings)

**MEASURED:** exact anchored timing-line census is **86**, with **82
distinct printed names**: ModuleLoaderSync occurs four times and
AppInstaller twice. The first **33** rows were also timed in r44; r45 adds
**53**. Of r45's 86, **three** have the subsequent critical report and
**83** do not. E2's READ loop connects the latter to zero top-level
initializer returns, but this table records only what was emitted.
It does not equate a timing row with end-to-end subsystem acceptance.
Elapsed values are omitted; ordering and evidence lines are retained.

| Order | Printed stage | R/terminal.txt line | Subsequent critical report |
|---|---|---|---|
| 1 | ModuleLoader | 27 | — |
| 2 | ShellCoreMain | 30 | — |
| 3 | PafJob | 31 | — |
| 4 | ModuleLoaderSync | 32 | — |
| 5 | AppMgr | 34 | — |
| 6 | Mdbg | 35 | — |
| 7 | UserService | 55 | — |
| 8 | DataTransferPre | 58 | — |
| 9 | SystemLogger | 61 | — |
| 10 | ErrorReporter | 62 | — |
| 11 | ModuleLoaderSync | 63 | — |
| 12 | LoginMgr | 66 | — |
| 13 | GameLiveStreaming | 67 | — |
| 14 | LnC | 71 | — |
| 15 | SystemLoggerSub | 72 | — |
| 16 | RunLevel | 73 | — |
| 17 | Vshctl | 74 | — |
| 18 | SystemStateMgr | 78 | — |
| 19 | ProcessStarter | 79 | — |
| 20 | AppInstaller | 81 | — |
| 21 | UserContentManager | 82 | — |
| 22 | ModuleLoaderSync | 83 | — |
| 23 | AppMessaging | 85 | — |
| 24 | ShellCoreUtil | 86 | — |
| 25 | SystemService | 88 | — |
| 26 | ModuleLoaderSync | 89 | — |
| 27 | Json | 90 | — |
| 28 | Xml | 91 | — |
| 29 | Net | 94 | — |
| 30 | MkdirSync | 95 | — |
| 31 | PfAuthClient | 98 | — |
| 32 | PsnCore | 119 | — |
| 33 | NetService | 120 | — |
| 34 | BGFT | 126 | — |
| 35 | ContentManager | 136 | — |
| 36 | PlayGo | 137 | — |
| 37 | DataTransfer | 142 | 0x80020002 |
| 38 | CompanionAppProxyUtil | 144 | — |
| 39 | ShareServerPost::Init | 151 | — |
| 40 | ShareServerPost::Start | 152 | — |
| 41 | UpdateService | 153 | — |
| 42 | HttpCache | 154 | — |
| 43 | RnpsAppMgr | 155 | — |
| 44 | CheckBug173819 | 156 | — |
| 45 | PatchChecker | 159 | — |
| 46 | BgDailyChecker | 160 | — |
| 47 | MorpheusUpdServer | 162 | — |
| 48 | SaveDataServer | 176 | — |
| 49 | PsmSharedDmem | 177 | — |
| 50 | StickerCoreService | 181 | — |
| 51 | DbRecovery | 182 | — |
| 52 | ShellUI | 206 | — |
| 53 | DbPreparation_EventFlag | 207 | — |
| 54 | UserServiceServer | 210 | — |
| 55 | UserServiceClient | 213 | — |
| 56 | DbPreparation | 216 | — |
| 57 | DbPreparationServer | 217 | — |
| 58 | DeviceDiscovery | 222 | — |
| 59 | ScreenShotServer | 223 | — |
| 60 | AutoMount | 227 | 0x80020002 |
| 61 | MediaEventListener | 231 | 0x80f40009 |
| 62 | AppInstaller | 234 | — |
| 63 | AppContent | 236 | — |
| 64 | NpEntitlement | 237 | — |
| 65 | GroupMessaging | 238 | — |
| 66 | TeamChat | 241 | — |
| 67 | SystemLoggerThread | 243 | — |
| 68 | DecidServer | 246 | — |
| 69 | AutoMounterIpcServer | 248 | — |
| 70 | RTC | 253 | — |
| 71 | BackupRestoreUtil | 256 | — |
| 72 | DataTransferServer | 259 | — |
| 73 | SystemStateMgr::PostInit | 260 | — |
| 74 | CheckOsEventLog | 261 | — |
| 75 | MusicPlayerServiceListener | 262 | — |
| 76 | EventServiceShell | 264 | — |
| 77 | WorkaroundCtl | 265 | — |
| 78 | HidConfigService | 267 | — |
| 79 | DbHeapTelemetry | 271 | — |
| 80 | ShareFactoryUtil | 272 | — |
| 81 | StorageStatsReport | 376 | — |
| 82 | SmrHdd | 377 | — |
| 83 | CloudConnectManager | 378 | — |
| 84 | HubAppUtil | 379 | — |
| 85 | Workarounds | 380 | — |
| 86 | SafeModeTelemetry | 382 | — |

“—” means no critical report for that table entry. Important boundaries:
**ShellUI** returns from its initializer while launch has failed; **UserService**
continues with registry errors and zero logged-in users; **DataTransferPre**
logs an internal error; **StorageStatsReport** continues after registry/device
errors. Their rows cannot be presented as functional boot success.
All **86 static initialization callbacks are reached**; there is no further
unreached startup-table suffix in this executable. Remaining work concerns
real operations, readiness, launches and the shutdown failure, below.

## E6 — r44 → r45 progress, remaining subsystems and regression limits

**MEASURED:** `EseRemoteDlTimerFile` now registers successfully as ID
**1037** (trace:5157 / **12034**). BGFT completes its table stage
(terminal:126), exposes its original IPMI server (trace:5180–5182), and
later reports successful pre-shutdown completion. The old capacity-abort
route and Bug88187 message are absent.

**Named-object correction:** trace:6214–6215 / **12419** records one failed
**type 0x103** registration, name **SceTeamChatUserSessionManagerDBR**,
**errno 63 / ENAMETOOLONG**. This name is **32 bytes excluding NUL**;
H+0xf65e6e contains the same literal. The failure is counted once, not once
per generic/path/aggregate row. The current source accepts 31 bytes and
rejects 32 using copyinstr into 32 bytes including NUL; this matches the
supervisor's documented boundary in [named-object limits](t2-namedobj-limit.md).
It is a newly exposed rejection under the tightened name policy, **not
capacity exhaustion or evidence that the measured limit should be raised**.
TeamChat's top-level stage still finishes without a critical report
(terminal:241). Exact downstream use/cleanup of the rejected rwlock's
registration remains OPEN; it is not linked to the reboot latch by this run.

| Measure | r44 → r45 | Evidence/interpretive limit |
|---|---|---|
| ShellCore timed stages | **33 → 86** | Terminal anchored census; BGFT and all later callbacks now return to the loop. |
| ShellCore fatal event | **Self-abort at 19.920 s → alive at final snapshot, later harness SIGKILL** | R/final.txt:7: **242 threads, PPID 1**. SysCore instead aborts at the delivered reboot request (E4). |
| Named create calls / failures | **1066 / 13 EMFILE → 2361 / 1 ENAMETOOLONG** | R trace:68700,68731; zero EMFILE/EAGAIN returns. |
| Named successful creates / deletes | **1053 / 29 → 2360 / 1017** | R trace:68695,68700. Arithmetic leaves **1343 registrations not explicitly deleted** before kernel process-exit cleanup; not a peak count, post-exit live count or leak diagnosis. |
| Maximum returned named ID | **1024 → 1362** | Successful ShellCore create path rows. ID maximum is not a separate measurement of peak live count. Current source cap is 4096; its exact captured integration revision remains supervisor provenance. |
| ShellCore module mappings | **41 → 45** | Includes executable and runtime provider, including pre-exec process-name rows. Added AbstractStorage, MetadataReaderWriter, NpSns, AbstractTwitter. No lazy-miss observed in R/klog.txt or trace. |
| IPMI server creates, all processes | **20 → 49**, ShellCore **14 → 43** | Explicit op-0 entry/return census, original named prefixes as identity evidence; **29** later ShellCore endpoints exposed. Publication is not method acceptance. |
| Client creates / accepted connects | **15 / 12 → 16 / 13** | Connect still has **three ESRCH** results. |
| Successful sync invoke/reply pairs | **25 → 48** | Explicit 0x320/0x232 success rows; the reboot invoke is not a completed success pair. |
| IPMI 0x252 returns | **64 → 4827**, all ENOSYS | r44: 54 client 0xc + 10 client 0xe. r45: **3676 / 650 / 500 / 1** for clients **0xc / 0xe / 0x1f / 0x3e**. Long-lived loops dominate this raw count. First two are the established Mbus/AvSetting consumers. |
| IPMI 0x491 / 0x493 | **84 / 1 → 84 / 1**, all ENOSYS | Connection flags remain unimplemented. r45 additionally reaches **0x463 once**, ENOSYS (trace:5900–5902 / 12385); classify its contract within IPMI follow-up. |
| IPMI async 0x241/242/243 | **Unreached → unreached** | Polling/flags are not evidence of async-submit acceptance. |
| IPMI sync failure returns | **One ENOTCONN → 501 ENOTCONN + one ECONNRESET** | R has the established AvSetting failure and repeated later calls; ECONNRESET is the reboot request when SysCore dies. Aggregate growth is not 502 independent root causes. |
| ShellCore RegMgr calls / errno-2 failures | **3886 / 38 → 5571 / 222** | R trace:68706,68819. Later user/storage/RTC consumers exposed; no write/readback acceptance proved. |
| ShellCore #616 / #627 | **34 / 3 → 42 / 24**, all ENOSYS | R aggregate rows :68634/:68616; name-query/accounting work persists. |
| ShellCore #638 / #639 | **0 / 0 → 4 / 2**, all ENOSYS | BGFT/update/later paths now reach these gates again (:5173,5515–5525). |
| ShellCore app0 launch/mount | **Not reached → attempted, 51 failed nmounts** | NPXS20001 attempts fail before exec. ShellCore #378 count **51**, all ENOSYS (:68638,68815). |

The raw syscall/poll counts cover different process lifetimes and newly
reached consumers; they are not controlled rate/performance comparisons.
Earlier startup is faster in this capture, but host load, caches,
instrumentation and code changes are not isolated. The named cap fix
removes the demonstrated r44 barrier. This integration comparison does
**not** demonstrate an introduced umtx/loader regression. New observable
failures include the 32-byte-name rejection, three later critical errors,
app0 launch retries, and SysCore's prepare-suspend assertion; the latter
APIs were already absent in the checkout, exposed by the longer path.

**MEASURED — subsystems still requiring acceptance:**

| Subsystem | Reached state / remaining boundary |
|---|---|
| **Shell UI / app0 / process launch** | terminal:184–206: original `launchApp(NPXS20001)`; `/system_ex/app/NPXS20001` → `/mnt/sandbox/NPXS20001_000/app0` nmount returns **0x8002004e**; ProcessStarter → LNC translates to **0x80a40017**. Source dispatch marks **#378** unimplemented. The terminal contains **51** such nmount failures, including retries after SysCore dies. There is **no successful app0 mount or NPXS20001 exec**. Require confined mount contract, launch and cleanup; merely prefetched files or the ShellUI timing row do not satisfy it. |
| **SysCore storage and lifecycle** | terminal:8 still reports separate `/data` → `/user/data` nmount failure 78. Later #614 kills SysCore; final snapshot omits it. These are distinct operations even though both encode ENOSYS. |
| **Original service endpoints** | Newly exposed server prefixes include BGFT, ContentManager, PlayGo, SaveData, UserService, AppContent, AppDb, DbPreparation, AutoMounter, DataTransfer, EventService, messaging, backup/update and cloud/hub services. Receiver threads in final.txt wait in IPMI. This removes r44's “unreached publication” limitation, while their actual method/data/readiness acceptance remains open. |
| **UserService / typed registry / databases** | terminal:36–53: repeated **0x800d0203**, missing user_list.dat; :190 has zero logged-in users. RTC/StorageStatsReport writes still fail. AppDb initially reports null accessor (:185,198), then initializes while DB-recovery reports corruption/missing state (:218–220,235). Need valid writable DB lifecycle/schema and coherent provisioned user state, without inventing accounts or preloading private retail DBs. |
| **AV / display / readiness** | AV remains **5 threads**, audio **23**, compositor **2** (final.txt:5–7); no completed UI/display acceptance. AvSetting still logs 0x80020039/4e. Compositor's mask **0xa** wait remains outstanding until capture teardown (trace:67940 / 77290 returns EINTR). Its existence is not a completion signal. |
| **Mbus / event producers** | `/dev/mbus` still fails at terminal:11–12; 0x252 polls still fail. Mbus and AV readiness need actual producers/notifications, not server names or seeded bits. |
| **PBTC / BGFT storage** | PBTC's initial DB error and BGFT's optional config ENOENT persist (terminal:118,121), yet PsnCore/BGFT stages complete. Preserve r44's recovery/optional-file distinction. This run does not validate DB schema, journal durability or timer/state persistence across restart. |
| **Cleaner / SYS_DAEMONS / codecs** | No fs_cleaner execution or successful getfsstat, SYS_DAEMONS completion, codec-proxy launch, or AV event-5 completion is established here. R44's post-ShellCore-exit lifecycle is not replayed: ShellCore stays alive and SysCore dies. Do not carry r44's cleaner timeout/exit into r45 as a measured event or claim its absence repairs that contract. |

## E7 — Ranked next work, bead routing and proposed new beads

**ASSUMED priorities**, based on the demonstrated chain to T2. Existing
IDs are supervisor-supplied routing candidates, **not queried tracker
state**. No `bd` command was run; no beads were created, changed or closed.
The three new scopes below fill immediate gaps rather than assigning an
unrelated existing ID a new meaning.

| Rank / route | Work and concrete acceptance |
|---|---|
| **1 — proposed boot-mode sysctl bead; coordinate op-mol.40** | Implement the missing **kern.backup_restore_mode** name/OID/four-byte contract with coherent RegMgr data-transfer mode. Include understood **kern.init_safe_mode** reads/writes for the original recovery policy. Accept original full DataTransfer initialization with no line-170/546 or critical error, without fabricated transfer state. This is not solved solely by RegMgr writes. |
| **2 — proposed devctl/AutoMounter bead; coordinate op-5xv.8 / op-gf6.20** | Derive and implement a bounded personality-visible devctl notification source and storage-event semantics. Accept original AutoMount, sorter creation/subscriptions, MediaEventListener and media inventory/event handling. Both critical results must disappear through real initialization. Existing app0/mount work shares storage infrastructure but is a distinct contract. |
| **3 — op-5xv.8 / op-gf6.20, app0 and mounts** | **Now reached**, #378 ENOSYS directly blocks NPXS20001. Implement confined original nmount/mount attributes, coherent sources/destinations and cleanup; require an actual original Shell UI exec and understood SysCore `/data` bind. Keep app0 acceptance separate from `/dev/devctl` and backup-mode mounts. |
| **4 — proposed process-suspend lifecycle bead** | Implement/derive **#614 → #561**, and matching **#651 → #562**, with authorization, actual suspension/resumption and original event ordering. Accept a controlled original SysCore lifecycle without the application.cpp:1152 assertion. A successful prepare stub or forced IPMI reply is insufficient. This is needed for service robustness even after startup no longer requests recovery reboot. |
| **5 — op-gf6.16, IPMI steps 4–8** | Step **4**: real 0x491/493 connection predicates/consume behavior, and classify newly reached 0x463. Step **6**: real 0x252 queues and producers, including new later clients. Step **5** async remains unreached; steps **7/8** cover cancellation/death/restart/concurrent sessions and original-service/metadata acceptance. The delivered reboot request and 48 sync successes do not complete these steps. Preserve ECONNRESET on real server death. |
| **6 — op-mol.40, RegMgr writes** | Typed persistence/reset/readback, user inventory and AV/RTC/storage state. The 222 ENOENT failures identify expanded demand, not permission to make every write succeed. Require real original consumers and coherent state, without invented users. |
| **7 — op-mol.27 / op-mol.32, AV** | Resolve the established AvSetting ENOTCONN and queue/flags failures with original handshake/readiness and device/display behavior. Validate the later event-5 socket/completion path when exercised; r45 does not measure its completion. |
| **8 — op-mol.25, mbus** | Functional `/dev/mbus` and actual event production coordinated with IPMI step 6. Continued polling is not acceptance. |
| **9 — op-mol.37, readiness** | Real producers for compositor mask 0xa, SYS_DAEMONS and UI/boot flags. Require the original waiters to progress without fabricated completion bits. |
| **10 — op-mol.35 / op-mol.36** | #616 name-query / #627 accounting contracts; preserve the additional later consumers. No direct causal connection to the reboot latch or #614 assertion is established. |
| **11 — op-mol.38** | Reached #638/#639 again: derive/classify then implement the appropriate storage/update contracts, rather than treating their r44 absence as acceptance. |
| **12 — op-mol.41** | Retain getfsstat/cleaner-lifecycle routing, subject to scope confirmation. r45 does not exercise r44's cleaner failure sequence; require true enumeration and understood lifecycle policy when reached. |
| **13 — op-mol.44, named objects** | r44 capacity repair has **startup acceptance through BGFT and the full table**; no current capacity blocker. Reconcile the expected 32-byte-name rejection and its original rwlock cleanup/use with the measured boundary; do not undo that boundary merely to obtain zero failures. Keep generation/stale-ID/fork issues from the named-object note open unless independently accepted. |

**Proposed new beads (titles + one-line scopes; not filed):**

- **“T2: boot-mode sysctls for DataTransfer and safe-mode policy.”**
  Derive and implement kern.backup_restore_mode and kern.init_safe_mode, coherent with RegMgr mode state; accept original initialization and recovery-policy reads/writes.
- **“T2: devctl notifications and original AutoMounter media events.”**
  Supply the personality's real bounded device-event interface and inventory so AutoMount creates its EventSorter and MediaEventListener receives actual events.
- **“T2: original SysCore process suspend/resume lifecycle (#614/#561/#651/#562).”**
  Derive prepare/suspend/resume contracts and lifecycle events, then preserve SysCore through the original application.cpp:1152 path.
- **“S24: retain the first reboot caller and lifecycle evidence.”**
  Capture the error latch/caller stack, raw syscall arguments before nosys argument elision, lifecycle event ordering and complete fatal-thread backtraces without thread-list truncation.

R44's proposed PBTC/BGFT storage-initialization acceptance remains useful
lower-priority follow-up; do not duplicate it if the supervisor already
filed it. Its generic fatal-thread capture proposal can be extended with
the reboot/lifecycle evidence above. No new “repair umtx” bead is justified
by these observations.

## E8 — Clean-room provenance and validation

**READ:** function/import identities were resolved through original
userspace ELF symbols/relocations and orbdata pin
**f35563c2bf5ff4bf8baf0e474a01c445674bab7f**, as recorded in
[contracts/orbdata.lock](../../contracts/orbdata.lock), using
`external/ps4libdoc/known-names.json#names`. Current llvm-objdump checks
cover the startup error-latch/reboot path, DataTransfer mode query, devctl
open and sorter dependency, SysCore assertion/prepare path, kernel-library
syscall wrappers, and libSceSysCore's reboot method. Existing r43 H
analysis was used for navigation; critical ranges were rechecked against
the current original **userspace** ELF. Private analysis is under
`/private/tmp/op-diag45/`; no Sony binary, bytes or disassembly is added to
the repository.

Rechecked SHA-256 of the original userspace files under
`obj/ps4fw-11.00/11.00/system/`:

| Image | SHA-256 |
|---|---|
| H | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| S | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| K | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| libSceSysCore | `9dda941b6da2cf00744dd3377c831080ab37d14cfa53735f7ac0a25144aa4ed1` |

**Validation:** exact timing/critical census; named calls/failures and
create-minus-delete arithmetic; explicit IPMI operation-return census
(counted once, excluding generic fail and final aggregates); normalized
core frames; syscall dispatch and call-site checks; and `git diff --check`.
Documentation only; no code tests or VM runs were needed. The only
repository change is this note, left **uncommitted**. No retail kernel,
console operation, VM execution, `bd`, commit, push or Dolt sync was used.
No architecture/ADR files or `~/src/orbkit-dev/logs` were touched.
