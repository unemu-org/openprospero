# T2 — r39: App2 succeeds; NetCtl unwinds before NP Web API abort

2026-10-22; PS4 11.00; research only. **MEASURED** means the supplied
OpenProspero capture, **READ** means local firmware/orbdata/source inspection,
and **INFERRED** means a conclusion from them. **ASSUMED** explicitly marks an
unsettled implementation choice, not retail evidence.

R = `~/src/orbkit-dev/obj/s24/runs/r39-in6/`; F =
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`. Kernel input is the supplied
`tmp/integ6` integration, including measured service authinfo and AV started
with `--pre`. Source was read in the sibling `openprospero-integ` worktree.
The requested IPMI plan and measured-authinfo note exist there, but are absent
from this diagnosis branch. References to them below describe those inputs.

Firmware references are `read:<module>@11.00#<image-relative virtual offset>`.
H means SceShellCore, N means libSceNet, W means libSceNpWebApi2, and C means
libSceNpCommon. Executable offsets subtract `0x400000`; library runtime bases
come from R/trace.txt. No firmware bytes or disassembly are reproduced.

## Progress past r34

**[E1, MEASURED]** R/trace.txt:3167–3219 identifies the endpoints and results:

| Trace ms | ShellCore main TID 100132 | Result |
|---|---|---|
| 8724–8726 | Create/connect `SceSysCoreApp`, client `0x14` | Transport and handshake zero |
| 8726–8727 | Create/connect `SceSysCoreApp2`, client `0x16` | Transport and handshake zero |
| 8727–8733 | App2 sync method `0xaa120012` | Transport/result32 zero; server replies `0x232` on session `0x17` |

SysCore queries that session's PID **twice** during the method, rather than
r34's single guard query. It creates the Appmgr watchdog and logs
`Add event : pid=0x551` (R/terminal.txt:34). ShellCore records AppMgr
initialization, continues into UserService, and publishes SystemLogger,
LoginMgr, Lnc, AppMessaging, ShellCoreUtil and many later servers
(trace.txt:7097–8625). ModuleLoaderSync now reports **0 ms**, versus r34's
approximately five seconds.

**[E2, READ + INFERRED]** The initializer's success/error split remains
libSceSysCore+0x433, described in [r34 E7–E9](t2-diag-r34.md).
Subsequent AppMgr/service initialization establishes that the **App2 method
now succeeds**, beyond just successful transport. The separate method-result
word is still not printed. The second PID query and registration are consistent
with passing the caps[0].bit62 guard and entering the implementation.
The supplied measured-authinfo policy (`op-mol.33`) supplies that bit.
This run does not validate r34's connected-client `0x310` error-cleanup path;
earlier disconnected-client cleanup calls still occur.

**[E3, MEASURED]** ShellCore reaches run-level **10 → 80**, attempts
`NPXS20001` Shell UI, continues through UserServiceServer, DbPreparation,
ScreenShotServer, AppContent and NpEntitlement, and opens app.db successfully
(terminal.txt:153–204). Shell UI does **not** execute: its app0 mount fails
with ENOSYS, propagated as `0x80a40017` (terminal.txt:169–177;
trace.txt:8383–8387). A service's timing line alone does not establish success;
the same log explicitly reports failed Net, PsnCore and other initializers.

## Termination and the first causal failure

**[E4, MEASURED]** The fatal diagnostic is
`np_webapi2.cpp:118`, checking `s_pushConfigs[group].npPush2LibCtxId > 0`
(terminal.txt:204). At **9233 ms**, ShellCore sends itself signal **10**
(trace.txt:8708). The core's main-thread PC is **0x800979954**, TID 100132,
SIGBUS (cores.txt:222–233). With libc base `0x800944000`, that is
libSceLibcInternal+0x35954, the deliberate `abort` trap already identified
in r34. Kernel log line 101 confirms signal 10 and a core dump; trace lines
8956–8957 record core-producing exit at **9659 ms**, then SIGCHLD to SysCore.

**[E5, READ]** W+0x5160 (`sceNpWebApi2IntInitialize`) obtains process/app
status, reads the Push2 context at W+0x28040, and requires it to be positive
(+0x51e1–0x522a). Failure prints the assertion and calls `sceNpPanic`.
The other initialization entries share the same assertion, including the
group-selecting entry +0x5290. C+0x5de0 implements `sceNpPanic` by calling
imported `abort`. W+0x4f30 is the earlier two-group Push2 setup entry;
W+0x5bb0 → +0xb7a0 calls `sceNpPush2Init` and stores a successful positive
context, with failure cleanup. It is reached from H+0x68ba36 only after
earlier PsnCore initialization succeeds.

