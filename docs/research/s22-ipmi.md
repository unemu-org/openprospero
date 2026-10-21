# S22 — IPMI 622 and SceLncService on PS4 11.00

Spike `op-5ry.57`, branch `spike/s22`, 2026-10-20. Local analysis only.

## 1. Evidence and result

- **READ** means a read of the decrypted 11.00 image; `Ipmi+0x…` is a VA relative to the base of
  `system/common/lib/libSceIpmi.sprx`. Abbreviations of other libraries work the same way;
  `ShellCore` = `system/vsh/SceShellCore.elf`, `SysCore` = `system/sys/SceSysCore.elf`.
  The instruction offset is a reference, not a fragment of Sony's implementation.
- **MEASURED** means an existing measurement record or a local comparison of files;
  this spike did not run a VM, the console or network connections.
- **ASSUMED** means a conclusion, a design, a predicted cost, or something that needs measurement.
- **READ, project sources:** chapters [08](../architecture/08-services-ipc.md),
  [11](../architecture/11-contracts.md), [README](../architecture/README.md),
  [ADR-010](../adr/ADR-010-minimum-moving-parts.md), [S05](s05-init-libkernel.md).
  Orbdata was read through `git show` at `contracts/orbdata.lock`:
  `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, without using working-tree changes.
  `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x2010]` gives 622,
  `core.json#functions.Hk7iHmGxB18.syscalls` gives the instruction `0x201a`;
  **it does not establish the arity of the kernel call** (`kernel_arity=null`). The C++ names from the
  local `external/ps4libdoc` are help for identifying NIDs, not a measurement of 11.00 behaviour.

**READ (Ipmi+0x3ee0–0x5a98): IPMI is Sony's own kernel transport through 622.**
It is not the IPMI server-management protocol here, nor RPC over a Unix socket.
**READ (ShellCore+0x33b359, +0x33b438): `SceLncService` registers ShellCore.**
**ASSUMED: for the first host result, choose a small replacement service with the real 622 transport;
running all of ShellCore extends the problem to booting the system.**

## 2. Syscall boundary and operations

**READ (libkernel+0x2010–0x2026; Ipmi+0x3f17–0x3f46, +0x4700–0x4766):**
library calls have the form `ipmimgr_call(op, kid, result32*, args*, argsSize, cookie)`.
C ABI registers: `rdi,rsi,rdx,rcx,r8,r9`; the stub moves `rcx` to `r10` before 622.
`cookie` is usually `0xdeadbadecafebeaf`, but for invoke/result it is sometimes the method/context number.
It must not be treated as a constant required for every operation (**ASSUMED: the role of validation is unknown**).
There are three results: the syscall status/`errno`, the 32-bit operation result under `result32`,
and a separate result of the server method. After a syscall error the library converts `errno` to
`sceKernelError`; after success it reads `*result32`, initially set to −1.

In the table, all numbers, sizes of the external block and offsets are **READ in Ipmi**.
The names describe the library's use, not a read dispatch table of the kernel.
`—` means no block; the sizes are not limits on message data.

