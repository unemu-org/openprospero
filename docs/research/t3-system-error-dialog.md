# T3: ShellUI's system software error dialog (op-hdt.1)

2026-10-26, PS4 11.00, branch `t3/system-error-dialog`.

## Finding

**READ + MEASURED-VM:** the immediate trigger is a missing **registry readiness
query**, syscall 532 operation **0x11**, `sceRegMgrIsInitOK()`. The kernel completes
the syscall successfully but puts **0x800d0219 (NOTSUPPORTED)** in its result word.
ShellUI itself raises the dialog from its boot manager after receiving this
negative result. This path has no error-carrying IPMI message, crashed service,
SysCore app-manager error, or ShellCore SystemStateMgr request between the error
source and the dialog.

The fix implements that read-only query at the existing kernel registry boundary.
The compiled immutable registry policy is available before Sony processes can
query it. Reporting its readiness does not require creating user records,
copying a used console's registry, seeding app.db, or acknowledging registry writes.

**ASSUMED implementation choice:** zero is the ready result of our available
policy; the READ consumer accepts any nonnegative value. This is not a measurement
of a retail console's exact ready scalar. Writes, reset and initialization controls
remain unsupported, and registry coverage remains partial.

## Evidence conventions and private inputs

- **MEASURED-VM:** an OpenProspero run; not a retail contract measurement.
- **MEASURED-LOCAL:** hashes, compilation and test execution on this host.
- **READ:** original decrypted **userspace** instructions, imports and managed
  metadata, described in our own words with addresses as references.
- **INFERRED:** a connection between the preceding observations.
- **ASSUMED / OPEN:** an implementation choice or a question not measured on retail.

R = `/private/tmp/t5-texture-audit-s24/runs/texture-audit-release` (the supplied
capture). Its associated frame 18 was identified by the owner as displaying the
dialog. No frame, Sony bytes, disassembly or console data is copied into git.
No retail kernel was opened, searched or analysed. No console was contacted and
no Beads operations were run.

F = `~/src/orbkit-dev/obj/ps4fw-11.00/11.00`. Addresses below are ELF virtual
addresses relative to the loaded module, before its runtime load bias.

| READ input, relative to F | SHA-256 (MEASURED-LOCAL) |
| --- | --- |
| `system_ex/app/NPXS20001/psm/Application/app.exe.sprx` | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |
| `system/common/lib/Sce.Vsh.Registry.dll.sprx` | `36a4528fdec0649a7be20d6c96187fc31296b716e58f52b75c1e29bb49654e0e` |
| `system/common/lib/libSceRegMgr.sprx` | `ef1b035c17eb031df91f96d4b84ccf95ac8bb8acde6b44d96885e2fcc3f6d298` |

Names and syscall facts: `orbdata@f35563c2bf5f`,
`external/ps4libdoc/system/common/lib/libSceRegMgr.sprx.json`,
`measured/ps4/images/libSceRegMgr.sprx/kernel.json` and syscall-532's existing
contract. The broader operation census is in [t2-regmgr.md](t2-regmgr.md).

## The complete userspace path

ShellUI's application assembly contains ECMA-335 metadata and Mono AOT native
methods. Merely finding `SystemErrorDialog` or `CrashReport` in its strings is
insufficient. The inspection matched MethodDef rows to the AOT call table, followed
native branches, and resolved local/external PLT references through the AOT blob
and image table. All working scripts and disassembly stayed in `/private/tmp`.

**READ:** in `app.exe.sprx`, the AOT file-info object is at `0x29380d0`, its
method call table at `0x131c870`, blob at `0x1514280`, and image table at
`0x1511d00`. Image index **55** identifies `Sce.Vsh.Registry`; image **7** is
`Sce.PlayStation.Core`. These bindings distinguish the actual readiness call
from similarly named event and crash-report handlers.