**[E6, MEASURED + READ]** The first failure on the established causal chain
is **network interface configuration**, not the last unknown syscall:

1. At **9050 ms**, ioctl **`0x8080691a`** on fd 14 fails **EPERM**
   (trace.txt:7509–7512). N+0x128a0 is `sceNetConfigSetIfaddr6`;
   its helper issues this ioctl at +0x12a30 and converts a negative return
   to **`0x80411307`** at +0x12a3a.
2. H+0x60949e calls the NetCtl initializer +0x2d7f90 → +0x2da5e0.
   Its mandatory call at +0x2da88b reaches +0x2dc140, which requests
   **interface 0, `::1`, prefix 128** at +0x2dc210. The negative result
   takes cleanup +0x2dc367, then +0x2da896. NetCtl's initialized byte
   H+0x140c532 is set only on successful return (+0x2d7fad).
3. H+0x6094b7 tests the returned error, unwinds earlier network initialization
   through +0x6095c8…+0x609625, and returns it. The terminal reports
   **Net `0x80411307`** (lines 97–99).
4. PsnCore's H+0x68b90e → +0x68dcd0 → +0x69a2a0 reaches
   +0x771310. Its callback-registration call +0x771361 invokes
   +0x2d7fe0, which returns **`0x80412181`** when that NetCtl byte is
   clear. Failure unwinds to the PsnCore diagnostic and cleanup
   (+0x68bb82, +0x68c273). The terminal measures precisely that error
   (104–107). The later Push2 setup at +0x68ba36 is skipped.
5. Boot initialization continues despite those errors. A later NP Web API
   initializer encounters the missing Push2 context and deliberately aborts.

**[E7, INFERRED, high confidence]** This explains the fatal assertion with
an earlier concrete kernel failure: **IPv6 configuration EPERM → NetCtl
cleanup → PsnCore not initialized → Push2 setup skipped → NP assertion →
abort/SIGBUS**. RegMgr ENOENT is substantial follow-up work, but the Net
emulation-key failure has an explicit zero/default fallback
(H+0x609466–0x60947e); it does not produce this `0x80411307`.
Earlier netcontrol ENOSYS, socketex EPROTONOSUPPORT, and interface-flags
EPERMs coexist; assigning each to the fatal branch merely by chronology
would be incorrect.

This is signal termination, with no normal exit status. `proc exit reason 3`
is a reason enumeration, **not exit(3)**. A conventional core-marked wait
status would be `0x8a` (10 | 0x80), **INFERRED**, not a captured wait word.
The supplied core text stops during the thread list and contains no saved
return chain: it does not establish the final caller, chosen group, or
whether +0x5160 versus another shared initializer entry supplied the assertion.
The assertion text and abort PC establish the mechanism without inventing
those missing frames.

## What the surviving threads wait for

**[E8, MEASURED]** R/final.txt:1–69 contains **5 AV, 27 SysCore, 23 audio,
2 compositor threads**. The following groups account for all of them;
kernel wait primitives are measured, semantic names beyond them are inferred.

| Process / TIDs | Wait in final snapshot and its interpretation |
|---|---|
| AV 100172 | Main kqueue event loop; external events, not App2 initialization |
| AV 100195 | Splash worker condition variable |
| AV 100196 | Updater nanosleep/retry interval |
| AV 100197 | `ipmi_receive`, AvSetting dispatcher awaiting requests |
| AV 100198 | Timed polling kqueue wait |
| SysCore 100192 | Timed umutex acquisition; **UmdManager lock**, not a boot EVF at this snapshot |
| SysCore 100200 | DTL writer nanosleep |
| SysCore 100202 | Mbus IPMI receive |
| SysCore 100204 | Appmgr process monitor in select; **INFERRED** UMD completion/polling during process-exit handling |
| SysCore 100205 | Coredump-handler semaphore |
| SysCore 100206 | `SysCoreAppmgrAllAppKillEvent` EVF, handle `0x1a`, mask 1 |
| SysCore 100207–100222 | Sixteen App/App2 dispatchers in IPMI receive |
| SysCore 100224 | SceWaiter in wait4, awaiting child status |
| SysCore 100225 | Waiter callback pipe read |
| SysCore 100226 | MDBG IPMI receive |
| SysCore 100228 | Metadbg device read |
| SysCore 100260 | Appmgr watchdog timed acquisition of the same `0x880001320` UmdManager mutex as main (trace.txt:9605 onward) |
| audio 100120 | Main umtx wait |
| audio 100230 | Audio-system IPMI receive |
| audio 100233 | UMD socket recvfrom |
| audio 100231, 100234–100247, 100249–100250 | Seventeen plugin/output workers on condition variables |
| audio 100232, 100248, 100251 | Plugin-info, input-interval and AEC EVF waits |
| compositor 100151 | Boot EVF handle `0x1f`, **AND mask `0xa`**; missing at least one of bits 2/8 |
| compositor 100229 | Process-event kqueue |

