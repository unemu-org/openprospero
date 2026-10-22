# T2 — r32 service deaths

2026-10-22; research only, PS4 11.00. **MEASURED** means an observation in
OpenProspero's VM capture, not a retail measurement. **READ** means local
source or firmware inspection; **INFERRED** identifies a causal conclusion.

Evidence paths below are relative to
`~/src/orbkit-dev/obj/s24/runs/r32-services/` (R). Firmware references are
`read:<module>@11.00#<virtual offset>` under
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`. Executable offsets below subtract
the runtime base `0x400000`; library offsets subtract their per-process
dynlib base. No Sony bytes or disassembly are included here.

**Result:** neither proxy nor ShellCore was SIGKILLed. Both proxies deliberately
abort after a three-second sleep; ShellCore calls a null virtual-function
target while initializing its SysCore IPC client. The interrupted umtx wait
is a consequence of that crash.

## Signals and SysCore's monitor

**[E1, MEASURED]** `trace.txt:1519–1534,2631–2639,2677–2680` records:

| Process | Signal generated (trace ms) | Exit (trace ms) | Independent confirmation |
| --- | --- | --- | --- |
| VdecProxy, 1348 | 10 to itself, 4827 | 4857, reason 3 | `klog.txt:40`; `cores.txt:424`: SIGBUS |
| VencProxy, 1349 | 10 to itself, 4870 | 4901, reason 3 | `klog.txt:42`; `cores.txt:500`: SIGBUS |
| ShellCore, 1346 | 11 to itself, 10775 | 11049, reason 3 | `klog.txt:58`; `cores.txt:334`: SIGSEGV |

**[E2, READ]** FreeBSD `sys/kern/kern_exit.c:646–654` emits reason
`CLD_DUMPED` (3) for a core-producing death. This is not a signal number;
it does not mean SIGKILL. The `proc:::signal-send` logger prints the current
PID, so an event attributed to the victim also covers a synchronous fault
delivered by the kernel. The firmware PCs below establish which occurred:
an intentional abort trap for the proxies, a null call for ShellCore.

**[E3, MEASURED]** The only `process_monitor` message in the supplied capture
is `terminal.txt:16`, `process_monitor.h(185) m_currentMode=0`. There is no
readiness-timeout or child-kill log. No signal-send from SysCore to these
children occurs anywhere in `trace.txt`. Each death instead generates
SIGCHLD (20) **to** SysCore, followed by SysCore's failed syscall 573
(`ENOSYS`). Its monitor thread remains asleep in `kevent`/`kqread`
(`final.txt:9,88`). The explicit SIGKILL at `trace.txt:3184` is harness
cleanup: `/bin/kill`, PID 1465, kills **SysCore** at 62333 ms.

**[E3, INFERRED]** r32 provides no evidence that the monitor kills an unready
child, and positively excludes it as the cause of these three deaths.
The mode message alone cannot establish SysCore's general watchdog policy
or what happens after functioning boot-event synchronization. Failed boot
waits must not be treated as an observed readiness deadline.

## VdecProxy

**[E4, MEASURED]** Last recorded failing syscall:
`open("/dev/uvd", O_RDWR) = ENOENT` at 1826 ms
(`trace.txt:1043–1044`). Before it: UserService loads successfully; two
`dynlib_dlsym` probes return ESRCH at 1823/1824 ms. Earlier startup failures
include RegMgr op 0x19 → ENOENT, `/dev/gc` → ENOENT, GC ioctls → ENOTTY,
`vm.ps4dev.trcmem_total` → ENOENT, and `orbis_workaround8849` → EINVAL
(`trace.txt:992–1035`). These precede the fatal UVD failure.

**[E5, MEASURED + READ]** Core PC `0x800105954` minus libc base
`0x8000d0000` is **libSceLibcInternal+0x35954**
(`trace.txt:883`; `cores.txt:413,424–429`). This is inside exported
`abort` (+0x35950), at its deliberate software-interrupt trap. Saved callers
`0x402558` and `0x410a9f` map to **SceVdecProxy+0x2558/+0x10a9f**.
The fatal branch calls `sleep(3)` at +0x254e and `abort` at +0x2553.
The trace summary counts one successful `nanosleep`; successful ordinary
syscall returns are not individually logged.

**[E6, READ + MEASURED]** The `/dev/uvd` open is at
SceVdecProxy+0x10ae6/+0x10aed. Its failure path at +0x10b65 logs
`A21B0037`; the failure propagates through +0x54b1/+0x54fa (`A03B008E`)
to +0x210c (`A01B00B0`, result -30). These are exactly the three messages
in `deci.txt:7–9`. The 1826→4827 ms interval matches the local sleep.

**Disposition, INFERRED (high confidence):** missing UVD device/service ABI,
not the boot EVF, Mbus, RegMgr, static-exec or IPMI bead. Propose a **new
UVD/video-decoder device bead**; no bead was created. Codec/GPU implementation
is outside this diagnosis.

## VencProxy

**[E7, MEASURED]** Last recorded failure is
`orbis_workaround8849(0x78028a00, …) = EINVAL` at 1865 ms, followed by a
successful Sysmodule load (`trace.txt:1106–1107`). Earlier failures are the
same GC/sysctl/RegMgr startup class as Vdec (`trace.txt:1052–1105`). There
is no failed codec-device open immediately before death. `deci.txt:13`
records `VENCPROXY@00BB0063`.

**[E8, MEASURED + READ]** Core PC `0x8000c5954` minus libc base
`0x800090000` is again **libSceLibcInternal+0x35954**, the abort trap
(`trace.txt:898`; `cores.txt:489,500–505`). Callers `0x402a6b` and
`0x4084bf` map to **SceVencProxy+0x2a6b/+0x84bf**. Its fatal path calls
`sleep(3)` at +0x2a61 and `abort` at +0x2a66; one successful `nanosleep`
is counted. The 1865→4870 ms delay is its own delay before aborting.

**[E9, READ]** SceVencProxy+0xe93 calls `sceKernelGetMainSocId`, then passes
the result to +0x39e0. The selection at +0x3a28–+0x3ab8 accepts
`(id & 0xffffff00) == 0x710f00` or `(id & 0xffffff80) == 0x740f00`;
otherwise it logs **00BB0063**, returns -30, and reaches the fatal path.
`libkernel_sys+0x1da20` obtains this identifier directly from **CPUID leaf 1
EAX, masked by ~0xf**, and caches it. There is no syscall on that path.
The VM identifies itself as EPYC-Rome (`console.log:136`); its exact CPUID
return was not captured.

**Disposition, INFERRED (high confidence):** incompatible virtual CPU/SoC
identity prevents codec initialization. Propose a **new CPUID/MainSocId
personality bead**, separate from the UVD device bead. RegMgr errors and
the final EINVAL are not the fatal branch's tested result. Any eventual
identity choice needs an evidence-backed contract; this diagnosis does not
recommend blindly claiming a supported Sony SoC.

## ShellCore

**[E10, MEASURED]** `terminal.txt:45,48–49` records ModuleLoaderSync
5050 ms and two `app_ipc_client.cpp:116` failures, `0x8002003c`.
At 10773–10775 ms the main thread creates IPMI clients 12/13, attempts
connect op **0x400**, receives **errno 35 / EAGAIN**, then deletes them
with op 3 successfully (`trace.txt:2609–2630`). Successful library-load
returns interleave with these calls; they do not identify the failed IPC
endpoint. The module-loader thread's client 11 has just exhausted repeated
100-ms connect attempts and been deleted (`trace.txt:1951–1955,2600–2606`).

**[E11, MEASURED]** PC is **0**, outside every dynlib text mapping:
there is **no module or valid module offset for the faulting PC**.
`cores.txt:344–350` supplies the caller chain, mapped using
`trace.txt:786` (libSceSysCore base `0x8000c0000`) and ShellCore's
`0x400000` base:

| Saved return PC | Module+offset |
| --- | --- |
| `0x8000c392b` | libSceSysCore+0x392b |
| `0x8000c0433` | libSceSysCore+0x433 |
| `0xa08cd0` | SceShellCore+0x608cd0 |
| `0xa088aa` | SceShellCore+0x6088aa |
| `0xa2419f` | SceShellCore+0x62419f |

**[E12, READ]** ShellCore+0x608ccb calls
`sceApplicationInitializeForShellCore` (libSceSysCore+0x3a0). That routine
initializes clients for **SceSysCoreApp/SceSysCoreApp2** through +0x220,
opens `SceSysCoreEventSemaphore`, then calls +0x38d0. At +0x3928 this
issues IPC method **0xaa120012** through the client's virtual-function
slot +0x58; its saved return is exactly +0x392b.

**[E13, MEASURED + READ]** The stopped registers (`cores.txt:308–322`)
match that call: RSI `0xaa120012`, RCX 1, RDI/RBX `0x880018840`, RAX
`0x880018830`. The presumed vtable points into heap memory, rather than
module read-only data. The same RDI address was just used to create
`SceAvSetting`'s named object (`trace.txt:2608`). In libSceSysCore's
connect-error path (+0x2db–+0x30b), the client is destroyed and its backing
allocation freed, but its stored pointer is retained. The return value
comes from destruction, overwriting the connection error; reaching +0x433
proves initialization continued as if successful.

**Disposition, INFERRED (high confidence):** failed SysCore IPC connection
followed by use of a destroyed/reused client, culminating in a null virtual
call. Route to **op-gf6.16 (IPMI)**, specifically connection/handshake and
failure-result behavior with the real SysCore servers. The captured text
cannot distinguish name lookup, handshake delivery, or timeout/result
semantics as the underlying connect failure. It does establish the fatal
userspace chain. A successful semaphore open is consistent with the one
`orbis_osem_open` counted and absence of an open failure; this crash is
after that check, not a semaphore assertion.

**[E14, MEASURED]** At 10775 ms, **after** signal-send 11, other threads'
nanosleeps and IPMI receive return EINTR. The legacy semaphore wait
**op 19, TID 100230**, returns internal errno -1 at the same timestamp
(`trace.txt:2631–2639`). This is `ScePafJobDefault`, whose core PC is
**libkernel_sys+0x1d0a** (`cores.txt:342`; base `0x800000000`). The main
thread is TID 100212 at PC 0. The worker wait is interrupted by process
termination; it does not explain the main thread's fault.

The additional boot EVF failure (`SceBootStatusFlags`, ESRCH,
`trace.txt:2610–2611`) belongs to **op-gf6.30**. Mbus and RegMgr failures
remain **op-mol.25/.26**. None is established as the immediate cause of
this null call; **op-mol.28** is not implicated by this post-exec stack.

## Method and limits

Static checks used LLVM's local ELF disassembler, program headers/dynamic
tables, PLT relocations and exports. Import/export names were resolved by
reference to `~/src/orbkit-dev/orbdata/external/ps4libdoc/known-names.json`;
the project's orbdata pin remains in `contracts/orbdata.lock`. Orbdata facts
were not re-entered or altered. No retail ABI observations are inferred
from VM errors. The capture reports lowered DTrace buffers, with no reported
drop/error diagnostic; it logs failures and selected successful calls, not
an exhaustive successful-syscall timeline. No new run, kernel change, bead
operation, commit or remote sync was performed.