| READ location | Meaning in this path |
| --- | --- |
| app MethodDef `0x130ef`, native `0xbbe7b0` (`BootManager.EvalRegMgrInitOK`) | Once-only boot readiness evaluation. At `0xbbe801`, calls Registry MethodDef `0x1b`. Stores its signed result at `0xbbe806`; a negative result branches at `0xbbe80f` to `0xbbe824`. Nonnegative readiness sets the success flag. |
| Registry MethodDef `0x1b`, native `0x2b0` | Calls RegistryInternal's `sceRegMgrIsInitOK` binding. It does not turn the status into a Boolean or replace it with an IPC error. |
| `libSceRegMgr.sprx:0xd90..0xde7` | Calls 532 with `(op=0x11, id=0, result32*, value=NULL, length=0)`. On successful syscall completion returns the result word unchanged; on transport failure converts errno to a kernel error. |
| app `0xbbe824..0xbbe88c` | Hides PowerOnSplash and schedules the captured-result callback, retaining the negative status. Sets the failure flag so it does not repeatedly evaluate readiness. |
| app MethodDef `0x13135`, native `0xbc0e20` (`<EvalRegMgrInitOK>b__0`) | Waits for splash shutdown and the required boot flag. Constructs `PsmNativeException` with that retained status, then calls `Facade.OpenCritical` at `0xbc0e92`. |
| app MethodDef `0x12adc`, native `0xb98660` (`CommonErrorDialog.Facade.OpenCritical`) | Uses `ErrorTable.Find` with critical selection. Preserves the exception's error code; opens in `Error.SystemErrorDialog` through `LayerManager.FindContainerSceneByPath` at `0xb98725`. The boot callback passes the critical-dialog option at `0xbc0e8d`. |
| app `ErrorTable.Find:0xb8f170..0xb8f1be` | The critical-selection branch returns the default critical error-info object. |
| app `ErrorTable..cctor:0x11e0ace..0x11e0b4a` | Builds `s_aeiDefaultCritical` using `CriticalActionErrorInfo` with resource key **`msg_error_system_software_fatal`**. This is the system-software fatal/restart dialog identified in the supplied frame. |

The code carried by this dialog is consequently **0x800d0219**, not one of the
visually nearby startup errors. The first causal failing operation is **532/0x11**:
it fails in the **in-band result**, despite returning zero at the syscall boundary.
There is no first failing device ioctl on this particular dialog path.

**READ:** the callback passes the literal origin name `sceRegMgrIsInitOK` to
OpenCritical. OpenCritical explicitly recognizes that same origin at
`0xb986c8..0xb986d2`; it does not require a successful secondary registry error
classification to accept this readiness failure as critical. Its original
system-error policy is preserved by this change.

**MEASURED-VM, original capture:** `R/console.log:699` records the kernel's
`regmgr_call op 0x11` unsupported diagnostic. The old observer logs syscall errno
failures, so it cannot print this status word. `R/terminal.txt:1595` records scene
loading, which alone does not prove a dialog was opened; later focus changes
include `Parent_SystemFG`, and the owner's frame identifies the actual message.
The separate no-draw comparison below adds the missing result-word observation.

## Process exits, cores and the other candidates

**MEASURED-VM:** `R/final.txt:1..14` shows SysCore **1425**, ShellCore **1429**,
ShellUI **1434**, SysAvControl **1393**, audiod **1427**, compositor **1428** and the
video proxies alive. `R/cores.txt` is empty. ShellCore's exit in the trace is
at **327406 ms**, during harness teardown, not the startup trigger. The terminal's
final “All processes exited” is also teardown. These facts rule out attributing
this dialog to a captured pre-dialog death of those services.