The audio/plugin predicate values and most condition-variable predicates are
not present in the snapshot; naming their exact awaited work would require
user stacks or syscall-entry arguments. An idle worker is not itself proof
of a boot defect.

**[E9, MEASURED + READ]** `SYS_DAEMONS`, `VSH_READY`, and `CPUSET` are bits
`0x4000`, `0x80`, `0x80000` of **one** `SceBootStatusFlags`, not separate
named objects. SysCore's SYS_DAEMONS wait times out at **45939 ms**
(trace.txt:9399), matching terminal.txt:214. Its main thread then spawns
fs_cleaner and starts repeated two-second mutex waits at 45947 ms
(trace.txt:9412 onward). The terminal names the holder's current operation
as `umd::Manager::onProcessKilled` (218–225).

After ShellCore dies, UMD reports a failed AV event send and waits for
**eventId 5, phase 0, PID 1361**. Trace line 8963 measures
`sendto(3, …, 0x24, 0x20000)` → **ENOTSOCK**; final.txt:196 identifies
fd 3 as the console character device. Separately, handle `0x31` has
15-second EVF timeouts (trace.txt:9138,9358,9596): its creation at line 3212
identifies it as **SceAppmgrWatchDogThreadExit**, not the AV completion event.
**INFERRED:** this failed notification/completion path leaves UMD teardown
holding a lock needed by main/watchdog. The capture does not prove the
intended socket's origin or its wire contract.

Do not describe final SysCore as simply waiting for VSH_READY. Firmware
normally tests it after SYS_DAEMONS, then CPUSET (SysCore+0xe36/+0xe74/+0xeaa).
ShellCore even sets VSH_READY on a failed Shell UI launch
(H+0x6122d0–0x6122f2); therefore the failed launch does not prove that bit is
unset. SYS_DAEMONS is set later, after the remaining initialization list
(H+0x612c10), which the assertion prevents completing. Compositor's
unfulfilled mask `0xa` is separate; the boot-bit research finds no setter
for bit 8 in the available firmware. Presetting readiness would hide this gap.

## Ranked next changes and measurements

Rank reflects ShellCore survival first, then the already demonstrated path
to original services/Shell UI. These are proposed changes, not implemented
or newly measured ABI contracts.

