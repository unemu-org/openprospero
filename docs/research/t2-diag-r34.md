# T2 — r34 ShellCore abort after IPMI step 2

2026-10-22; research only, PS4 11.00. **MEASURED** denotes the supplied VM
capture, **READ** denotes local firmware/source inspection, and **INFERRED**
denotes a causal conclusion. Nothing here is a new retail measurement.

Capture root R: `~/src/orbkit-dev/obj/s24/runs/r34-ipmi2/`.
Firmware root F: `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`.
Firmware references below are `read:<module>@11.00#<virtual offset>`;
executable offsets subtract runtime base `0x400000`. Library offsets
subtract the process-specific bases recorded in R/trace.txt.
The run branch is `t2/ipmi-step2`; source checks used that ref
(`f3cef3fdb39c99372182c4762094b2b074c3dd8c`), not an assumption that this
diagnosis worktree contains its changes.

**Result:** r34 passes the old failed-connect/destroyed-client PC-0 path.
Both SysCore clients connect, and App2 receives a synchronous invocation.
Initialization then takes its error-cleanup branch. Disconnecting App fails
with EAGAIN, and its `ret == SCE_OK` assertion deliberately aborts ShellCore.
The preceding method rejection is strongly explained by ShellCore's zero
authinfo capabilities, although its actual method-result word was not traced.

## Final activity

**[E1, MEASURED]** R/terminal.txt:40–48 records ModuleLoader 1 ms,
ShellCoreMain 33 ms, PafJob 1 ms, then **ModuleLoaderSync 5089 ms**.
The last line identifies the failing check precisely:
`app_ipc_client.cpp:143`, `ret==SCE_OK`, actual **0x80020023**
(signed −2147352541), expected zero. AvSetting EVF errors precede it.

**[E2, MEASURED]** The final main-thread IPMI sequence is below. All entries
are PID 1346, TID **100125**. “Return” is syscall return / errno / result32;
result32 is the syscall's separate output word, **not** the handshake or
method-result pointer inside its argument block.

| Trace ms | Operation | KID | Return | R/trace.txt lines |
| --- | --- | --- | --- | --- |
| 10861 | `0x2`, create client | input 0; creates `0xc` | 0 / 0 / 12 | 2600–2602 |
| 10861–10863 | `0x400`, connect | `0xc` | 0 / 0 / 0 | 2605–2619 |
| 10863 | `0x2`, create client | input 0; creates `0xe` | 0 / 0 / 14 | 2621–2622 |
| 10863–10864 | `0x400`, connect | `0xe` | 0 / 0 / 0 | 2623–2634 |
| 10864–10865 | `0x320`, sync invoke, cookie `0xaa120012` | `0xe` | 0 / 0 / 0 | 2637–2649 |
| 10866 | `0x310`, disconnect | `0xc` | −1 / **35 (EAGAIN)** / −1 | 2650–2654 |
| 10866 | signal-send 10 to itself | — | SIGBUS | 2656 |

**[E3, MEASURED]** SysCore PID 1340 actually dispatches these connections:
`0x201 → 0x4` creates session **0xd**, `0x302` succeeds, and `0x212`
accepts client **0xc** (2606–2617). The second sequence creates session
**0xf**, then accepts client **0xe** (2625–2633). For the invoke, SysCore
receives another `0x201`, successfully queries `0x302` on session **0xf**,
and sends `0x232` on **0xf**, all returning zero; it re-enters `0x201`
(2639–2647). KIDs 13/15 are server sessions, not extra ShellCore clients.
There is no completed receive or `0x222` disconnect reply for client 0xc
before its disconnect fails.

**[E4, READ + INFERRED]** libSceSysCore+0x3a0 is
`sceApplicationInitializeForShellCore`. Its first client configuration
names **SceSysCoreApp**, the second **SceSysCoreApp2**
(+0xc038/+0xc050 point to +0x4140/+0x414e; creation calls +0x3cd/+0x3e4).
Its call at +0x42e invokes +0x38d0 on App2, method **0xaa120012**, with
one input descriptor containing the initialization string including its NUL,
and no output buffers. Ordering, TID and the core establish that **0xc is
App, 0xe is App2**. Endpoint names were not printed in this capture.

**[E5, MEASURED]** Concurrent background failures must be kept separate:

- Module-loader TID 100223 creates client **0xb** at 5738 ms, makes **50**
  `0x400` attempts returning ESRCH/result32 −1 through 10759 ms, and destroys
  it successfully at 10860 ms (1941–1945, 2591–2596). Its endpoint name
  is not captured. This accounts for the approximately five-second wait.
- VideoCore TID 100222's client **0xa** has a connect return EAGAIN at
  10692 ms, retries at 10794 ms, and receives EINTR only **after** SIGBUS
  (2589–2594, 2658–2659).
- At 10861 ms `orbis_evf_open("SceBootStatusFlags")` fails ESRCH
  (2603–2604). Numerous successful library loads interleave with the main
  sequence, including NpWebApi/NpWebApi2/NpUtility immediately before abort
  (2651–2655). These are other-thread activity, not proof of which endpoint
  the main thread called. `/dev/dipsw` opens successfully after signal-send
  (2660). Sleep EINTRs and the PafJob umtx-op-19 interruption follow the
  signal (2661–2667), so they do not cause it.

Earlier ShellCore errors include five RegMgr ENOENTs, absent devices,
GC ioctl ENOTTYs and `orbis_workaround8849` EINVAL
(R/klog.txt:45–57; R/trace.txt:1535–1537,1633,1720–1758,1928–1940).
Across the capture ShellCore's 79 IPMI calls include 56 connect ESRCHs,
one connect EAGAIN, one connect EINTR, two successful connects, two earlier
disconnect ENOTCONNs, and the final disconnect EAGAIN. There is no IPMI
ENOSYS here and no encountered unsupported simple-sync invocation.

## Core and exact fatal branch

**[E6, MEASURED + READ]** R/cores.txt:323,334,344–350 gives the main-thread
PC and saved return chain. Mapping uses R/trace.txt:775,782,1402:

| Frame | Runtime PC | Module and virtual offset |
| --- | --- | --- |
| 0, faulting PC | `0x800979954` | libSceLibcInternal **+0x35954**, `abort`+4; base `0x800944000` |
| 1 | `0x8000c054a` | libSceSysCore **+0x54a**; base `0x8000c0000` |
| 2 | `0x8000c0445` | libSceSysCore **+0x445** |
| 3 | `0xa08cd0` | SceShellCore **+0x608cd0** |
| 4 | `0xa088aa` | SceShellCore **+0x6088aa** |
| 5 | `0xa2419f` | SceShellCore **+0x62419f** |

Libc's exported `abort` begins at +0x35950; +0x35954 is its deliberate
software-interrupt trap. libSceSysCore+0x545 calls the imported `abort`;
the saved +0x54a is its return address. Thus the signal is intentional,
not an unexplained bus access or a SysCore watchdog kill.
R/klog.txt:59 confirms signal 10; R/trace.txt:2704–2705 records the
core-producing exit at **11213 ms**, followed by SIGCHLD to SysCore.
Signal generation, rather than core-writing completion, is at 10866 ms.

**[E7, READ + MEASURED]** libSceSysCore+0x392b tests the transport/library
return from method 0xaa120012, then returns its separately written method
result if transport succeeded. At +0x433 a nonzero result branches to
cleanup. The call at **+0x440** cleans up **App first**, saving **+0x445**.
Cleanup at +0x4d0 calls the client's disconnect virtual slot +0x18; its
nonzero return takes **+0x503**, prints the source-location string at
+0x4381 (`app_ipc_client.cpp:143`), and calls abort at +0x545.
Line 146 is the later destroy check, which was not reached.
The stopped RBX is **0x8000cc038** (R/cores.txt:308), exactly the App
configuration, independently confirming which client cleanup failed.

**[E7, INFERRED, high confidence]** Successful `0x320` transport did not
mean successful application initialization: the saved cleanup return
**proves the initializer saw a nonzero result**. The immediate abort cause
is the **App disconnect EAGAIN assertion**. It masks the preceding App2
method rejection; calling the last `result32 0` a successful method reply
would lose that distinction.

## Why initialization was rejected, and why disconnect failed

**[E8, READ]** SysCore's App2 dispatch function at +0xec40 maps method
0xaa120012 to +0xee87 (jump table +0x95d14, index 0x12), which calls
+0xba00. That routine gets the session's peer PID and checks +0x121c0
before invoking the initialization implementation +0x113a0. Failed check
returns **0x80aa000b** at +0xba35. The predicate calls +0x8cb80, which
calls imported **get_authinfo** through +0x91af0, reads authinfo+8
(caps[0]), and tests **bit 62**. Successful authinfo with that bit clear
fails the predicate. This is a caller-capability check, not a missing
RegMgr/Mbus/AV-service lookup.