| Candidate (MEASURED-VM in R/terminal.txt) | Relevance to this dialog |
| --- | --- |
| `LoadUserRegistry 0x800d0203` x16, lines 773–789 | Missing indexed user keys. Distinct RegMgr query errors; the READ fatal-dialog path calls IsInitOK, not LoadUserRegistry. |
| `user_list.dat 0x80af5022`, line 790 | Missing first-boot user list. R/files.txt later lists a firmware-created 72-byte user_list.dat and its backup. No user-list file needs to be copied from a used console to repair readiness. |
| `app.db 0x80f50061`, lines 944–956 and 1224–1227 | A separate database-recovery path: the original code explicitly synthesizes corruption when its recovery/safe-mode request is latched (`ShellCore+0xd3dab0`, query `+0xd3d990`). It does not supply the IsInitOK callback's status. No prebuilt app.db is introduced here. |
| `GBASE_IOCTL_GET_CLK/GET_CU_NUM 0x80020019`, lines 901–911 | Unsupported graphics clock/CU controls and queries in SystemStateMgr. They do not feed this local boot callback. |
| HidConfig `0x800f0f02`, lines 1011–1019 | Separate envelope/decryption failure. It is not the retained result in EvalRegMgrInitOK. |
| “Detected bad power down”, line 766 | A real modelling concern, independent of this fatal readiness result; see below. |

**READ, independent ICC concern:** ShellCore `0x60b3d8/0x60b3ee` reads CPU-info
selectors 1/0. Either bit equal to one records previous bad power-down at
`0x60b416..0x60b422`. It then attempts SetCpuInfoBit(0,1), whose failure is ignored.
The current ICC implementation hard-codes a live-console measured selector-0 bit
to one and refuses its setter. The resulting recovery indication should not be
mistaken for a fresh-console initial-value measurement. This task does not clear
the bit to hide a warning or invent setter/persistence semantics; those require
a separate ICC lifecycle investigation. The readiness failure suffices without it.

## Fresh-console model and implementation

ADR-015 requires clean writable partitions and state authored by the firmware,
not an imported used-console snapshot. For this readiness query the right layer
is **sce_regmgr.c**, because the registry policy is kernel state (the original
wrapper issues a direct syscall). No userspace service can answer 532 for it.

The policy is already compiled and callable when the module admits syscalls.
The implementation therefore answers the canonical `(0x11,0,NULL,0)` query with
ready status zero **in the result word**, preserving syscall return zero. It
requires a valid result channel, writes exactly four bytes, and neither touches
a value buffer nor changes the table. Malformed query shape returns PARAM
(provisional rejection). Unimplemented operations keep their previous failures.

This is readiness of the **existing immutable policy**, not a claim that writable
RegMgr, all indexed families, first-user creation or persistence are complete.
The original firmware remains responsible for creating first-boot data. No file
or image-builder seed is necessary to remedy this immediate query failure.

## Validation

**MEASURED-LOCAL:** production-handler host tests pass (11 tests, including
actual FreeBSD-header compilation). Coverage includes repeated readiness queries,
four-byte guarded result writes, malformed arguments without dereferencing them,
bad and read-only result channels, all existing policy reads and refusal paths.
The full personality module cross-compiles and links with warnings as errors.
Contract validation passes: **365 syscalls, 39 structs**. The S24 observer's full
composition tests pass (5 tests); the complete `test_syscore*.py` selection
passes (19 tests, including those 5). Title runner tests pass (16 tests).