| Rank / bead | Smallest correct change supported by this run | Remaining evidence needed |
|---|---|---|
| **1 — op-mol.5**, network follow-up | Make the required interface-0 `::1/128` configuration real inside an isolated Sony network namespace; handle the old IPv6 ioctl layout and the jail's interface-control privilege boundary. The supplied jail inherits host IP and has no VNET, so ordinary jailed root is insufficient. A dedicated VNET with real loopback is a candidate; do not bypass host privilege checks or return fabricated ioctl success. Add 125 interface enumeration against that namespace as its own bounded adapter. | **INFERRED:** EPERM's precise rejecting privilege check; record VM ioctl user stacks, copied interface name/request, and kernel rejection site. **ASSUMED:** Sony interface numbering/layout mapping. A read-only retail 125 probe with valid/short/canary buffers and interface-name correlation would settle enumeration; it is not necessary to rediscover this measured EPERM/error branch. |
| **2 — op-5xv.8 / op-gf6.20**, mount/supervisor follow-up | Supply the app0 mount transaction that syscall **378** currently refuses. H+0x3d6d0a builds six iovecs for `fstype`, `fspath`, `target`; failure at source line 2014 is exactly this wrapper. Decode the actual type/flags and provide the real confined mount/view and cleanup. Merely wiring native nmount next encounters the current `allow.mount=false`; precreating an empty app0 cannot satisfy launch. | VM trace of the six copied iovecs and flags establishes the actual request; no retail mount experiment is needed. Jail mount authority and any Sony-specific filesystem translation remain design work. |
| **3 — op-mol.26**, RegMgr | Replace blanket ENOENT with typed, firmware-backed registry access and real values/persistence for the keys reached by UserService, AV, PfAuthClient, DataTransfer and update services. Keep absent-key errors and caller fallbacks. Do not make every get return zero or patch NP assertions. | Read firmware registry metadata/defaults first; read-only retail gets with type/length/canary checks only for values or missing-key behavior not established there. User/account-specific records require provisioned state rather than invented users. This run does not prove RegMgr alone fixes the fatal chain. |
| **4 — op-gf6.16**, IPMI steps 3+; **op-mol.25**, Mbus | Implement actual queue/connection-flag transport before claiming Mbus events work. ShellCore's Mbus client connects, but op **`0x252`** repeatedly returns ENOSYS; SysCore's **`0x493`** also returns ENOSYS during App2 initialization (trace.txt:3208–3210). Preserve empty-queue versus unsupported-operation behavior and let userspace service handlers produce messages. Separately, SysCore still logs `/dev/mbus` open failure (terminal.txt:12); supply the measured device/readiness path. | Follow the IPMI plan's existing evidence and its owner decision against further IPMI console measurements. VM fixtures must exercise real producers/consumers; do not invent a queue-empty result from this unsupported return. |
| **5 — op-mol.27 bootstrap / op-mol.32 AV**, follow-up | Restore the UMD-to-AV notification endpoint/descriptor contract and completion path. The current fd-3 ENOTSOCK must be resolved independently of AvSetting IPMI. Continue implementing the particular AV/graphics operations whose errors prevent readiness; AV being alive does not establish successful display initialization. | First trace VM fd creation/close/exec inheritance and inspect mini-syscore startup references. **ASSUMED:** how retail supplies that endpoint; a read-only service FD/socket inventory could settle it if firmware/source cannot. Compositor bit 8 needs its true producer/meaning, not a synthetic set. |
| **6 — syscall-contract follow-ups**, 616/627 | Implement bounded name queries and real accounting only after their output contracts are established. **616** is currently named `thr_get_name`; orbdata shows wrappers for both thread and process names. **627** backs CPU-usage queries. Neither is the r39 abort trigger. | Read-only retail self/invalid-target, length-boundary and canary probes for 616; idle/busy accounting samples and output-boundary checks for 627. Empty-name or all-zero-success stubs would not settle these contracts. No matching dedicated bead was verified. |

**[E10, READ]** Unknown-number identities above are anchored to
`contracts/orbdata.lock`'s **f35563c2bf5ff4bf8baf0e474a01c445674bab7f**:

- **125:** `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0xd50]`,
  NID `X86Q0qQJ1m0` → `__sys_netgetiflist`.
- **378:** `measured/ps4/libkernel/core.json#functions.3YnXspQNyw8` → `nmount`.
- **616:** kernel stub +0x1f70; stub-call functions +0x15120/+0x15160
  resolve via NIDs to `sceKernelGetThreadName`/`sceKernelGetProcessName`;
  `pthread_getname_np` also reaches it. The diagnostic name alone is incomplete.
- **627:** kernel stub +0x20b0; stub-call functions +0x14f20/+0x150c0
  resolve to `sceKernelGetCpuUsageAll`/`sceKernelGetCpuUsage`.

These are pinned navigation references, not copied orbdata tables or claims
that generic nosys trace arguments are real zero inputs. Unimplemented entries
have no decoded arity, so the printed all-zero `#125/#378/#616/#627` fields
cannot establish the request buffers.

**[E11, READ + INFERRED]** Clock id **16 EIO** is intentional compatibility
behavior based on existing PS4 measurements (`sce_clock.c:15`, op-5xv.7),
not a reason to substitute CLOCK_MONOTONIC. `mdbg_service` op 10 remains
unsupported (`sce_mdbg.c`), but this capture establishes no causal link to
the assertion. EINTRs following 9233 ms are consequences of abort. The final
unhandled syscall, missing optional provider, RegMgr warning and AV error
must each be evaluated at its consumer's return check.

## Limits and disposition

The trace contains selected syscall returns/IPMI records and DTrace process
events; it is not a complete kdump of every successful argument/output.
`results.log:36` reports a buffer-size reduction to 2 MiB; no drop diagnostic
was found. Future **VM** measurements that most efficiently remove residual
inference are the NetCtl return/user stack, Push2 setup/initializer returns,
the App2 method-result word, and an abort backtrace with both Push2 group
slots. No console was contacted and no additional run was made.

Only this file was written. `bd prime` could not open the shared Dolt store
(`openat LOCK: operation not permitted`); no issue status, new bead, commit,
push, sync, firmware or orbdata modification was made. The ranked follow-ups
are routing recommendations against the supplied/existing bead references.
