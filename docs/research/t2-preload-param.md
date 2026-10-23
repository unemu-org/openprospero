# T2 — Title parameters and empty Sysmodule preload

2026-10-23; research for op-mol.42; branch `t2/preload-param`.

**Finding: a title-controlled process-name pointer can empty the ordinary
Sysmodule preload walk.** Set the string addressed by `sceProcParam+0x18`
to `SceSpcPlayerCore`. Original 11.00 Sysmodule sets its suppression byte
at S+0x189cd after a successful 612 query, without testing any bit of the
returned process-flags word. That byte suppresses every walked entry in
both ordinary tables. This is a static **READ**, not a retail calibration
result or a documented SDK promise.

**The stronger requested equality is not established:** libkernel still
loads Sysmodule explicitly after 599, and earlier dependency initializers
can load modules. An empty table walk removes a major confound; it does
not turn a main-entry census into a measured post-599 boundary.

**Implementation follow-up:** the owner-authorized matched titles and
[supervisor runbook](../../tests/experiments/preload-param/README.md) are
now implemented. [The VM calibration below](#matched-title-implementation-and-vm-calibration)
confirms the name-dependent reduction while retaining all seven explicitly
imported targets under the existing eager loader. Retail remains untested.

## Evidence scope

**READ** means direct original-userspace control flow/metadata, pinned
orbdata, or identified own source. **INFERRED** combines those facts;
**EXPECTED** specifies an unexecuted calibration; **OPEN** needs evidence.
**MEASURED/PRIOR** refers only to the owner's earlier result.

Read the whole `t2/dynlib599:docs/research/t2-dynlib-startup.md` at branch
tip `636080a15840cfe615d8e9ce57a546882f7eaa02`, including N33–N45.
The worktree's older [startup note](t2-dynlib-startup.md) is not the source
for the later TMPS10056 result. **MEASURED/PRIOR, N41:** Random is absent
from 592 at main despite a strong uncalled PLT import, then present with
that existing slot bound after the public load. Rtc is present throughout.
That result establishes neither an exhaustive exec set nor this name gate.

Only original **userspace** under
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/system/common/lib/` was read.
Kt means title `libkernel.sprx`; S means `libSceSysmodule.sprx`.
All code/data locations below are image-relative virtual addresses.

| Image | SHA-256, independently checked |
|---|---|
| Kt | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| S | `43c456e00b59b2bd1303023cbcb463f50c0647854b4837468f8fc6c290b55c23` |

Orbdata was read through git at `contracts/orbdata.lock`'s
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`:

- `measured/ps4/{libkernel,libSceSysmodule}/kernel.json#kernel` supplies
  matching image hashes, import identities and Kt's 599 stub at +0x1d90.
- `external/ps4libdoc/known-names.json#names` supplies names for the import
  NIDs. The original S PLT/JMPREL mapping independently ties +0x2f8 to
  `__sys_get_proc_type_info`, +0x308 to `sceKernelGetProcParam`, +0x2e8 to
  `sceKernelGetModuleInfo`, and +0x338 to `get_authinfo`.
- Sysmodule `gates.json` has no inferred gates. Its `kernel.json` marks
  +0x27d0 and +0x2c70 unanalysed for backward branches. Those datasets do
  **not** establish absence of a gate; the detailed findings below come
  from reading those original routines directly.

Private disassembly and independent ELF readers are under
`/private/tmp/op-preload-param/`. This note contains our descriptions and
metadata, not Sony bytes, listings or translated implementation.

## READ: whether libkernel calls preload

| Location in Kt | Input and decision |
|---|---|
| +0x286c8; +0x286d2 → +0x1d90 | Entry preserves the initial stack pointer and calls 599 immediately. The stub supplies syscall number 599; no list, mask, SDK, ProcParam or module-attribute selection is prepared. |
| +0x298aa; +0x298c8 → +0x2afc0 | Read compiled SDK, then construct the initial 592/608 cache. |
| +0x29e77 → +0x2a440; +0x29ea1 | Run dependency initializers with zero/null arguments, then 596. |
| +0x2a0c6…+0x2a0df | Explicitly load/start the constructed Sysmodule path through ForSysmodule, zero/null arguments. There is no ProcParam opt-out around this call. |
| +0x2a0e2; +0x2a1f5…+0x2a242 | SDK below `0x02000000`: require a valid Sysmodule handle, resolve the preload export, call it, require success. |
| +0x2a0ee…+0x2a3de; +0x2a3de…+0x2a408 | SDK at least `0x02000000`: additionally resolve/query `sceSysmoduleIsCameraPreloaded`; camera/memory setup then converges on the same preload-export call. Query failure also converges there. |

**READ:** successful startup does not have a title-controlled branch that
omits the callback itself. Missing Sysmodule/export, invalid SDK query or
preload failure reaches the runtime's error/trap handling, not a supported
route to main with preload disabled. S+0xc30 transfers to S+0x2c70 without
checking a caller argument.

There is a separate optional load of `libSceDbgUBSanitizer.sprx` at
Kt+0x2a09e…+0x2a0b1. Its gate uses the process word read from sysctl
`{1,14,41}` at +0x29fac…+0x2a02b, and runtime/sandbox path selection.
This is another potential post-599 addition, not a Sysmodule-table entry
or a ProcParam preload-disable bit.

**599 limit:** the userspace entry has no caller-selected module list to
change. The current void ABI and original caller agree on that usage;
unprepared argument registers alone cannot prove a hidden retail-kernel
arity. ELF/package fields could still affect kernel policy implicitly.
No retail kernel was inspected, and none of this proves that changing the
process name or SDK leaves the hidden 599 inclusion rule invariant.

## READ: complete inputs to the preload selection

The table covers the callback's branch selection, candidate filters and
state controlling continuation. Load-path and load-result inputs follow
separately. A package can supply its own ELF fields; it cannot simply
assign a kernel-returned process word by putting that value in an ELF.

| Input | Origin and use in original userspace | Can our title set it? |
|---|---|---|
| Compiled SDK `v` | S+0xcc0 caches `sceKernelGetCompiledSdkVersion` at +0x187f8; +0xf40 reads it. Kt+0x1a920 obtains ProcParam through 598, requires size at least `0x14`, magic `0x4942524f`, nonzero version, then reads the **u32** at ProcParam+0x10. | **Yes**, own ELF ProcParam; SDK high word at +0x14 is not this consumer's input. |
| Appinfo selection qword `m` | S+0xcf3…+0xd6e reads 72-byte `kern.proc.appinfo.<self pid>` with syscall 202 and caches appinfo+0x20 at +0x18800. Failed read gives zero. S+0x26d0 selects explicit-mask mode exactly when `v >= 0x02500000` and `m` bit 63 is set. | **Launcher/kernel state**, not a ProcParam pointer or a direct SFO read here. A package-to-appinfo producer mapping is **OPEN**; no supported SFO setting is established by this consumer. |
| Development mode | S+0xf70 → +0x4d10 opens `/dev/dipsw`, ioctl `0x40048806`, tests result equal to 1. | No ELF/package assignment identified; machine/runtime input. |
| Debug-assist mode | S+0xf90 → +0x4df0, `/dev/dipsw` ioctl `0x40048807`, result equal to 1. | Machine/runtime input. |
| Authinfo capability 62 | S+0x3970 queries 587 for self and reads caps[0] bit 62; preload compares the helper result with 1. Errors do not become that true result. | Kernel/authenticated identity; setting own `DT_SCE_MODULE_ATTR` does not write it. Package/authentication policy upstream is **OPEN**, not title-granted privilege. |
| Executable-module name | S+0x27f1/+0x280a get the executable handle and 608-based module info; name at saved info+8. +0x286d…+0x2943 recognizes `MonoCompiler.elf`, `orbis-jsc-compiler.self`, `ccWriter`, `JavaJitCompiler.elf`, `ps2-emu-compiler.self`, setting +0x189c8 unless the capability-62 predicate is true. | A reported module/file name, **not** the ProcParam name below. No claim that an ordinary packaged `eboot.bin` can acquire these reported names merely through SFO `TITLE`. |
| 612 success and flags+0xc bit `0x20` | S+0x295a…+0x2a26 initializes +0x189c9, with capability-62 guard. Suppresses every walked candidate on the ordinary path. | Kernel process classification; no direct own-ELF setter identified. |
| 612 bit `0x10` and executable name | S+0x2991…+0x2a39 recognizes `web_core.elf` → +0x18862, `custom_video_core.elf` → +0x1885e. | Requires external classification as well as reported module name. |
| 612 bit `0x40` | S+0x2a3c…+0x2a6e initializes +0x189ca. Combined with +0x1885e it alters first-loop filtering and whether the second loop runs. | External process classification. |
| ProcParam name `SceSpZeroConf` plus 612 `0x40` | S+0x2a9c…+0x2ae3: successful 612 with bit `0x40`, nonnull ProcParam, size at least `0x40`, nonnull pointer at +0x18, bounded string comparison → +0x189cc. | Name pointer/string **yes**; required classification **not established as title-settable**. |
| ProcParam name `SceSpcPlayerCore` plus 612 success | S+0x2aea clears +0x189cd; +0x2aff queries 612. On success, +0x2b6f…+0x2ba1 applies the same ProcParam size/pointer checks and compares +0x18 with this name → +0x189cd. **No flags-bit test on this path.** | **Yes**, own process-name pointer/string, conditional only on 612 succeeding and ordinary-mask mode. This is the useful candidate. |
| 612 bit `0x02` and executable name | S+0x2a74…+0x2a95, +0x2bad…+0x2bc7 recognize `bdj.elf` and set +0x189cb. Tested for first-loop Fios2/libc/DiscMap. | External bit plus reported module name. |
| 612 process-type word at +8 | In the ordinary second loop, GnmDriver (index `0x0d`, predicate +0x25f0) has an additional 612 query at +0x31de…+0x32ec. Types 1, 4, 8 suppress it; the two video-process globals also filter it. | Kernel reply, not a ProcParam field or a separate 610 call. |
| SDK table and fixed module indices | S+0x2f80 selects +0x8a60 for `v >= 0x05000000` or development mode, otherwise +0x89c0. | SDK changes order; title cannot edit original Sysmodule tables. |
| Registry preload-error policy | S+0xe4b…+0xe97 reads key `0x78020500`, through the registry helper or capability-dependent route. Cached +0x18852 is true only for successful value 1; +0x1060 returns its inverse. | Runtime registry policy; no own ELF/SFO setter established. |
| Earlier preload failure | +0x18861 starts clear and can be set after a failed load under tolerant policy. Subsequent NetCtl…CommonDialog/Ssl2/Http2/new NP APIs can then be skipped (+0x3358…+0x3375 and explicit-mask equivalent). ENOENT versus other errors and strict policy control fatal handling. | Packaging can affect whether our own PRXs exist/work, but inducing a failure is not a clean supported preload-disable switch. |

612 bit `0x80` separately initializes +0x1885f. **It is not** the byte
tested at +0x3043/+0x3242; those read +0x1885e. Bit `0x80` participates in
graphics path selection described below. PID and query success/error
status are inputs to all these helpers; they are not extra ELF flags.

## READ: both table walks and the name-gate proof

Both SDK tables contain the same 38 nonzero indices and two terminal
zeros. They differ only by moving RazorCpu from near the end to immediately
after Rtc. Positions 1–2 (libkernel, LibcInternal) are not walked.
Positions 3–6 are Mat, DiscMap, Fios2, libc. The remaining 32 are Net,
Ipmi, Mbus, RegMgr, Rtc, AvSetting, VideoOut, GnmDriver, AudioOut, AudioIn,
Ajm, Pad, Camera, Dbg, DbgAssist, NetCtl, Http, Ssl2, Http2, NpCommon,
NpManager, NpGameIntent, NpWebApi, NpWebApi2, SaveData, SystemService,
UserService, CommonDialog, SysUtil, RazorCpu, RazorCpu_debug, Perf, with
RazorCpu's position adjusted as above.

| Group | Filter locations and decisive facts |
|---|---|
| DiscMap/Fios2/libc, first loop | +0x3020…+0x3072: capability-62, executable suppression, `0x20`, video-name/`0x40`, ZeroConf, **PlayerCore**, then bdj. PlayerCore test is +0x305e. |
| Mat, first loop | +0x3078…+0x30f4: comparable suppression including **PlayerCore at +0x30d5**; also requires development mode and excludes the relevant video profile. |
| Every second-loop candidate | +0x3219 tests fixed index mask `0x7e8ffdfffe0`. Independent decoding verifies **all 32 indices of both tables are covered**. Common filters +0x321f…+0x3264 include **PlayerCore at +0x325d**. |
| Second-loop entry / trailing loads | +0x31b5…+0x31c5 can omit the loop for the custom-video profile. +0x33f2 can append WebKit2ForVideoService and OrbisCompatForVideoService, but only for the distinct `web_core.elf` flag +0x18862. PlayerCore alone does not set it. |

Thus a fresh ordinary title with PlayerCore set and no web-core classification
makes **zero calls to S+0x1530 from this preload routine**, independent of
its chosen ordinary SDK order. This excludes the callback's table loads,
not mappings already present when the callback starts.

Remaining ordinary per-entry filters, reached when common suppression is
clear:

| Candidate | Additional condition for attempting the preload |
|---|---|
| DiscMap | SDK below `0x02000000` (+0x3106…+0x3110). |
| Dbg, Perf, RazorCpu_debug | Development mode (+0x329a). |
| DbgAssist | Debug-assist mode (+0x3310). |
| RazorCpu | SDK at least `0x04500000` or development mode (+0x331f). |
| Http2 | SDK at least `0x07000000` (+0x333f). |
| NpGameIntent, NpWebApi2 | SDK at least `0x07500000`, or special interval `0x07008660`…`0x07008699` inclusive (+0x32f4…+0x3308). |
| GnmDriver | Additional process/video test described above. |

Changing SDK alone never clears ordinary Net/Ipmi/Mbus/RegMgr/Rtc and
other unconditional candidates. Setting SDK to zero while keeping a valid
ProcParam still takes an ordinary table; corrupting the header prevents
normal libkernel startup rather than providing an opt-out.

## READ: explicit mask and module-loading inputs

The explicit path is a different mechanism, at S+0x2ca5…+0x2f7b.
If `m = 0x8000000000000000` with SDK at least 2.50, no selection bit is
set and it makes no table loads. **This is not an established title SFO
knob.** `m = 0` does the opposite: it selects ordinary tables.

Its selectable bits, independently decoded from +0x8b00/+0x8b90, are:

| Bits | Candidates in ascending bit order |
|---|---|
| 0–14 | Fios2, libc, Net, Ipmi, Mbus, RegMgr, Rtc, AvSetting, VideoOut, GnmDriver, AudioOut, AudioIn, Ajm, Pad, Camera |
| 15–26 | Dbg, NetCtl, Http, Ssl2, NpCommon, NpManager, NpWebApi, SaveData, SystemService, UserService, CommonDialog, SysUtil |
| 27–32 | Perf, WebKit2ForVideoService, OrbisCompatForVideoService, Mat, RazorCpu, RazorCpu_debug |
| 36–38 | Http2, NpGameIntent, NpWebApi2 |

There is no separate DbgAssist selection bit: the selected Dbg entry
becomes DbgAssist when debug-assist mode is true. Dbg requires development
or assist mode; Mat/Perf/RazorCpu_debug require development mode; RazorCpu
has the 4.50-or-development gate. This path does not reuse the ordinary
common process/name suppression. It retains error-policy/prior-failure
handling. Consequently PlayerCore is not sufficient if a launcher supplies
an enabled explicit mask. Selecting a valid **pre-2.50** ELF SDK removes
that uncertainty for the proposed calibration without writing appinfo.

Once a candidate is admitted, S+0x1530 and +0x1e50 have these additional
inputs; none is a general title-controlled callback-disable field:

| Input and source | Effect / title control |
|---|---|
| Original 64-byte module rows at +0x107d0: name, flags, live reference count, prerequisite-index array | Existing positive count returns without a new load; a loaded prerequisite can reject the request. Fixed flags choose path classes. These are **Sysmodule's own rows**, not our ELF's `DT_SCE_MODULE_ATTR`. |
| 587 caps[0] bits 61/60, helpers +0x3810/+0x3830 | With row flag `0x4`, choose application PRX path; otherwise use original system path construction. Our package controls its own PRX files, not these process capability bits. |
| Registry `0x7802c000` bits 0/1 | Cached +0x18850/+0x18851 select debug Fios2 / debug Face variants. Face is not a candidate in these preload tables. |
| Sandbox status / random mount word | `sceKernelIsInSandbox` and `sceKernelGetFsSandboxRandomWord` choose system mount prefix. They do not choose an empty table. |
| Development/assist, registry workaround `0x78028300` | +0x1010 affects application-load fallback/error handling. Runtime input. |
| Registry `0x78020b00`, SDK >= `0x10000000`, module parameter from 649 index 8 | Controls application Fios2/libc SDK-version checking and possible unload/fallback. The loaded PRX supplies its own module SDK; that is distinct from executable compiled SDK. |
| Development dipsw values from ioctls `0x40088808/09`; 612 `0x80`; registry token `0x0cae671adf3aeb34`; Neo mode, SoC ID, graphics-memory configuration | Select graphics/Neo/debug/system-ex variants in +0x1e50 and its helpers. Hardware/runtime state, not an ELF preload mask. |
| 594/initializer results, file presence, module SDK and module parameter validity | Affect success, fallback, validation or fatal/tolerant continuation. Our own PRXs are controllable, but removing required SDK files can kill startup; it is not evidence of empty successful preload. |

`sceLibcParam` (ProcParam+0x38), `sceKernelMemParam` (+0x40), the
filesystem parameter (+0x48), stack/priority/affinity pointers, and other
ProcParam fields are **not read as preload-disable inputs in the traced
decision chain**. They have independent runtime initialization functions;
retain valid settings. Kt itself uses +0x18 for the initial thread name at
+0x29f3a/+0x29f4b, consistent with the field's name-string role.

No traced callback branch parses `param.sfo`, `SYSTEM_VER`, `APP_VER`,
`ATTRIBUTE`, `ATTRIBUTE2`, or our ELF's module/import attributes. These are
not alternate names for `m`, 612 flags or 587 capabilities. The launcher
could derive appinfo/profile policy from package metadata; **that upstream
mapping remains OPEN**, as do retail permission checks on appinfo writes.
The [appinfo research](t2-appinfo-write.md) establishes SysCore's userspace
setter, not a supported title self-write or SFO-to-mask contract. This
positive ProcParam route does not depend on claiming such a contract.

## EXPECTED: concrete calibration design, not built or run

Use a matched own-title pair, A/B, with original title libkernel and
Sysmodule. Keep the title ID, SFO contents, package flags, dynamic tags,
imports, module attributes, SDK and all other ProcParam fields identical.
Use a valid ProcParam with size `0x50`, magic `0x4942524f`, version 3,
compiled SDK **`0x01000051`**. That SDK is already used by the earlier
title and is below both 2.00 camera setup and 2.50 explicit-mask selection.
Keep valid libc/memory/filesystem parameter blocks.

Change only the contents of an own read-only 17-byte name buffer addressed
by **ProcParam+0x18**:

| Variant | Name including final NUL | EXPECTED effect |
|---|---|---|
| A | `OpPreloadControl` | Ordinary table baseline for this process. |
| B | `SceSpcPlayerCore` | Set +0x189cd; zero admitted table entries, given successful 612. |

Both strings have 16 characters, allowing identical layout and pointer
relocations. Verify the **final** OELF's PT_SCE_PROCPARAM address, size,
SDK, mapped name target and relocation, then the final packaged eboot's
identity. This changes our own name data, not Sony code, privileges,
launcher state or a loaded Sony global. The special value is a discovered
compatibility exception; support for using it in an ordinary title is
what the calibration must test.

Use an own freestanding entry/CRT and static formatting/syscall transport,
without imports from application `libc.prx` or Fios2: standard CRT calls
such as `atexit` can fail if B successfully suppresses their preload.
Do not mistake that expected fixture dependency for a failed name gate.
Retain valid process/libc parameter metadata for original bootstrap userspace.
No app-local observer PRX or pre-main constructor is needed.

Use strong **uncalled PLT-only** imports from Rtc and Random as controls,
verified as JUMP_SLOT-only in the final OELF; no DATA/TLS import confound.
Capture the complete bounded raw **592** list and 608 metadata into own BSS
as main's first action. Never substitute the SDK-gated public list (659).
Only afterward record: exact 598 ProcParam size/SDK/name readback, 612
success/type/flags, 587 result/capability bits, appinfo read result/qword,
and libkernel/Sysmodule identity. These are self queries; do not alter the
inputs, call unresolved imports or explicitly load anything before capture.
Separate full basenames/order and categorical results from private addresses.
Failed/partial/oversized censuses are unknown, not absent.

| Outcome | Meaning for preload and the exec question |
|---|---|
| B reaches main with far fewer table members than A, inputs/name verified | Supports effective suppression in a legitimate title. Members lost in B are consistent with later ordinary preload in A, but the name is also visible to the hidden loader: the pair alone does not prove identical post-599 sets. |
| B lacks Rtc, Random stays absent | Rtc is no longer inevitably present at main; Random reproduces the earlier negative PLT control. Both are absent from the complete visible list at this boundary, not independently proven physically unmapped. |
| B contains Rtc despite effective empty walk | Its presence needs an earlier mapping or another dynamic-load source; it is no longer explained by this table callback. This does not assign the mapping specifically to 599. |
| B contains only eboot/libkernel/LibcInternal/Sysmodule | Useful small main-entry set for this binary/profile. It is **not** proof 599 mapped precisely these four, or that Sysmodule was already mapped at 599. |
| A/B lists identical | Does not refute the static name gate: all candidates could already have been mapped before the callback. Confirm query success, name relocation, matching original runtime and complete censuses; earlier load timing remains OPEN. |
| B fails before main | No exec-set inference. Check package admission, actual name pointer/relocation, runtime/query identity and accidental dependency on suppressed SDK PRXs; no assumption that preload was successfully suppressed. |

In a successful B run with no intervening removals, the main list contains
the visible post-599 set **plus** any later additions from dependency
initializers, optional sanitizer loading, explicit Sysmodule loading and
its dependencies. Since those later sources can overlap the earlier set,
one cannot just subtract Sysmodule and call the remainder the exec set.
Distinguishing objects already mapped at exec from newly mapped inside 599
also requires an earlier observation. Exact equality still needs a permitted
early boundary or independent evidence excluding every later addition.
Nothing here generalizes title results to ShellCore's authenticated profile.

## Initial research validation and handoff

**READ validation:** independent ELF mapping and import-name resolution;
both 38-entry orders, both terminal-zero pairs, all 32 common-mask members,
both SDK switch tables and the explicit-mask mapping decoded; name-branch
fallthrough and all three PlayerCore skip sites checked directly. Compiled
SDK/header checks and both libkernel callback paths checked directly.
`git diff --check` and new-file whitespace/local-link checks pass.

Only this research file changes, uncommitted. No kernel, architecture or
ADR edit; no build, VM/console run, retail-kernel inspection, console-log
read or access to `~/src/orbkit-dev/logs`. `bd prime`, `bd show op-mol.42`
and `bd update op-mol.42 --claim` could not open the shared Dolt database:
`openat LOCK: operation not permitted`; show/update also reported the
unwritable shared workspace-gate lock. No issue mutation succeeded.
The parent issue remains with the owner; the proposed title is a design.

## Matched-title implementation and VM calibration

2026-10-23, subsequent owner instruction. This supersedes the earlier
design-only disposition, not the exec-set evidence limit. Sources are in
[tests/experiments/preload-param](../../tests/experiments/preload-param/README.md).
The focused runner is
[preload_param_guest.py](../../tests/orbis/preload_param_guest.py).

**OWN implementation:** one freestanding linked program, valid parameter
blocks and one static formatter, with no application-libc CRT dependency.
Control is packaged as **TMPS10057**, SPC as **TMPS10058**. Their executable
title IDs are not embedded: final OELFs differ only in the 17-byte name
buffer addressed by ProcParam+0x18. The final SELF payloads have the same
property; their required SHA-256 integrity fields also differ. Independent
verification checks embedded headers, every mapped segment, both container
digests, exact pair differences, stage hashes and name-pointer relocation.
The SDK converter's other generated metadata is shared within the pair.
Distinct package `TITLE_ID`/`CONTENT_ID` are an explicit retail-policy
confound, not another executable change. Package title/settings stay equal.

The seven **strong uncalled PLT-only** targets are Random, Rtc, NpManager,
NpCommon, libkernel, LibcInternal and Sysmodule. The final verifier checks
exact provider/library identities, one JUMP_SLOT with no DATA/TLS use per
probe and matching bounded own PLT/GOT/ordinal; linked-code disassembly
rejects direct calls/jumps to their stubs. The only additional import is
the existing debug-text transport, used after capture.

Main first saves one bounded 592 list and 608 metadata/names in original
order, then each own import slot, 612 success/error and own ProcParam
identity/SDK/relocated-name checks. No queried pointer or import is called,
and there is no explicit load, second census or service operation. Saved
results are emitted only as categorical `preload_summary` records plus
basenames; no handles, addresses, raw process flags or result numbers.
Malformed/incomplete censuses cannot prove absence. The unchanged normal
title experiments retain their own capture/build behavior.

**MEASURED/VM, final handoff pair:** artifacts under
`/private/tmp/op-preload-calibration/build-release/` and
`/private/tmp/op-preload-calibration/vm-release-{control,spc}/`.
Both direct-jexec runs use the existing supervisor snapshot image,
eight CPUs, 4 GiB, original title libkernel and isolated Sony jail/VNET.
This is kernel ABI calibration, not firmware-launched title acceptance.
The image source/boot stamp is **14e7255**. The two eager dynlib source files
are byte-identical to this branch at that revision; this is not a claim that
the entire older image equals current main. No kernel/image was rebuilt or
changed, and no loader implementation from the other worker's branch ran.

| Final observation | Control | SPC |
|---|---|---|
| Own ProcParam/name check | valid | valid |
| Raw 612 query at main | success | success |
| Full main-entry 592 census | complete, 37 module basenames | complete, 26 module basenames |
| Each of the seven target providers | loaded yes; slot provider | loaded yes; slot provider |
| Explicit target loads / target calls | none | none |
| Completion/cleanup | complete; guest-exit zero; no remaining eboot; VM powered off | same |

The SPC list is exactly the **ordered first 26 entries** of control.
The control-only suffix, in observed order, is:

1. libSceDiscMap.sprx
2. libSceFios2.prx
3. libc.prx
4. libSceAudioOut.sprx
5. libSceAudioIn.sprx
6. libSceAjm.sprx
7. libScePad.sprx
8. libSceCamera.sprx
9. libSceNpWebApi.sprx
10. libSceSaveData.sprx
11. libSceCommonDialog.sprx

**INFERRED/VM:** the single name change suppresses the later table additions
while the eager exec/599 graph already supplies Random/Rtc/NP and the
other controls. This is a positive functional calibration of the name
route; SPC's remaining broad list is expected from the unchanged eager
loader, not a failed name gate or a retail bootstrap measurement.
The 612 result sampled at main corroborates a stable-process prerequisite;
it does not directly trace the earlier Sysmodule query's return.

Exact eboot SHA-256 for the handoff pair:

| Variant | SHA-256 |
|---|---|
| Control | `ccfae8645a61268ef87dc0d406bfed8c7e306bd44064f42106419fb3e21cd9ac` |
| SPC | `a5e261be173ba1118b7fb1acc0b432096d5004abf871135b2145c42dbf6d4c89` |

Each staged payload, archived VM tar and saved identity manifest matches
all three runtime-file hashes. The SDK libc/Fios2 hashes remain those in
startup N28. Both final safe summaries pass the strict grammar/completion
oracle and agree with their saved private captures. Earlier `build2` and
`build-final`/`build-handoff` pairs also completed; their hashes are not the handoff
identities. A subsequent rebuild/conversion needs its own matching VM run.

**Packaging:** local attempts on the earlier VM-tested `build-final` pair
stage the right payloads and generate SFO/GP4, then both return 1 when
PkgTool.Core aborts in AppleCrypto ephemeral RSA-key import during
LicenseDat signing. No usable signed PKG, handoff-pair signing success,
deployment or retail run is claimed. Private outputs are under
`/private/tmp/op-preload-calibration/package/{control,spc}/`.
The runbook gives supervisor build, same-payload VM, make-pkg, identity
verification, deploy, install/record and value-free extraction commands.
It keeps package output separate from tested stages and requires successful
signing before deployment. No console command was executed by the worker.

**Retail interpretation:** control-minus-SPC identifies the members whose
main-entry presence depends on the control startup path. Attributing the
difference specifically to preload requires equal early loader policy and
no unrelated addition/removal history; the ELF name and package identities
are visible to upstream policy. With those assumptions, the difference
includes preload-loaded modules and their dependencies, not necessarily
only direct table requests. SPC still permits early dependency initializer
loads and libkernel's later explicit Sysmodule/dependency load. Its complete
main list therefore does **not** establish an exact post-599 set or separate
599's new mappings from preexisting exec objects. The full outcome table is
in the runbook; no title result is generalized to ShellCore.

**Validation:** strict freestanding build and final image/pair/stage/SELF
checks pass. Focused host command:

```sh
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tests/orbis python3 -m unittest \
  test_preload_param test_dynlib599 test_np_startup test_title
git diff --check
```

Results: **34 tests PASS**, including ASan/UBSan on the actual capture's
census/name/slot guards, failed 612 and malformed own-parameter cases, plus
summary privacy/completeness, pair-difference rejection and stage identity.
Runbook shell blocks are syntax-checked without executing console commands;
new Python syntax, relative links and all new-file whitespace pass. Two
final same-binary VM runs pass as above; no broad host or firmware acceptance
gate is claimed. Only calibration code/tests/runbook and this research note
change, all uncommitted. No architecture/ADR/kernel edit or forbidden-log
read. Beads show/claim remains blocked by the same shared Dolt/workspace-gate
permissions; no issue-state mutation succeeded.

## Retail result (2026-10-23, supervisor runs)

**MEASURED-CONSOLE**, the owner's PS4 11.00, the binaries built from this fixture
(`build-supervisor`), installed as packages and launched from the console menu; value-free
summaries only (private captures under `/private/tmp/op-preload-calibration-retail/`):

| Title | Modules at main (592, in order) | Targets |
|---|---|---|
| TMPS10057 control | 31: eboot, libkernel, LibcInternal, Sysmodule, DiscMap, app libSceFios2, app libc, Net, Ipmi, Mbus, RegMgr, Rtc, AvSetting, VideoOut, GnmDriver, AudioOut, AudioIn, Ajm, Pad, Camera, NetCtl, Http, Ssl2, NpCommon, NpManager, NpWebApi, SaveData, SystemService, UserService, CommonDialog, SysUtil | Random not loaded, slot at the resolver; Rtc, NP, bootstrap loaded and bound |
| TMPS10058 SPC | 4: eboot, libkernel, LibcInternal, Sysmodule | Random, Rtc, NpManager, NpCommon not loaded, slots at the resolver; bootstrap loaded and bound |

Both runs: ProcParam valid, 612 success, census complete. With an empty preload, the
modules present at main are exactly the executable, libkernel, libSceLibcInternal and
libSceSysmodule. Every other module of the ordinary title, including DiscMap and the
app-local libc.prx and libSceFios2.prx, comes from the Sysmodule preload. This is the
evidence for the eager table `runtime/policies/dynlib-eager.def` (op-mol.42).