The raw Orbis guest fixture now checks readiness twice, and the existing original
library policy fixture resolves and calls `sceRegMgrIsInitOK` as an additional
edge check (the runner's expected edge count changes from 7 to 8).

Private controlled comparison: `/private/tmp/op-hdt1/s24/runs/`. Both modules
use this task's sources, with only the baseline registry handler taken from HEAD.
Both use mini-syscore, clean ADR-015 provider snapshots, the same no-draw backend,
and no named workaround. The added observer records bounded readiness statuses
and callers even when syscall transport succeeds. Vulkan draws are not enabled.

**MEASURED-VM, baseline:** `baseline/status.txt` is `ok`; observation 90 seconds,
complete teardown and clean shutdown. `baseline/trace.txt:150249` records ShellUI
pid **1396**, TID **100122**, readiness **0x800d0219 at 40117 ms**. Its stack
includes `0x80402e806` at :150254: with app load bias `0x803470000`, this is
exactly `app+0xbbe806`, the instruction after the readiness call above. The next
frames include BootManager's evaluation loop. `baseline/terminal.txt:1760..1763`
shows the modal `Parent_SystemFG` scene taking focus. SysCore, ShellCore and
ShellUI remain alive at the final snapshot; no core is recorded. This measures
the previously invisible result-word failure and its actual caller.

**MEASURED-VM, corrected:** `readiness/status.txt` is `ok`, including clean
shutdown. The 120-second observation records readiness **0 at
38381 ms**, ShellUI pid **1394**, TID **100152**, in
`readiness/trace.txt:149314..149327`. Its caller is the same
`0x80402e806 = app+0xbbe806` as baseline. The same ShellUI reaches the original
first-boot wizard: `readiness/terminal.txt:1734` focuses `display_logo`, and
:1879 switches to **`controller_setup`**. No `Parent_SystemFG` fatal modal opens.
`SystemErrorDialog` still appears in unconditional scene-loading messages; its
presence there is not a failure criterion.

All five candidate error families and the bad-power-down report still occur in
the corrected run. In particular user-key failures (:775–790) and synthesized
app.db corruption (:957,1231) persist while the boot manager advances. This is
an isolation check: they are not silently made successful to remove the dialog.
The main services are alive at the final snapshot, with the original ShellUI
now using 103 threads. `cores.txt` remains empty and the observer has no errors
or dropped-buffer reports.

**Measurement boundary:** after the final snapshot, the diagnostic `gcore`
process **1666** sends ShellUI SIGKILL at **158448 ms**
(`readiness/trace.txt:1028786`); its exit follows at **158542 ms**. Later terminal
messages from a restarted ShellUI therefore do not describe a spontaneous death
inside the 120-second observation. Teardown reports zero processes left and
status zero. Visual revalidation with draws remains the supervisor's step; this
worker did not run Vulkan.

Module SHA-256, MEASURED-LOCAL:

- baseline: `8753f8a752cf296feccdba8052c848ebf04446a9c8a0968ce096775baca29f84`;
- corrected: `3d23616b1de476aabbf9ec3284f8e96044c935a078152fdb4244d71580bb86ae`.

Both builds use base commit `089205d5caac0767e01641340010d60ecd4ba5d1`; private
build commands/logs are `/private/tmp/op-hdt1/{compile.py,baseline.py,module.log}`.
No shared FreeBSD source or build patch was modified.

**MEASURED-VM, focused guest PASS:** `/private/tmp/op-hdt1/focused/console.log`
records all three full observer variants compiling without errors, the raw
registry fixture passing all seven checks (including readiness, complete policy
reads and refused writes), a matching corrected-module hash, and clean shutdown.
The run script and summary are `/private/tmp/op-hdt1/{focused.py,focused.log}`.
The original library fixture was compiled as a title object with warnings as
errors, rather than executed as a separate title. S24 above executes the real
readiness wrapper and its managed binding in the actual ShellUI.

The full merge gate was not run; the supervisor must run it before merging.
The worker did not modify protected source/build directories, merge, push or
close the bead.

## Proposed chapter 08 amendment (supervisor only)

> 2026-10-26, op-hdt.1: RegMgr's read-only readiness query 532/0x11
> (`sceRegMgrIsInitOK`) now returns the availability of the compiled immutable
> policy through its result word. Zero is the implementation's ready scalar;
> its exact retail value remains unmeasured. No initialization controls, writes
> or persistence are simulated. Previously NOTSUPPORTED caused original
> ShellUI's BootManager to open the system-software fatal dialog with
> 0x800d0219. A controlled no-draw S24 comparison reaches the firmware's
> first-boot `controller_setup` page after this query is supported; unrelated
> user, database, ICC and device gaps remain. See t3-system-error-dialog.md.

## Optional read-only retail check (not run)

The remaining retail scalar question is narrow: on an already booted console,
issue **only** raw 532 `(0x11,0,&own_guarded_status,NULL,0)` twice. Record carry,
RAX, the result word and guards. Do not invoke Init/SetInitLevel, CheckError,
set/reset/event/log/backup operations, change identity, or inspect user data.
No system object is created or modified; the only buffer belongs to the probe.
An owner-run result can refine the exact ready scalar and title authorization;
it cannot measure a fresh console by querying a used one, and cannot settle ICC
history or mutable registry semantics. No console measurement is claimed here.