| Op (hex) | Block B | Meaning visible to client/server | Wrapper +offset |
|---|---:|---|---|
| 0 | 24 | create server | 3ee0 |
| 1 | — | destroy server | 3f60 |
| 2 | 24 | create client | 3fd0 |
| 3 | — | destroy client | 4050 |
| 4 | 16 | create session | 40c0 |
| 5 | — | destroy session | 4140 |
| 10 | 0/64 | diagnostics: event identifier in `kid`, optional record | 5070 |
| 201 | 32 | receive request by the server dispatcher | 41b0 |
| 202 | 24 | wake/stop the dispatcher | 4270 |
| 400 | 32 | client connect, handshake data and server result | 42f0 |
| 212 | 4 | response to connect in the dispatcher | 43f0 |
| 302 | 8 | getClientPid of a session | 4470 |
| 303 | — | session operation; wrapper without a found call | 44f0 |
| 310 | 8 | client disconnect | 4560 |
| 222 | 4 | response to disconnect in the dispatcher | 4610 |
| 320 | 48 | invoke sync, input/output arrays, method result | 46c0 |
| 232 | 24 | server sync response | 4790 |
| 241 | 48 | invoke async, context and notification | 4850 |
| 242 | 32 | server async response | 4920 |
| 444 | 4 | async context handling in the dispatcher; detail not established | 49f0 |
| 243 | 40 | tryGetResult async | 4a60 |
| 251 / 252 | 40 / 32 | getMsg / tryGetMsg of a client | 4b30 / 4c00 |
| 253 / 254 | 32 / 24 | sendMsg / trySendMsg of a session | 4cc0 / 4d80 |
| 456 / 457 | 40 / 32 | getMsg / tryGetMsg of a session | 4e30 / 4f00 |
| 255 | 4 | emptyMsgQueue of a session | 4fc0 |
| 463 / 464 | 8 / 8 | peer metadata / isPeerPrivileged | 50f0 / 5170 |
| 465 | 8 | getServer of a session | 51f0 |
| 466 / 467 / 468 | 8 / 8 / 8 | getUserData of server / client / session | 5270 / 52f0 / 5370 |
| 469 / 46a / 46b | 8 / 8 / 8 | diagnostic information about objects | 53f0 / 5470 / 54f0 |
| 490 / 491 | 40 / 32 | waitEventFlag / pollEventFlag of a client | 5570 / 5640 |
| 492 / 493 | 24 / 16 | additional flag operation / setEventFlag of a session | 56d0 / 5750 |
| 520 | — | terminateConnection of a client | 57d0 |
| 271 / 372 | 8 / 8 | GetIpcBlockerPid / ByAppId | 5840 / 58c0 |
| 473 | 16 | RaiseExceptionToPid | 5940 |
| 12d / 12e | 4 / — | StartDump / PauseDump | 59c0 / 5a40 |

**READ (Ipmi+0x421f–0x423c, +0x4390–0x43be, +0x4742–0x475f):** selected operations repeat the call
after `EINTR` (`0x80020004`); connect also handles `0x80020025`, depending on a time pointer.
Returning an immediate success instead of waiting does not reproduce this contract.
**ASSUMED:** the table covers the operations found in this library; it does not prove the absence of
private operations in other firmware components.

## 3. Argument blocks, buffers and objects

The fields below are **READ**; `ptr/u64` take 8 B, `u32/i32` 4 B, pointer alignment 8 B.
Empty spaces between the writes have no established meaning.

| Op | Fields of the `args` block (offset → content) | Ipmi source |
|---|---|---|
| 0 / 2 | +0 address of the C++ object in the process; +8 name ptr; +16 config ptr | 3ee0 / 3fd0 |
| 4 | +0 address of the session object; +8 config ptr; `kid=−1` | 40c0 |
| 400 | +0 connect data ptr; +8 data size; +16 server-result ptr; +24 timeout ptr | 42f0 |
| 201 | +0 receive buffer ptr; +8 capacity; +16 control record ptr; +24 optional pointer | 41b0, 1d90–1de1 |
| 320 | +0 method u32; +4 input count; +8 output count; +16 DataInfo ptr; +24 BufferInfo ptr; +32 method-result ptr; +40 u32 flag | 46c0 |
| 232 | +0 method result i32; +4 parameter u32; +8 BufferInfo ptr; +16 buffer count u32 | 4790, 3a60 |
| 241 | +0 method u32; +4 event index u32; +8 event bits u64; +16 input count u32; +24 DataInfo ptr; +32 context-out ptr; +40 u32 flag | 4850, cd0 |
| 243 | +0 context u32; +4 parameter u32; +8 method-result ptr; +16 output count u32; +24 BufferInfo ptr; +32 u32 flag | 4a60, db0 |
| 251 / 252 / 456 / 457 | +0 queue index u32; +8 buffer ptr; +16 size-out ptr; +24 capacity u64; only the blocking variant: +32 timeout ptr | 4b30–4c80, 4e30–4f80 |
| 253 / 254 | +0 queue index u32; +8 data ptr; +16 size u64; only send: +24 timeout ptr | 4cc0–4df0 |
| 490 | +0 index u32; +8 bits u64; +16 mode u32; +24 result-bits ptr; +32 timeout ptr | 5570 |
| 493 | +0 index u32; +8 bits u64 | 5750 |