**[E9, READ + INFERRED, high confidence]** On `t2/ipmi-step2`, both
`runtime/policies/authinfo.toml` and the generated
`kernel/sys/compat/sce/sce_authinfo_policy.h` give ShellCore **zero caps**.
`sce_authinfo_exec` installs that profile and syscall 587 returns it
(`sce_authinfo.c:140–161,202–219`). The session PID getter returns the real
client PID (`sce_ipmi.c`, metadata case `0x302`). The observed single
session-PID query during the invocation is consistent with failing the
first guard; entering +0x113a0 would require another PID query from +0xba24.
Consequently **0x80aa000b from the caps[0].bit62 guard is the leading
explanation of the method rejection**. R/trace.txt does not dump the
actual 587 buffer, peer-PID output, 232 argument or method-result word:
this exact returned value remains inferred, not measured. No capability
change or claim about retail ShellCore's full profile is made here.

**[E10, READ]** The run branch retains step 1's `ipmi_disconnect()`:
it treats the sole pointer in the eight-byte `0x310` argument as an
**input timeout**, calls `ipmi_deadline()`, and waits for a kind-3 record
and `0x222`. A pointed-to zero becomes an already-expiring poll deadline.
Step 2 changed the special zero/NULL behavior of **connect**, not disconnect.
The original public client disconnect at libSceIpmi+0x7c0 instead passes
an **uninitialized local output word** through low-level +0x4560; on
successful transport it checks that word for a zero server result
(+0x7f0–+0x827). The server replies using `0x222` with a result value
(dispatcher +0x1ec8–+0x1eda; low-level reply +0x4610).

**[E10, INFERRED]** Treating that output storage as an input deadline is a
concrete ABI mismatch candidate explaining the immediate disconnect
EAGAIN without a server receive/reply. S22's own raw fixtures called the
word “timeout” and observed zero after success; that observation alone
cannot distinguish a timeout from a zero server result. The r34 capture
does not record the pointed-to value, so its exact accidental deadline
cannot be recovered. The public-wrapper evidence warrants targeted
310/222 result-channel verification, not a fabricated success or a larger
arbitrary timeout.

## Disposition and r32 comparison

**[E11, INFERRED]** Route the **observed fatal disconnect** to
**op-gf6.16, IPMI steps 3+**, specifically lifecycle/result-channel work
(step 7 in `t2/ipmi-step2:docs/research/t2-ipmi-plan.md`). The current
failure is not evidence that simple-sync step 3 itself was attempted.
Keep a **new system-service authinfo/capability follow-up** for the earlier
0xaa120012 rejection, related to **op-gf6.5**
([authinfo design](m3-authinfo.md)); no bead was created. These are two
different defects exposed in one initialization/error-cleanup chain.

RegMgr (**op-mol.26**), Mbus (**op-mol.25**), AV (**op-mol.32**), and
**op-mol.30/.31** have no established causal link to this fatal check.
The missing boot EVF remains separate from the successful semaphore-open
path before +0x433; AvSetting errors do not establish that its service
caused this abort. Other unavailable endpoints remain blockers, but their
mere presence in the log does not assign this stack to them.

**[E12, MEASURED + INFERRED]** The **old PC-0 failure is gone in r34**:
both default SysCore connects succeed, their allocations survive to the
first method call, and that call returns through the old +0x392b site.
The new core is abort+4, not zero, with a later +0x445 cleanup frame.
This establishes progress past r32's failure for this run; it does not
prove that every reconnect/error path or Sony's stale-pointer bug is fixed.

## Method and limits

Used local LLVM ELF program-header/disassembly inspection and SCE dynamic
symbol/PLT resolution. Names were resolved by reference to
`~/src/orbkit-dev/orbdata/external/ps4libdoc/known-names.json`; no orbdata
tables were copied. No Sony bytes or disassembly were added to the repo.
R/results.log:32–33 reports lowered DTrace buffers, with no reported drop
diagnostic. The trace logs failures, IPMI calls and selected successful
calls, not every successful syscall or service-result output. Resolving
the remaining inference requires the actual 0xaa120012 method result and
587/310 pointed-to words in a future capture; no additional run was made.
Only this report was written. No kernel code, Beads operation, commit,
push, remote sync or firmware/orbdata modification was performed.
