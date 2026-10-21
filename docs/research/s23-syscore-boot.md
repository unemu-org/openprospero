# S23 — start of SceSysCore → SceShellCore, PS4 11.00

Spike `op-5ry.59`, branch `spike/s23`, 2026-10-20. Local analysis; without running Sony userspace, a VM,
the console, the network or `tools/check.sh`. The goal is the original title services server, according to
the owner's decision in [08](../architecture/08-services-ipc.md).

## 1. Evidence and limits of the result

- **READ**: static reading of the ELF, its imports, relocations and control flow; not a boot trace.
  `SysCore+…` = `system/sys/SceSysCore.elf`, `ShellCore+…` = `system/vsh/SceShellCore.elf`; the other
  abbreviations mean libraries `system/common/lib/*.sprx`. The offsets are VAs relative to the base of the
  given module, not file offsets. Import names were recognized by NID.
- **MEASURED**: a local measurement of files, or an explicitly indicated earlier measurement; no new measurement
  of console behaviour. **ASSUMED**: a design, an interpretation, or a condition that needs a test.
- **MEASURED, SHA256 of the local 11.00 ELFs** from `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`:
  SysCore `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb`,
  ShellCore `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`,
  `libkernel_sys` `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5`.
- **READ, project inputs:** [S22 §6](s22-ipmi.md#6-cost-of-the-originals), [S05](s05-init-libkernel.md),
  chapters [07](../architecture/07-files-devices.md), 08,
  [11](../architecture/11-contracts.md), [15](../architecture/15-risks.md).
  The content of S15 `op-5ry.19` was supplied by the owner: it concerns PS5 7.00, requires static analysis
  of F2, the list of processes/fds from F1 after S14, and checks of getpid/getppid; it contains no experiment
  result. The hypotheses about the dominance of socket/shm and the tolerance of PID ≠ 1 are not PS4 evidence.
- **READ, orbdata:** only `git show` of the commit from `contracts/orbdata.lock`,
  `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`; `measured/ps4/libkernel/{core,kernel}.json` and
  `external/ps4libdoc/known-names.json`. A syscall number does not establish its arity or argument layout.
  E.g. `core.json#functions.BVafm-M0GNw.syscalls` points to 568 at `0x258a`, `OX9wtyjVAJY` → 609 at
  `0x294a`, `5ifAYsFspMM` → 614 at `0x29ea`, with `kernel_arity=null`. These addresses match the local
  **libkernel_sys**, not the ordinary libkernel; the name of the set is shared.

**READ/ASSUMED — result:** we know the order of the calls leading to the Lnc registration and a few hard
barriers. A full closure of dependencies, or a successful boot, has not been shown. SysCore requires a state
prepared before it: at least a working loader, identity/budget and named objects. There is no basis to treat
every device from its imports as a start barrier. The first target: a live ShellCore serves connect and
`GetAppStatus` through 622; full readiness of user services and saves is a further goal. A registered endpoint
alone is sufficient for neither.

## 2. Start order visible statically

1. **ASSUMED, supervisor:** `opsupervisor` prepares the jail, nullfs and devfs, obtains
   `procctl(PROC_REAP_ACQUIRE)`, and starts the Sony init, or a controlled start of SysCore after its input
   conditions are restored. It does not take PID 1. The original init was not the subject of an ELF read in
   S23; its name, flag creation and the budget-handover contract remain to be established.
2. **READ/MEASURED, loader:** the S05 chain applies: libkernel → 599/dependencies/TLS/constructors → the
   executable entry; SysCore+0x34f50 → +0x440, ShellCore+0x624160 → +0x608800. S05 measured the `main` of
   homebrew, not SysCore. Here the system variant of libkernel is needed: **MEASURED** an ordinary ELF does
   not export the Create/Get/SetBudget and PrepareToSuspendProcess functions imported by SysCore, while
   `libkernel_sys.sprx` exports them. `DT_NEEDED=libkernel.prx` does not prove the choice of variant.
   **ASSUMED:** choosing the system image must be ensured by the loader or the profile; it is not enough to
   move the set of game libraries into the jail.
3. **READ, SysCore+0x45c–0x989:** allocator and spawn mutexes, console/deci choice according to the machine
   type, an attempt at GEOM configuration, internal Sysmodule modules, prefetch, GetBudget, OpenEventFlag
   `SceBootStatusFlags`, creation of `SceTraceMemorySem`. Errors of many operations are logged; in particular,
   an error opening the flag does not cause an immediate exit here.
4. **READ, SysCore+0x9a2–0xacd:** further diagnostics, writing its own PID through `debug.tentativeppid`,
   mkdir `/user/data`, nmount nullfs: **source `/user/data`, target `/data`** (+0x9fd–0xa83). Both branches of
   the nmount result return to +0xacd; PFS is not mounted here.
5. **READ, SysCore+0xb4a–0xbca:** state of the process manager; +0x31e80 initializes Mbus and its `SceMbusIpc`
   (+0x465d0 → +0x467a5 → +0x7f059), runs the internal Mbus work, and sets the boot bit `0x40`; then
   `sceAvSettingInit`, +0xf200 initializes the app manager and both servers `SceSysCoreApp`/`SceSysCoreApp2`
   (+0xf3d3 → +0xbea0/+0xbec0 → +0xc04b). +0x9880 tries orbis_audiod, then GnmCompositor; then it sets the boot
   bit `0x2`.
6. **READ, SysCore+0xc29–0xd25:** RegMgr `0x7802c801`: the value 1 skips the start of ShellCore; any nonzero
   value sets the bit `0x80`; a read error gives 0 locally. `0x7802c802` may replace the executable path; an
   error or an empty value selects `/system/vsh/SceShellCore.elf` (+0xc64). The spawn at +0xcb7 uses argv[0]
   `SceShellCore` and the budget from step 3. An error is logged, sets `0x80`, and selects the further handling
   path; SysCore then does not have to die.
7. **READ, SysCore+0xd35–0xeaa:** starts the DevPort and SceWaiter threads. In the variant of a successful,
   ordinary start, it waits for `0x4000` (40,000,000 µs), calls +0x1180 (fs_cleaner, conditional fmemstats,
   VdecProxy, VencProxy), waits for `0x80` (10,000,000 µs), and then for `0x80000` without a timeout. Another
   variant sets `0x20000`, waits for `0x2000` (1,000,000 µs), and also reaches +0x1180. This is the
   synchronization of a parallel boot, not proof that ShellCore finished its initialization before the proxies
   were started.
8. **READ, ShellCore+0x608800:** opens the console, prepares the runtime, and executes a table of 86 records of
   24 B at +0x13aa9f0; the init function lies in the record at +8 (+0x608867–0x608923). The order below is the
   sequence of calls of the main thread, not the completion of the workers.

| Table index, from 0 (**READ**) | Stages relevant to the title; init function |
|---|---|
| 0–4 | ModuleLoader, ShellCoreMain, PafJob, ModuleLoaderSync, AppMgr (+0x608cc0) |
| 5–12 | Mdbg, UserService, DataTransferPre, SystemLogger, ErrorReporter, ModuleLoaderSync, LoginMgr, GameLiveStreaming |
| 13 | LnC (+0x608f30): +0x32cb50 initializes the manager and event handlers; only then +0x33b310 creates the server |
| 15, 17 | RunLevel (+0x612560), SystemStateMgr (+0x5824b0) |
| 22–24 | AppMessaging (+0x16dca0), ShellCoreUtil (+0x447560), SystemService (+0x608fd0) |
| 47 | SaveDataServer (+0xa0eb0) |
| 52–56 | DbPreparation_EventFlag, UserServiceServer (+0x5f2360), UserServiceClient, DbPreparation, DbPreparationServer |
| 62 | AppContent (+0x3810) |
| 67, 72 | DecidServer (+0x251b80), SystemStateMgr::PostInit (+0x609c20) |

**READ:** an error of a stage goes to +0x60fb40 (`UnexpectedErrorJob`); the loop can go on, but the job queue is
executed between the stages. This is not proof of the tolerance of errors across the whole system. AppMgr
explicitly aborts on error (+0x608ce8). `UserService` from index 6 does not yet mean the registration of
`SceUserService`: the proper server is started from index 53 and works asynchronously. After the table, a
blocking WaitSema follows (+0x608936), then the callback loop, the Lnc keepalive and the heartbeat to SysCore
(+0x608a10–0x608b4e). Both processes and their threads must run.

## 3. Mechanisms and file tree, with error tolerance

The **READ** rows indicate local use and reaction. "Required" as a condition of the whole is marked
**ASSUMED** where no fatal transition has been shown. This is not a complete syscall trace.

| Stage | Mechanism / device / file and evidence | Tolerance and scope |
|---|---|---|
| Entry of both processes | S05: 599, 591/592/594/596/598/608/649/652, TLS, 16 KiB pages, mmap 477/MAP_SYSTEM, namedobj 557/558, mname 588; libraries `/system/common/lib` and `/system/priv/lib` | **MEASURED in S05:** the loader, TLS and dmem were barriers for homebrew; **ASSUMED:** the base minimum of both processes, not a sufficient set. |
| Module dependencies | **MEASURED:** 21/47 DT_NEEDED and 387/2019 PLT relocations, SysCore/ShellCore; among others Ipmi, Mbus, RegMgr, AvSetting, Sysmodule, libc; ShellCore also SysCore, FsInternalForVsh, NP, HTTP/SSL, `libmdbg_syscore` from priv | Images required by the loader must be supplied even when functions are skipped. **ASSUMED:** check the full closure and the later 594 separately; the numbers are not numbers of syscalls. |
| Memory and threads | `/dev/dmem0..2`, 586, ioctl/pools from S02/S05; 165 FSBASE, 432/433, 454 umtx, 464/466, affinity/cpuset; SysCore+0x33aa0, ShellCore+0x608b60 | **MEASURED S05:** the lack of a dmem choice ended the process. **ASSUMED:** stacks, priorities and CPU sets must be consistent with the available CPUs. |
| Input budget and children | 609 GetBudget (SysCore+0x925), 571 SetBudget (+0x229a, +0x17bed), 568 CreateBudget (+0x2e830), 569 DeleteBudget (+0x2eeae); K_sys+0x36720/+0x365b0/+0x364c0/+0x36580 | GetBudget logs an error in main; SetBudget in the child leads to a failed exec. CreateBudget has an error branch. **ASSUMED:** real objects, inheritance/type and life cycle, not success without a budget. |
| Identity | 587/607/610; SysCore+0x8cacc/+0x8cbcc, +0x17c01; sysctl 202 appinfo `{1,14,35,pid}`; SetAppInfo +0x225c/+0x17234 | **READ:** affects classification, spawn and the IPC policy. **ASSUMED:** the values come from the policy of 08/S16; the full authinfo is still unmeasured; ENOSYS tolerated by the homebrew of S05 does not prove the tolerance of services. |
| Spawn ShellCore | rfork_thread: syscall 251, flags `0x1030` (+0x1f26); 362/363 kqueue/kevent, EVFILT_PROC with mask `0xa0000000` (+0x1f55); execve 59 (+0x23db), spawn semaphore, optionally chroot and 559 VmContainer | **READ:** the parent registers the event, signals the semaphore, and waits; the child sets appinfo/budget and execs. **ASSUMED:** the behaviour of the exec/exit events must match Sony, otherwise a deadlock or a premature release of shared memory by rfork is possible. |
| Console/fd | `/dev/console`, dup2, setsid/getsid/tcsetsid (+0x22ae–0x235e); devkit: `/dev/deci_stdin`, `deci_stdout`, `deci_stderr`; optional 603 rdup (+0x237d) | **READ:** a failed console open in the child makes it exit; failures of the deci opens also abort the spawn. **ASSUMED:** provide the terminal/console of the jail; do not assume that redirecting the supervisor's stdout is enough. |
| Reaping and process metadata | wait4 7, pipe, kqueue; SysCore+0x32686 waits for any child; sysctl `{1,14,1,pid}` (+0x367, +0x9d67), `debug.tentativeppid` (+0x9d0) | **READ:** a missing tentativeppid sysctl is logged. **ASSUMED:** the process sysctl requires the old Sony ABI, and the semantics of orphan adoption remain open. |
| RegMgr and machine mode | 532; the ShellCore start keys from §2, dipsw and the CEX/DevKit/Kratos predicates; SysCore+0xc29, +0x1480 | **READ:** they affect the choice of paths, not only the logs. No "headless" setting was found. **ASSUMED:** a consistent retail profile and measured values, not uniform zero answers. |
| GEOM | `/dev/geom.ctl`, ioctl `0x80404702` (+0x77f–0x7fb), skipped when IsKratos is positive | **READ:** open/ioctl errors are logged and the boot goes on. For the first Lnc, a candidate for a missing device; do not require a host Sony disk. |
| Writable data | `/user/data` → `/data` nullfs (+0xa83), `/user/data/sce_logs` (+0x34a2a), `/system_data/settings`, temp/TRASH directories (+0x60b42e–0x60b51a ShellCore) | **READ:** nmount may fail without an exit; **ASSUMED:** the supervisor mounts both views before the start and provides write/rename/stat in the jail; a mount error does not mean tolerance of missing data. |
| User state and titles | `/user/home/%08x`, savedata/temp, `/system_data/savedata/%08x/db/user/savedata.db` (ShellCore+0x2538c), `/system_data/priv/mms/app.db` (+0xdba1d1), HTTP cache `/system_data/priv/home/` (+0x6095b1) | **READ:** these are consumed paths, not proof of a minimal DB image. **ASSUMED:** a compatible schema and user state are needed; do not treat empty directories as a working UserService/SaveData. |
| Read-only resources | `/system`, `/system_ex`, `/system/common/cert`, `/system/common/font2` (ShellCore+0x326773/+0x3276df); index `/system/priv/etc/index.dat` (+0x62310b), prefetch NPXS20001 (SysCore+0x2446), `/system_ex/mbus/app_info.dat` (+0x54c2b) | The index and prefetch have error and log paths. **ASSUMED:** mount a local RO dump; determine the requirement of each resource, font and certificate from a trace, not from the string alone. |
| Mbus | `/dev/mbus` O_RDWR (+0x6f3d9), 362/363 EVFILT_READ and EVFILT_REG_EV (+0x6f451/+0x6f4b5), a separate server 622 +0x7f059 | **READ:** the lack of the device ends the polling thread through +0x6f510, not the whole process directly. **ASSUMED:** needed for hardware events; the registration of `SceMbusIpc` alone does not mean that Mbus is ready. |
| SBL / authmgr | `/dev/sbl_srv` +0x8bdff; ioctl `0x40845301`/+0x8be77, `0xc0845302`/+0x8bf2a; `/dev/authmgr` +0x90406, `0xc0504104`/+0x9043f and `0xc0484102`/+0x904d6 | **READ:** the wrappers return errors for a missing fd/ioctl. No direct call to these helpers was found in the read boot main; this does not prove the absence of indirect calls. **ASSUMED:** a fake SBL with explicit semantics per operation according to 08; needed for the corresponding auth/licence/save functions; the hardness for Lnc alone has not been established. |
| Kratos diagnostics | `/dev/kratos_sbram` +0x32859 and +0x32992, ICC power-up cause +0x32980; flash `/dev/sflash0s0x0` +0xf93 | **READ:** sbram is conditional and tied to dump/log recovery; its absence has a diagnostic path. **ASSUMED:** dumps can be deferred, with the predicates and errors kept consistent; do not assume that a device is mandatory for Lnc. |
| Other hardware | Pad `/dev/hid` +0x286, VideoOut `/dev/dce` +0x2906 (S22); GnmDriver `/dev/gc`, audio/camera/hmd through libraries | **MEASURED S05:** the lack of some devices did not block homebrew. **ASSUMED:** no evidence of tolerance in ShellCore; provide mechanisms after the reachable path is confirmed, not a wholesale success stub. |
| Suspend | 614, K_sys+0x36190 → +0x29e0; SysCore+0x44d7 and +0x321d1 | **READ:** the suspend management paths have error checks; their execution during an ordinary boot was not shown. **ASSUMED:** defer suspend as a function and monitor a possible call; 614 does not replace the spawn mechanism. |
| Title / libraries | 585=0, libraries `/system/common/lib`; `/common`, `/common_temp`, `/priv/home`, `/sqlite`, `/app0`, `/savedata0` according to chapter 07 | **ASSUMED, adopted design:** jail/nullfs, without the random path of 602 and without PFS/PKG. Separate the requirements of the title from the earlier boot of services. |

## 4. Flags, semaphores and endpoints

**ASSUMED:** the objects have a shared, correct visibility scope in the jail, rights from authinfo, a waiting
time, counters, and a wakeup after the peer dies. Do not replace a wait with an immediate success.

| Object (**READ**) | Producer / consumer and evidence; consequence |
|---|---|
| `SceBootStatusFlags` | SysCore only opens it, at +0x94c; the producer before SysCore has not been established. 538–546 needed. A missing flag breaks the later gates despite the main going on. |
| Boot `0x40`, `0x2` | SysCore sets them after the Mbus initialization (+0x31eca) and after the audiod/compositor attempts (+0xbca); the first bit is read by ShellCore+0x581a5e. They mark reaching a point, not full hardware success. |
| Boot `0x400` | AvSetting+0x590–0x7dc: up to 10 WaitEventFlag attempts of 1,000,000 µs each, then an error; after success, create/connect `SceAvSettingIpc` (+0x90f/+0x930). SysCore+0xb5d ignores the Init result. The producer of the bit and of the server has not been established; do not set the bit without the service. |
| Boot `0x80`, `0x4000`, `0x80000`, `0x2000`, `0x20000` | SysCore §2 branches; `0x80` is also set after a start error or the shutdown of ShellCore. ShellCore+0x30bc6f/+0x30bc87 sets `0x4000`/`0x80` in the reboot path, so do not simply name them "Lnc ready". The producers of all normal transitions have not been established. |
| `SceTraceMemorySem` | Created by SysCore+0x989: attr `0x100`, init/max=1/1. |
| `SceSysCoreProcSpawnSema` | Created by SysCore+0x1d5b: attr `0x101`, init/max=0/1; child open/wait +0x2230/+0x2241, parent signal +0x1f89. |
| `SceSysCoreProcSema` | Created by SysCore+0x16a88; application child open/wait +0x17bb2/+0x17bc2. An error of creation goes to the fatal assertion +0x16aad → +0x2d730 → abort. |
| `SceSysCoreEventSemaphore` | Created by SysCore+0x27ee9; libSceSysCore+0x41b must open it at InitializeForShellCore; an error ends in abort +0x4bf. 549–556 needed, not only a local umtx. |
| `SceShellCoreModuleLoader` | ShellCore+0x608b99 creates the semaphore; the ModuleLoaderSync points wait at +0x608cb2. Without a worker and loaded modules, LnC is never reached. |
| `SceLncSuspendBlock%08x` | Title: SystemService+0x643c–0x64ac, S22; for a real appId other than −1 it opens the semaphore. Registering Lnc without it does not guarantee the start of the game library. |

Mapping of the servers **READ**, create from S22, completed with the ShellCore table order:

| Endpoint | Process + create; dependency |
|---|---|
| `SceMbusIpc` | SysCore+0x7f059; before ShellCore; a separate device transport of mbus does not replace 622. |
| `SceSysCoreApp`, `SceSysCoreApp2` | SysCore+0xc04b, names +0xd2be/+0xd378; libSceSysCore+0x3cd/+0x3e4 connects both before the LnC stage. |
| `SceLncService` | ShellCore+0x33b438; thread `SceLncIpcDispatch` +0x33b481. Requires success of the manager +0x32cb50 and a working 622. |
| `SceSystemStateMgr` | ShellCore+0x586f09; index 17, state and flags, later PostInit 72. |
| `SceAppMessaging`, `SceShellCoreUtil` | ShellCore+0x16cca0/+0x4465a5; indices 22/23. |
| `SceSaveData` | ShellCore+0xa3e0a; initialization from index 47, storage readiness separately. |
| `SceUserService` | ShellCore+0x5f25ca; worker after index 53, not an earlier stage of UserService. |
| `SceAppContent` | ShellCore+0x38c6; index 62. |

**ASSUMED, minimal kernel IPC:** the full create/connect/dispatch/reply/session-PID mechanisms, copying of
buffers between processes, sync/async, and queues/timeouts/disconnection from S22. The IPMI KID need not be
an fd; `procstat -f` will not enumerate the servers. The early register needs further handling:
`GetAppStatus` 0x30013 should give the real process data (12 B), the method result and actual-size, not three
zeros. Later services need their own API attempts, not just a connect.

## 5. What can be omitted without changing the executable

| Subsystem | **READ**: condition or reaction; **ASSUMED**: decision for the first attempt |
|---|---|
| orbis_audiod | SysCore+0x98da–0x9902: a failed spawn is logged, and it goes on to the compositor. A missing ELF/ENOENT may serve for a Lnc attempt without audio; tolerance in the ShellCore clients is unconfirmed. |
| GnmCompositor | +0x9958–0x9994: the error is logged, the helper returns 0. A candidate for omission of the process, but not of the GNM/dmem libraries, nor proof of a no-GPU mode in ShellCore. |
| SceVdecProxy, SceVencProxy | +0x99fa/+0x9a68: spawn errors logged, the final helper result 0. Started later through +0x1276; defer decoding/encoding, and measure the effect on boot/wait and on the recipients. |
| decid | +0x159e–0x15b6: the DevKit/AssistMode/link condition branch, not a mandatory retail start; helper +0x9b26 logs the error and returns 0. **MEASURED:** no `system/sys/decid.elf` in the examined dump. Keep a consistent retail profile; do not add an artificial daemon. ShellCore has a separate DecidServer in the table. |
| fs_cleaner, fmemstats | +0x1180–0x1276: a second condition, among others DevKit; start errors are logged. Candidates for deferral; test under the supervisor, and do not confuse them with storage readiness. |
| GEOM/sbram/deci/host fuse | GEOM has a further branch after an error; sbram paths for dumps; deci and `/host*` depend on the machine type. Without a debug hardware implementation, if the profile does not enter them; the console is still required. |
| AvSetting, Mbus, AppMgr, UserService, storage | No safe omission of the whole has been shown. AvSetting has a real gate and IPC, AppMgr a fatal error, Mbus its own workers. They must work, or have an individually confirmed tolerance; the supervisor's profile does not turn off their code inside a Sony process. |

**READ/ASSUMED:** no configuration disabling all of these subsystems was found.
`syscore_appmgr_debug_config.ini` (+0x2d44e) is a conditional debug configuration of the app manager, not a
demonstrated service switch. The key `0x7802c801=1` disables exactly the target of the spike.
`/SceSysAvControl.elf` under SysCore+0x9869 is an element of the PID → path mapping, not a demonstrated spawn
call or an identification of the `SceAvSettingIpc` provider. A trial with a missing auxiliary ELF is a test of
a documented error branch, not a new service. Not launching a process from the start differs from its later
death: there is a check of daemon PIDs (+0x9c60); its full restart/failure policy has not been closed.

## 6. PID 1 and init — conditional verdict

**READ:** in the checked entry, main, spawn and waiter of SysCore there is no test `getpid()==1`. There is no
import of getppid in either executable. Its own PID serves for the log (+0x4ee), appinfo (+0x2250) and
`debug.tentativeppid` (+0x9b1), not the constant 1. `wait4(-1)` (+0x32686) works for the children of an
ordinary process. The error of writing tentativeppid is logged, but its adoption semantics are not established.
This is a limited static review, not proof of the absence of a hidden requirement in the libraries or the kernel.

**ASSUMED — working decision:** run SysCore with PID ≠ 1 under one opsupervisor. The demonstrated dependencies
concern the process contract and the boot state, not the PID number itself. Independence from an earlier init
has not been proven: the producer of the flags/budget must be identified, the readiness of AvSetting checked,
and grandchild adoption verified. The supervisor collects orphans; SysCore should keep ordinary parenthood and
wait for its own children. `PROC_REAP_ACQUIRE` does not automatically give Sony the tentativeppid semantics.
The jail has no separate PID numbering of its own, nor an "own PID 1", by itself. S23 does not close the S15
risk from chapter 15, especially for PS5 7.00. Plan B from S15 requires a separate decision after a negative
measurement, not an architecture change based on static analysis of PS4 alone.

## 7. Plan to reach a working SceLncService

The steps below are **ASSUMED**: a future sequence of experiments; nothing was run here.

1. Establish the start contract init → SysCore: producer/name/attributes/initial bits of the flag, budget,
   argv, environment, cwd, fd, authinfo and process type. Criterion: a trace of producers and consumers,
   without guessing the bit `0x400`; the original provider `SceAvSettingIpc` is identified.
2. Build the tree profile from 07 and the list of libraries of both ELFs, including K_sys, priv and 594.
   Criterion: all reachable imports tied to the correct image, TLS/procparam correct; missing resources have a
   concrete path and reaction, not a generic success.
3. Verify separately the mechanisms of flags/sema/622 and rfork+exec+kqueue, and the budgets/authinfo.
   Criterion: two processes communicate, exec/exit wakes the parent, timeout/EINTR and errors work, and
   SetBudget selects an existing budget; the input profile matches the data from step 1.
4. Run SysCore as a child of opsupervisor, PID > 1, with the prepared state and mounts. Criterion: reaches
   +0x31eca and +0xf3d3, with live dispatchers SysCoreApp/App2/Mbus, and no assertion; `/data` and `/user/data`
   show the same data despite a possible error of a repeated nmount.
5. Allow the original spawn of ShellCore by the default path (start key 0, no override). Criterion: the parent
   leaves through kevent, the child passes exec under the budget/identity, AppMgr connects both SysCoreApps and
   opens EventSemaphore; no abort at +0x608ce8.
6. Trace stages 0–13 and the workers ModuleLoader, LoginMgr, LncManager/AvSettingEventHandler. Criterion: success
   of +0x32cb50, create +0x33b438 and a live `SceLncIpcDispatch`; on error, record the first unmet condition,
   complete the mechanism or resource, and repeat.
7. From an independent client with the identity of the title, perform connect and sync `0x30013` through 622.
   Criterion: a correct result, 12 B and actual-size for the real PID/appId, the suspend semaphore, repeatability
   after disconnect/reconnect, and a working heartbeat of both processes.
8. Continue the table to the services from §4, and check UserService Initialize/GetInitialUser, AppContent
   Initialize, SaveData Initialize, and selected operations of the remaining endpoints. Criterion: no
   discrepancies in user state or storage; the first Lnc does not count this step.
9. Only on a working base, remove the auxiliary processes from §5 one at a time; compare endpoints, flag times,
   errors, workers and heartbeat. Criterion: identical results of the tests from steps 7/8, no retry or watchdog
   loop; then a trial of failure and recreation of the tree by the supervisor, and orphan adoption.

## 8. Console observations that will confirm or refute the model

**ASSUMED — future read-only observations**, according to the method of S15, adapted to PS4 tools:

- A process list at several points of the boot: PID/PPID, name, authid/type, budget, SID/PGID, threads and wait
  state. Look for SysCore → ShellCore, audiod/compositor and the later proxies; establish the actual init/parent
  of SysCore, and whether an AvControl process existed. The final snapshot alone does not reconstruct the start
  order, nor the process that created a flag and has already exited.
- Open fds of both processes (`procstat -f` or an equivalent reading): path, mode, type, device,
  inheritance/CLOEXEC, cwd/root; in particular console/deci, mbus, sbl_srv, authmgr, kqueue/pipe, dmem, the
  `/system_data` databases and the `/user` files. GEOM and sbram may be open only briefly: no fd after boot does
  not prove that the device is superfluous.
- Tie the fds to the log of open/ioctl/read/write/kevent and their results, by module+offset; distinguish a failed
  attempt, a stale open fd and a conditional path. Observe flags/sema by name, with bits/counters, the PID of the
  creator and the waiting times; IPMI separately through 622, because it is not a list of sockets/fds.
- A successful connection of the title to each endpoint, the PID of the server from the session/diagnostics of
  622, dispatch/reply and the API result. For Lnc specifically `0x30013`, appId, 12 B, actual-size; keep only
  facts, names and metadata, without firmware bytes, user data or decompiled code in the repository.
- Compare the course with PID ≠ 1 in OpenProspero against the PS4 reference, including the death of a child and a
  grandchild. The reference results alone will not prove that SysCore tolerates another PID; this condition is
  checked only by a separate experiment under the supervisor. Until then, the verdict of §6 remains ASSUMED.