**READ (Ipmi+0x44c–0x5c4, +0x1913–0x1962, +0x385e–0x386e):** the config passed to the kernel
contains its own size: server `0x38`, client `0x150`, session `0x10`.
Client: +0 size u64, +8 sync count u32, +0x10/+0x18 sync capacities u64,
+0x20 async count u32, +0x28/+0x30 async capacities u64, +0x38 queue count u32,
+0x40…0x13f capacity table, +0x140 parameter u32 from public config+0x1c,
+0x144 flag u32 from config+0x19, +0x148 userData ptr.
Server: +0 size, +8/+16 capacities, +24/+28/+32 flags u32,
+40 userData ptr, +48 event-handler ptr. Session: +0 size, +8 userData ptr.
**ASSUMED:** the meaning of all the flags and the maxima imposed by the kernel remain open.

**READ (Ipmi+0x926–0x965, +0x97a–0x987):** `DataInfo` is a ptr/size pair (16 B),
`BufferInfo` has ptr/capacity/actual-size (24 B). The simple invoke variant builds one descriptor each;
after the reply it writes the actual-size back to the caller's argument.
**READ (Ipmi+0x1230, +0x12c0, +0x1410):** client object memory is estimated at `0x1000`, queues at
`(payloadSize+16)*count`, server scratch at `max(config[0],config[8])+0x100`.
These are library rules, not proof of kernel limits.

**READ (Ipmi+0x278, +0x5cc–0x5d5, +0x386e–0x387d):** KID is a 32-bit field; the value −1 means no object,
a negative result is an error; success passes a signed ≥0 test.
**ASSUMED:** the allocation of KID bits (type, index, generation), sharing between processes and the
duplication policy do not follow from these wrappers; the handle must stay opaque.
There is no basis for decoding `0x8002004e` as a client number: it is a SCE error with errno 78.

**READ (Ipmi+0x1300–0x1359, +0x710–0x750, +0x1d50–0x1e8e, +0x35d0–0x3875):**
create sets up the kernel object, and connect separately binds the client to the named server;
the dispatcher receives the request, handles the session and calls the callback in userspace.
Invoke carries descriptors and data to the server, blocks the client for a sync reply, or returns
a context for later pickup for async. The session gives the peer PID and the binding to the server.
**ASSUMED:** the kernel must move data between address spaces; a client pointer must not be dereferenced
in the server process. The full dispatch record, cancellation rules, limits, and the error code for a
missing server have not been established — this is not yet a complete contract.

**READ (Ipmi+0x5570–0x5796; SystemService+0x643c,+0x6479; UserService+0x1b5d):**
IPMI session flags are operations 622; next to them the libraries use ordinary Sony flags and semaphores.
**READ (libkernel+0x1890–0x1990,+0x19f0–0x1ad0):** the related numbers are 538–546
(event flag), 549–556 (sema); +0x1690: 454 (`_umtx_op`), +0x1590: 432 (threads),
+0x1390/+0x13b0: 362/363 (kqueue/kevent), consistent with the orbdata pin and S06.
No second transport syscall was found in the Ipmi path; 532/RegMgr and `/dev/mbus`
are separate interfaces (**READ: SysCore+0x6f3d9; S06**).

## 4. Who exposes services

Below, **READ** means the configuration flow to `IPMI::Server::create`, not the mere presence of the text.

| Endpoint | Process, name/config → create |
|---|---|
| `SceLncService` | ShellCore+0x33b359 → +0x33b438; dispatcher thread +0x33b481 |
| `SceAppMessaging` | ShellCore+0x16cc1e → +0x16cca0 |
| `SceShellCoreUtil` | ShellCore+0x446548 → +0x4465a5 |
| `SceSystemStateMgr` | ShellCore+0x586ed3 → +0x586f09 |
| `SceUserService` | ShellCore+0x5f2591 → +0x5f25ca |
| `SceAppContent` | ShellCore+0x3851 → +0x38c6 |
| `SceSaveData` | ShellCore+0xa3db7 → +0xa3e0a |
| `SceNpMgrIpc` | ShellCore+0x6a0622 → +0x6a06c2 |
| `SceNetCtl` | ShellCore+0x2d548b → +0x2d552d |
| `SceSysCoreApp` / `SceSysCoreApp2` | SysCore+0xd2be/+0xd378, shared create +0xc04b |
| `SceMbusIpc` | SysCore+0x7f059; Mbus client +0x3307,+0x33a1 |

**READ (Ipmi+0x1460,+0x1610,+0x1962):** the public create builds the library object,
and operation 0 registers the name and configuration in the kernel. **ASSUMED:** object names must
have a scope consistent with the jail/authinfo; do not create an additional bus or a service-policy
registry. The endpoint lookup through 622 is part of Sony's mechanism and is required.

## 5. The host path and an ordinary game

**MEASURED (S98-17 §18, an existing run):** 24 preload attempts, then create of `SceLncService` gives
ENOSYS and SIGILL `0x80026c318`. The preload alone does not prove a connection to all services;
a loading error of NpCommon/Dipsw additionally limits that path.
**READ (Ipmi+0x5cc,+0x134d,+0x2da–0x318):** create writes the error as the KID, cleanup goes into a
destructor waiting for −1, logs an undestroyed object, calls DebugRaiseException `0xa002031e` and
executes `ud2` at +0x318. **ASSUMED, a very strong match:** the base of Ipmi is `0x80026c000`;
RIP and two logs identify this path. Without a VM map it is not possible to reconstruct the base
independently from the 24 module names and their dependencies alone.

**READ (SystemService+0xa2,+0x40af,+0x5890,+0x6210,+0x622e,+0xcaa0):** module_start initializes Lnc,
creates a client, connects without data, and queries `0x30013` (`GetAppStatus`): no inputs, one output
buffer of 12 B, a separate i32 result. The first i32 of the reply is remembered as appId (+0x63df);
the value −1 bypasses part of the suspend handling.
**READ (+0x63f6–0x64ac):** other values require a local mutex/sema, opening
`SceLncSuspendBlock%08x` through 551, and another local semaphore.
**READ (ShellCore+0x333ef0 → +0x12cc0, table +0xe2591c):** the server routes `0x30013`
to +0x12d80 → +0x337830, and sets actual-size 12 (+0x12fa6). It uses the session PID and appinfo
(+0x33788b–0x3378a3; libSceSysCore+0xf25), and the reply copies from the fields of the internal state
+0/+4/+0x88 (ShellCore+0x30595a–0x305973). It is not a constant reply to every connection.
**ASSUMED:** the minimal correct reply is the real appId of the process and two further fields measured
on the console, method status 0 and actual-size 12; do not write three zeros "on trial".

| Library / condition | Endpoint and request; data; reaction to error (**READ**, offsets) |
|---|---|
| Sysmodule | No direct IPMI import; it loads libraries through libkernel (Sysmodule+0x108 PLT). Their start runs IPC; there is no basis for assigning the Lnc method to Sysmodule. |
| SystemService, later module_start | After a successful get_authinfo (+0x2b31c) and the appropriate classification: `SceShellCoreUtil` create/connect (+0xe55f,+0xe5be,+0xe5fb), then `SceAppMessaging` (+0x521a,+0x528c,+0x52ba); connect without data. Results of helpers do not stop module_start (+0x40af–0x40e3), but an error of create in Ipmi may trigger the described fatal destructor. |
| SystemService, system state | module_start opens flags, without an immediate `SceSystemStateMgr` client (+0x18d50); the client is created later (+0x18c97,+0x18cde). Missing flags are returned from the helper; module_start still returns 0. |
| UserService, explicit Initialize | `SceUserService`, create/connect without data (+0x1ba3,+0x1bee,+0x1c1d); then the queue 0 is drained: events of 8 B (+0x1da0). GetInitialUser: cache or sync `0x30011`, no input, output userId 4 B (+0x3e00,+0xd00). Initialization returns errors (+0x1d21…); create may die earlier in Ipmi. GetLoginUserIdList reads the cache (+0x2c00). |
| AppContent, loading and Initialize | Constructor +0x15f0 → +0x1a00: `SceAppContent` create/connect without data (+0x1a70,+0x1aae,+0x1ad8). Initialize: `0x20000`, SDK input 4 B and a 32 B parameter, output 40 B (+0x1e0–0x249). The create helper logs the error and continues (+0x1ab3); this is not evidence that a missing service is safely tolerated. |
| SaveData, explicit Initialize | `SceSaveData` (+0x10e3f,+0x10e97), connect with 20 B: the first i32 from the init parameter, the rest zeroed (+0x10d84,+0x10daa,+0x10eb6). An error starts cleanup and returns as an API error (+0x10f70). The full set of mount/initialize methods has not been established. |
| Pad / VideoOut | No direct IPMI imports in these images. Pad opens `/dev/hid` (+0x286), VideoOut opens `/dev/dce` (+0x2906), creates equeue/thread (+0x9b0,+0xf38). Further IPC goes through dependencies, e.g. Mbus/AvSetting; "VideoOutServiceThread" is a thread name. |
| NpManager, module_start | +0x27060 → +0x1b4d0; memory initialization may end the path before IPC (+0x1b5c1,+0x1b5d2). `SceNpMgrIpc` create/connect without data (+0xd44d,+0xd4d3,+0xd4f1); separately `SceNpService` through helper +0x24f30. Errors return; there is no proof that the S98 log reached here. The NP protocol has not been established in full. |
| Mbus / AvSetting / NetCtl, when used | `SceMbusIpc` (+0x3307,+0x33a1), `SceAvSettingIpc` (+0x422,+0x90f), `SceNetCtl` (+0x1a61,+0x1a9d). AvSetting opens `SceBootStatusFlags` before create (+0x494); missing flags may prevent IPC. NetCtl connect without data (+0x1ac2). The methods and conditions are not a full trace of a game. |
| libSceSysCore, explicit Initialize | `SceSysCoreApp` (data relocation +0xc038 → +0x4140), create/connect (+0x2b4,+0x2d4). An error of create leads to abort (+0x38e); the import of this library alone does not prove that Initialize runs. |

**MEASURED (local SELF comparison):** the current `~/src/orbkit-dev/obj/exp-host/eboot.bin` has SHA256
`07924ba6bb4bdce493216cf1b4757a31ae9673bce20b8a5543faa5a08084e758`; its four SELF data segments match
`exp_host.oelf` from that directory byte for byte.
**READ (host+0x10eb0–0x10f12):** main selects the experiment, opens the log, runs it, and sleeps;
without its own opening of Pad/VideoOut/SaveData. The DT_NEEDED of the host points only to libkernel.
**ASSUMED:** the minimum should be defined for `hello601` → `run.end`; a GPU experiment or an IPC test
may need more. An ordinary game calling user, save or NP APIs has a wider graph; there is no single
universal set of start methods resulting from the preload list.

## 6. Cost of the originals

**READ (SysCore+0x945,+0x989,+0xa83,+0xc64,+0xcb7):** SysCore already expects `SceBootStatusFlags`,
semaphores, a budget and the mount of `/user/data`, and then starts `/system/vsh/SceShellCore.elf`.
**READ (+0x980f–0x9acb):** it also starts orbis_audiod, GnmCompositor, SceVdecProxy, SceVencProxy and decid.
**READ (+0x77f,+0x32859,+0x6f3d9,+0x8bdff,+0x90406):** further paths touch
`/dev/geom.ctl`, `kratos_sbram`, `mbus`, `sbl_srv`, `authmgr`.
**READ (SysCore+0x925,+0x1d1e,+0x16ab9,+0xbf23; imports):** budgets, spawn/exec, process supervision
and its own servers come in. Links to syscall numbers: 568/569/571/609 (budgets), 587/607/610 (authinfo/type),
614 (prepare suspend), according to the libkernel wrappers described in S06; this is not a measured set
executed during boot.
**MEASURED (ELF count):** SysCore has 21 DT_NEEDED and 387 PLT relocations, ShellCore 47 DT_NEEDED and
2019 PLT relocations. These are not numbers of required syscalls.
**READ (ShellCore+0x33b438,+0xa3e0a,+0x6a06c2,+0x4465a5):** Lnc shares the process with the write
services, NP and ShellCoreUtil. **ASSUMED:** the original gives the widest protocol compatibility, but at
the cost of reconstructing the boot chain, devices, user state and system data; the closure of dependencies
and the possibility of disabling all superfluous subsystems have not been shown.

## 7. Kernel mechanisms, minimum and recommendation

**ASSUMED — scope of the mechanism implementation:** 622 in `sys/compat/sce`: objects with a type, an owner
and references; create/destroy, endpoint lookup, connect/accept/disconnect, sessions/PID/authinfo,
copying of descriptors and data, queues with limits, sync request/reply, async context/result,
session flags, timeout/EINTR, closing and waking after the peer dies. Use FreeBSD locks and wait queues;
additionally run flags 538–546 and semaphores 549–556. Confirm the dispatcher record, error codes and
limits before declaring the contract implemented.

**ASSUMED — minimum for the first host result:** for the S98 path, `SceLncService` with connect and
sync `0x30013`, the app status reply, and a suspend semaphore for appId. For a correct authinfo of an
ordinary title, add at least connect to `SceShellCoreUtil` and `SceAppMessaging`; the flags
`SceShellCoreUtilAppFocus`, `SceShellCoreUtilCtrlFocus`, `SceShellCoreUtilPowerControl` and the SHM
`/SceShellCoreUtil` (READ: SystemService+0xe666–0xe74a). `SceSystemStateMgr` initially requires the flags
`SceSystemStateMgrInfo`/`SceSystemStateMgrStatus` (READ: SystemService+0x18d71–0x18d98); the necessity of
its RPC for hello601 has not been shown. NpManager, after the missing modules/memory are fixed, may add
`SceNpMgrIpc`/`SceNpService`; do not treat the currently skipped initialization as proof that these
services are superfluous. This is a lower bound and a candidate for measurement, not a promise of
`run.end` without the next trace.

**ASSUMED — recommendation (b):** one process of open services replacing the needed slice of ShellCore,
many original 622 endpoints, without an additional protocol or replies encoded in the kernel. To start:
connect/status and the required synchronization objects; the other methods with an explicit, confirmed
error instead of an empty success. Cost: a transport of medium/high complexity in both variants; a small
slice of Lnc means a smaller service cost, but the risk of misrecognized fields/state and continuous
expansion for games. Variant (a) has a high cost of boot integration and a much larger surface of
dependencies; keep it as a reference profile after the mechanisms are implemented. This is a proposal for
an architectural decision against the default "original first" in chapter 08, consistent with the goal of
ADR-010.

## 8. Console experiment to confirm the ABI (design, ASSUMED)

Not executed, and no code was added. A future `tests/experiments/s22_ipmi.c`, selected by
`/data/opexp.cfg` as `s22_ipmi`, an ordinary host TMPS10054, with the result in `/data/opexp.log` in the
style of the existing experiments: `run.begin`, timestamp/firmware, `run.call`, `run.end`.

1. Record the module map and resolve `Hk7iHmGxB18`/the public Ipmi exports through dlsym;
   compare the base and the stub offset. Do not replace the console's global syscall table.
2. Using the public `IPMI::Client`, construct a correct `SceLncService` client, connect without data,
   and perform only the read `0x30013`. Record the transport result, server result, the real 12 B of the
   reply, actual-size, KID and timings; then disconnect/destroy.
   The read confirms three result channels and removes the unknown of the two status fields.
3. A separate run: an own endpoint `OpS22Echo` and two threads with the public Server/Client; the harness
   wrapper writes six arguments before delegating to the real 622. The server answers sync echo, async echo
   and the handshake with the known status −7. Buffers with canaries, lengths 0/1/15/16/17, one and two
   descriptors; also record the receive record of the dispatcher. Registration may give EPERM in the game
   process — keep that result, do not replace it with an assumed success or with a requirement to raise the
   host's privileges.
4. For our own handles, check a full/empty queue, poll/wait/set, a finite timeout, disconnect and re-create.
   One controlled error per run: a wrong block size, a nonexistent own name, a stale KID; the raw syscall
   result, errno and output pattern. After a raw create error, do not run the C++ destructor with a wrong KID.
5. In the next stage, two echo processes confirm the isolation of pointers, the peer PID and the exit cleanup;
   two threads in the host do not prove this. Compare raw 622 with the public wrapper, including the
   cookie/argument 6, before freezing the prototype and the layouts in contracts/orbdata.
   Do not call dump/raise, launch/kill, or methods that change the state of Sony services.
