# T2 — r61: ShellUI fails startup relocation before Mono initialization

2026-10-25; research only; branch `t2/diag61`, supplied base `main@2201ef4`.

**Finding:** PID **1080** dies because startup syscall **599** returns
**ENOENT**, after the loader cannot bind ShellUI's address-taking import of
**sceKernelGetHwSerialNumber**. The selected **libkernel.sprx** lacks that
export; **libkernel_sys.sprx** contains it. Original libkernel then deliberately
traps, producing signal **10 / SIGBUS**. This is before executable entry,
constructors/preload and managed initialization. No Mono assertion or ShellUI
core is supplied. The immediate repair concerns the exec runtime selection,
not a JIT mapping or IPMI reply. Static inspection identifies a second loader
problem behind it: discovery of a second file sharing an already loaded module
identity, needed for eleven SNS function addresses.

## E1 — Sources and limits

R = `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/r61-dynlim/`.
F = `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/ps4fw-11.00/11.00/`.
`trace:L / T` means physical line L and trace clock T in **milliseconds**.
Console citations include their separate wall clock. Terminal/deci text is
interleaved across processes and has no per-line trace timestamp.

**MEASURED** labels observations in R; **READ/userspace** labels independent
ELF metadata/control-flow inspection under F, described in our own words.
**READ/repository** labels this checkout's implementation, not Sony behavior.
**ASSUMED** labels deductions, priorities and proposed acceptance criteria;
confidence is stated where useful. No hidden Sony kernel contract is inferred
from an OpenProspero return. Bead IDs below are routing suggestions from the
request and existing notes; their live scope/status was not queried.

**MEASURED:** setup.txt:1–5 gives eight CPUs, a 300-second observation, no
workarounds, isolated VNET and orbis.ko SHA-256
`a192f7856f38f6bb04ec840870bf19dfad28d75efe3b2f14a72761d20a10cb8a`.
The run's module identity is distinct from the focused build hash in
[dynlib limits](t2-dynlib-limits.md); no build equivalence is claimed.
Terminal:167–173 identifies NPXS20001, appType **5**, the sandbox root,
`/app0/eboot.bin` backed by `/system_ex/app/NPXS20001/eboot.bin`, and
PID **0x438 = 1080**. SysCore is **1051**, ShellCore **1058**, AV **1049**.

## E2 — Last calls, thread attribution, log and missing core

**MEASURED:** exact PID-column filtering finds **53** individual trace rows
for 1080, including 40 image-map records. Only two are generic `fail` rows:
the successful-exec reporting artifact and the fatal 599 return. Matching
the substring `1080` alone incorrectly includes timestamps, other PIDs' IDs
and named-object handles.

| Event | Evidence |
|---|---|
| Child sets up its log descriptors | trace:6361–6364 / **12478–12479**: chdir succeeds; `/dev/deci_stdin`, `deci_stdout`, `deci_stderr` open as **0/1/2**. These devices are available. |
| Only explicitly identified ShellUI thread | trace:6396–6398 / **12490**: **TID 100137** executes `/app0/eboot.bin`. |
| Exec succeeds | trace:6410–6413 / **12513–12514** maps the executable and handle **8193**, `/yPdVBPimmI/common/lib/libkernel.sprx`, then records `proc exec-success`. The adjacent `fail execve ... errno -2` is the internal successful-exec return convention, not ENOENT or another failed launch. |
| Live thread evidence during loading | setup.txt:153 records **NLWP=1** for 1080. Its stack at :277 identifies **100137**, in `sce_find_export → sce_resolve → sce_dynlib_data_need → sce_load_graph → sys_dynlib_process_needed_and_relocate`. |
| Last successful recorded map | trace:18545 / **24681** maps handle **38**, `libmonosgen-2.0.sprx` at **0x800be0000**. `libScePsm.sprx` was mapped at :17623 / **23568**, base **0x800870000**. Mapping is not runtime initialization. |
| Last actual failing call | trace:18984 / **25155**: `dynlib_process_needed_and_relocate()` (**599**) → **−1, errno 2 / ENOENT**. The return row has no TID field. |
| Fatal event and exit | trace:18985–18987 / **25156–25162**: 1080 sends signal **10** to itself; exits with reason **2**; SIGCHLD **20** goes to SysCore. |

**ASSUMED, high confidence thread attribution:** TID **100137** is the startup
thread returning from 599 and taking libkernel's failure branch: it is the
exec thread, the sole thread in the captured live snapshot, and its stack is
inside that same syscall. The trace does not provide a TID on the final return
or signal row; this is not a measured core-thread identification. There is no
evidence for a separate Mono/GC/finalizer thread or a per-worker failure list.

**MEASURED fatal diagnostic:** console.log:413, **Oct 24 22:28:19**, says:

```text
sce: pid 1080 (eboot.bin): unsupported unresolved-data: eboot: PgGve9EvhPE#Bp#B relocation type 1
```

This is the loader's diagnostic, not a Sony/Mono assertion. A case-insensitive
search of terminal.txt and deci.txt finds no Mono message or assertion. The
sole PSM match, terminal:146, is **ShellCore's** `PsmSharedDmem 0 msec`, before
ShellUI launch. Terminal:173's failed `sceKernelSetCoredumpAppInfo` is also a
**parent SysCore** message, not a failed syscall made by 1080. ShellCore's
`ShellUI 158 msec` (:188) measures its launch initializer, not successful
managed startup. Its later heartbeat messages and 60/70-second watchdog
actions (:1133/:1277) occur long after the **25.156-second** fatal event.

**MEASURED core boundary:** cores.txt:1–62 contains only **Vdec PID 1303,
TID 100145**; :63–122 only **Venc PID 1398, TID 100516**. Both stop at
`0x8000c5954` in their own libc and have their own callers. There is **no
1080/eboot core, register set or backtrace** in that file, nor a raw core in
R's file inventory. Therefore the requested **ShellUI core's faulting thread
cannot be reported from these artifacts**. The capture does not establish
why its core is absent. Do not reuse a codec thread/RIP as ShellUI evidence.
The late klog.txt buffer has no 1080 record; console.log preserves the earlier
diagnostic that it no longer contains.

**MEASURED:** fatal signal is **12.642 s after exec-success**
(`25156−12514`), or **12.666 s after exec entry** (`25156−12490`). Most visible
activity in that interval is dependency mapping under 599. No reached
application timeout is needed to explain the interval.

## E3 — Immediate root cause and kernel requirement

**READ/userspace:** decode the ELF64 dynamic strings, SCE library/module IDs,
symbols and RELA tables; resolve encoded IDs using their base-64 digits,
not DT_NEEDED ordinal correspondence. In ShellUI:

| Location / identity | Meaning |
|---|---|
| Undefined symbol **2615**, `PgGve9EvhPE#Bp#B` | GLOBAL **FUNC**, library ID **105 = libkernel**, needed module ID **1 = libkernel**; known name **sceKernelGetHwSerialNumber**. It is a function address, despite the diagnostic's `unresolved-data` category. |
| Image-relative **0xb13ce8**, addend 0 | **R_X86_64_64 (type 1)** must contain that function's resolved address. Actual runtime destination is **0xf13ce8**, adding the measured executable bias **0x400000**. |
| Image-relative **0xb36bf8** | A second reference to the same function is **JUMP_SLOT (type 7)**. Supporting lazy callable slots alone cannot fill the absolute relocation above. |
| Selected `libkernel.sprx` | Module identity `libkernel`; **no defined export** for that NID/library pair. `libkernel_web.sprx` also lacks it. |
| `libkernel_sys.sprx` symbol **883**, image-relative **0x21800**, length **176** | Defines the NID in export library **libkernel** (`#C#A`, library ID 2, module ID 0). The provider exists in F; the wrong variant was selected. |

**READ/userspace, original selected runtime:** `libkernel.sprx+0x286c8`
is its entry. At **+0x286d2** it calls **+0x1d90**, whose syscall number is
**0x257 = 599**. A nonzero result branches at **+0x286da** to **+0x28735**.
That branch obtains errno and, unless it equals the special value
`0xa0020326`, reaches the deliberate trap at **+0x28742**. The special branch
also has a trap at **+0x2874e**. It does not enter the success initialization
path at **+0x286dc**, or jump to the executable entry at **+0x28731**.
With measured errno **2**, expected trap RIP is **0x800028742** using the
measured runtime base. That RIP is **ASSUMED from control flow**, not read
from a missing ShellUI core. This is not libc's codec `abort` location.

**READ/repository:** `sce_apply` in
[sce_dynlib.c](../../kernel/sys/compat/sce/sce_dynlib.c) refuses an unresolved
GLOBAL relocation unless it is JUMP_SLOT, logs `unresolved-data` and returns
ENOENT (:1334–1364). Syscall 599 propagates that result through
[sce_dynlib_sys.c](../../kernel/sys/compat/sce/sce_dynlib_sys.c):296–335.
This exactly connects the console diagnostic with the measured return.

**READ/repository + ASSUMED causal explanation, high confidence:**
[imgact_sce.c](../../kernel/sys/compat/sce/imgact_sce.c):313–328 selects the
runtime from `sp->title`; [sce_authinfo.c](../../kernel/sys/compat/sce/sce_authinfo.c):155–165
sets that Boolean from whether the vnode path matched the default profile.
[authinfo.toml](../../runtime/policies/authinfo.toml) has no NPXS20001 entry.
Consequently ShellUI falls through the default/title runtime selection, even
though SysCore launches it as appType 5. An existing launch budget does not
change this Boolean. This matches the measured title-variant map exactly.
The full underlying vnode spelling was not traced here; the absence of any
ShellUI profile already explains the default result.

**Required behavior:** choose an evidenced compatible exec runtime **before
599**, preserving the single pinned handle 8193 and coherent module identity,
TLS, auxv and initialization. Route to the existing **op-mol.6** runtime
selection work, with a proposed ShellUI-specific follow-up. This capture and
the provider tables establish the need for the system variant's exports;
they do **not** establish Sony's exact authenticated SELF/authinfo predicate.
Do not invent ShellUI caps/attrs, generalize appType 5 into an unmeasured
privilege rule, add a second libkernel with independent TLS, patch Sony
imports, or return success while leaving the absolute address unresolved.
The selection rule needs separate evidence from the numeric authinfo values.

## E4 — What will fail next: static requirements versus reached failures

**MEASURED:** there are **no other ordinary failed calls by 1080** beyond
599; its exec artifact was explained in E2. It makes no recorded application
IPMI, RegMgr, JIT syscall, device-open or managed-assembly load before death.
The many corresponding failures of PID 1058 must not be attributed to it.

**READ/userspace:** compare every ShellUI undefined libkernel import used by
RELA/JMPREL against defined exports by **NID and library name**:

| Missing from selected runtime; all present in `_sys` | Relocation requirement |
|---|---|
| **sceKernelGetHwSerialNumber** | Absolute address **0xb13ce8**, plus JUMP_SLOT **0xb36bf8**; reached fatal refusal. |
| **sceKernelGetHwModelName** | Absolute address **0xb13cf8**, plus JUMP_SLOT **0xb36c00**; next missing kernel address in the original relocation order. `_sys` definition **+0x218b0**. |
| **aio_read, aio_write, aio_fsync, aio_suspend, aio_cancel** | JUMP_SLOT addresses **0xb35598…0xb355b8**, eight bytes apart; later calls would otherwise hit unresolved-call handling. |
| **statfs** | JUMP_SLOT **0xb37190**. |

These **eight unique imports** are static requirements, not eight executed
failures. The two absolute slots explain why changing only the serial-number
binding does not finish relocation.

**READ/userspace, second loader barrier:** a check of all non-PLT imports in
the **40 measured mapped images**, substituting `_sys` exports only for the
runtime, leaves **eleven** unresolved absolute references in eboot:
**0xb14858…0xb148f8**, stride **0x10**. They name library **libSceNpSns**
(ID **21**, encoded `V`), module **libSceNpManager** (ID **17**, `R`). The
functions cover request create/delete/abort, linked status and Facebook,
Twitter and YouTube token/title operations. All eleven corresponding NIDs
exist in original **libSceNpSns.sprx**. That file declares module identity
**libSceNpManager**, just like **libSceNpManager.sprx**, but exports different
libraries. The mapped NpManager file does **not** export `libSceNpSns`.
ShellUI explicitly declares **libSceNpSns.prx** among its needed filenames;
it is not an absent firmware file or a reason to implement SNS methods in
the kernel.

**READ/repository:** `sce_resolve` (:1190–1201) marks a module-name match as
`provider_found` even when the requested library/export is absent; it leaves
`skipped=-1`. `sce_dynlib_data_need` (:1252–1258) requests discovery only when
`skipped>=0`. Thus the sibling provider is never discovered for these slots.
The resolver already searches multiple loaded objects of the same module
identity; the **discovery decision** is the missing part.

**ASSUMED, high confidence next loader failure:** after fixing the runtime,
599 will reject the first SNS absolute import unless discovery also accounts
for the requested exported library. Validate metadata-only candidate checks,
declared filenames, NID/library matches, alias identity, rollback and arrival
binding. Do not force every DT_NEEDED library eager or fabricate function
addresses. This is a proposed **new sibling-provider discovery bead**.

**READ/userspace, later hardware getters:** `_sys+0x21800` reads
**machdep.icc.hw_info**, asking for **17 bytes**, then copies printable
characters to the output and terminates it; null output is rejected and
sysctl failure becomes a Sony errno. `_sys+0x218b0` similarly uses
**machdep.icc.hw_model**, asking for **31 bytes**. The names are at
**+0x3978b/+0x3979f**.
**READ/repository:** neither leaf is implemented by this checkout's adapter.
**ASSUMED:** once called, these need coherent bounded hardware identity
responses; no observed call yet establishes a boot-fatal dependency or a
retail hardware value. Propose an **ICC identity sysctl follow-up**, separate
from restoring the missing function export.

### Managed runtime and executable memory

**READ/userspace:** ShellUI is a managed/PSM application with native/AOT
images under `psm/Application/`. In `app.exe.sprx`, **mono_aot_file_info**
is at **+0x29380d0**; code/PLT/GOT/unwind and unbox-trampoline descriptors
are also present. `libScePsm` imports `mono_jit_init`, `mono_jit_exec` and
`mono_jit_set_aot_only`. Therefore AOT assets do not establish that runtime
code/trampoline allocation can be omitted, nor does a mapped Mono library
prove it has initialized.

**READ/userspace, M = libmonosgen-2.0.sprx:**

| Location | Actual memory path |
|---|---|
| M+**0x2556a0 → 0x255850 → 0x255a80** | Code-manager reservation eventually allocates executable code storage when its reusable storage is exhausted. |
| M+**0x255b6f…0x255b9a** | Calls **mono_valloc** at **+0x25d360** with Mono flags **0x107**, retrying without the address hint on allocation failure. |
| M+**0x25d371…0x25d3c3** | Keeps CPU protection bits **flags & 7**, yielding **7 / RWX** here; constructs mmap flags **0x1002** (PRIVATE|ANON), optionally FIXED from flag bit 0x80; passes fd **−1**, offset **0**, to **+0x26cf50**. A `/dev/zero` fallback exists after failure. |
| M+**0x26cf64…0x26d00d** | For **EXEC + PRIVATE + ANON**, intercepts mmap: calls **sceKernelJitCreateSharedMemory** (name `mono_mmap_rwx`), then **sceKernelJitCreateAliasOfSharedMemory**, then **sceKernelJitMapSharedMemory**, closes both temporary FDs, and traps with `int 0x41` if no mapping was obtained. Other combinations go to ordinary mmap. |
| `_sys+0x18890/+0x188d0` → **+0x2140/+0x2160** | JIT create/alias wrappers issue syscalls **533/534**, returning real descriptors through output pointers on success. |
| `_sys+0x18910…0x189a7` | JIT map first uses fd ioctl **0x40188009** to obtain address/length, then mmap with **0x11 / SHARED|FIXED**, the alias FD, requested CPU protection, and offset **0**; returns the mapping through its output pointer. |
| M+**0x25d5f0…0x25d649** | **mono_mprotect** ultimately forwards the low three CPU protection bits to mprotect; do not discard execute permission. |

**READ/repository:** syscalls.master:1395 leaves **533–537 UNIMPL**; the
current generic mmap implementation alone cannot supply these descriptor,
alias, ioctl and shared mapping contracts. **ASSUMED conditional next blocker:**
if this code-allocation path is taken, JIT shared memory is a concrete missing
surface. Acceptance requires actual shared storage, correct writable/executable
permissions, descriptor/alias lifetime and execution of emitted code, including
after temporary FD closure. Returning a dummy descriptor or accepting plain
anonymous RWX alone does not satisfy the original path. Ordinary mmap/mprotect
and 16-KiB alignment remain prerequisites. Neither a failed RWX mmap nor a
533/534 call is **MEASURED for 1080**. Propose a **Mono JIT shared-memory bead**,
not a claim that Mono caused this death.

## E5 — Ranked follow-up routing

All priorities and acceptance suggestions are **ASSUMED**. Rows distinguish
the directly blocking loader work from measured failures elsewhere in the
same run and requirements not yet reached by ShellUI. No beads were created,
claimed, updated or closed, and no status is inferred from an older note.

| Rank / bead routing | Evidence and next concrete result |
|---|---|
| **1 — op-mol.6; proposed ShellUI runtime-selection follow-up** | **MEASURED** fatal 599/ENOENT at trace:18984 / **25155**, selected title runtime at :6411 / **12514**. **READ** eight missing kernel imports all supplied by `_sys`. Require compatible single exec runtime and resolved absolute function addresses before original startup; keep identity policy evidence separate from guessed caps. |
| **2 — proposed new sibling-provider discovery bead** | **READ E4**: eleven SNS absolute imports, original sibling file present, same module identity/different exported library. Require bounded library-aware discovery and binding of the actual original file; then 599 must really complete. This follows the runtime problem before any managed/service initialization. |
| **3 — proposed new Mono JIT shared-memory bead** | **READ E4**, conditional: **533/534**, fd ioctl **0x40188009**, shared fixed mapping with executable/writable protection and FD lifetime. Require original code allocator to receive usable storage. Rank reflects a concrete missing runtime contract, not a measured execution order relative to all constructors. |
| **4 — op-gf6.16, IPMI steps 5/7/8** | **MEASURED:** no op **0x241/242/243** entries in this run; step 5 async remains unreached. At trace:6540 / **12538**, ShellCore's **0x463** is **ENOSYS**, relevant to metadata/acceptance in step 8. Step 7 needs cancel/death/exec/restart/lifetime and step 8 concurrent-session/correlation/metadata validation when original clients progress; no 1080 IPMI is observed. Current queues/flags have advanced: **84** 0x491 replies are **EBUSY**, **8** 0x493 replies succeed; 0x252 has **20,254 EAGAIN** and **3,035 ENOTCONN** replies (whole-run counts, explicit operation returns only). Do not recycle the old “all flags/queues ENOSYS” diagnosis or count empty polls as failures requiring fake messages. |
| **5 — op-mol.27/.32, AV bootstrap and follow-up** | **MEASURED:** ShellCore AV 0x320 → **ENOTCONN**, trace:3170 / **11693**; SysCore sendto(fd **3**) → **ENOTSOCK**, :19000 / **25165**, during processing after UI death. Terminal:586 onward waits for UMD event **5**; deci:44/47 says it is ignored. Require actual inherited socket, original AV handshake, device/display progress and real completion; not merely a published server or synthetic ready flag. These may affect subsequent UI progress but did not cause its 599 failure. |
| **6 — op-mol.40, RegMgr writes/state** | **MEASURED:** **707** ShellCore and **775** AV `orbis_regmgr_call` failures, all **ENOENT** (first ShellCore trace:2856 / **10891**, AV :58 / **437**); terminal:34–51 reports user-registry/inventory problems. Require correct key/domain attribution, typed mutation/reset/readback, coherent users and AV state. No RegMgr failure belongs to 1080. |
| **7 — op-mol.25, mbus** | **MEASURED:** SysCore `/dev/mbus` → **ENOENT**, trace:1180 / **5819**, terminal:12. AV's separate `/dev/mbus_av` exists (setup:52). Deliver actual device/events and original producers through functioning transport. EAGAIN on a queue does not prove device event production. |
| **8 — op-mol.37, readiness producers** | **MEASURED:** compositor waits on EVF mask **0xa** until harness teardown interrupts it, trace:270963 / **318347**; original UI never gets past relocation. Terminal:365's ShellCore “Completed initialization” is not UI readiness. Require real compositor/system/UI producers and heartbeat progression after prerequisites; do not seed completion flags. |
| **9 — op-mol.30, UVD; separate Venc follow-up if needed** | **MEASURED:** Vdec `/dev/uvd` → **ENOENT**, trace:174591 / **206472**, then its self-signal at :177092 / **209475**. deci:48–50 carries the known Vdec failure tags; its core is PID **1303**, not 1080. This matches the original delayed-abort path described in [r32](t2-diag-r32.md#vdecproxy). Venc PID **1398** separately emits `00BB0063` (deci:51) and traps at trace:257287 / **303091**; retain the SoC-selection diagnosis from r32 rather than assign that tag to missing UVD. |
| **10 — proposed ICC hardware-identity sysctl follow-up** | **READ E4**: hardware serial/model getters need `machdep.icc.hw_info` / `hw_model`. Require bounded, coherent values appropriate to the emulated platform and known error behavior; no invented retail serial or unsupported universal success. Their invocation/fatality is unmeasured here. |
| **11 — op-mol.35 / .36 / .38** | **MEASURED:** whole-run **55 #616**, **104 #627**, **13 #638**, **2 #639** failures, all **ENOSYS**, from ShellCore. First examples trace:3429 / **11762**, :2740 / **10702**, :5070 / **12072**, :5423 / **12350**. Continue name-query, CPU accounting and storage/update contract work respectively; nosys's zero-argument display is not an ABI layout. None is 1080's fatal return. |
| **12 — op-mol.41, cleaner/enumeration lifecycle** | **MEASURED:** cleaner PID **1141** reaches **#395 → ENOSYS**, trace:36879 / **46165**, then exits with reason **1** at :36888 / **46172**. Continue getfsstat/enumeration and original lifecycle diagnosis, subject to scope reconciliation; don't manufacture a resident cleaner. Later than 1080's death. |
| **13 — op-mol.44, named objects** | **MEASURED:** one create failure, **ENAMETOOLONG**, ShellCore trace:6844–6845 / **12574**, `SceTeamChatUserSessionManagerDBR`; no create-capacity/EMFILE failure. The 40-image ShellUI map also shows the former 64-name admission stop has been passed. Preserve capacity, reuse, stale-ID and cleanup validation, but there is no evidence for a new named-object capacity cause here. |

**MEASURED recurrence:** later ShellUI PIDs **1213** and **1399** fail 599
with ENOENT at trace:108976 / **129123** and :265934 / **313352**.
Console:893 / **22:30:03** and :1736 / **22:33:07** repeat the same serial
function-address diagnostic. The terminal heartbeat recovery does not establish
that either retry reaches managed startup. The aggregate records three eboot
599 failures (trace:271955), consistent with these three individual lifetimes.

## E6 — Reproducibility and validation

**READ/userspace provenance:** the following SHA-256 values were recomputed
from F. Addresses above are image-relative ELF VAs unless explicitly called
runtime addresses. Names were cross-checked against the existing orbdata
`external/ps4libdoc/known-names.json`; the encoded symbols and exports were
independently read from these **11.00 files**, not inferred from that name
database's older firmware ranges.

| File relative to F | SHA-256 |
|---|---|
| system_ex/app/NPXS20001/eboot.bin | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |
| system/common/lib/libkernel.sprx | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| system/common/lib/libkernel_sys.sprx | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| system/common/lib/libSceNpSns.sprx | `43a664cdc5ec2fbb9ea53d069f6750de442cc2900e657fc34507bd05ef396da0` |
| system/common/lib/libScePsm.sprx | `3d706d9315e1216ed10e4b11ec177c66dc446533264f12e900427ff0efaf7664` |
| system/common/lib/libmonosgen-2.0.sprx | `35bbd9e11a5cc4b6863353fa425f096fc5b1dd8d15dc49cadb757894d4afa22a` |
| system_ex/app/NPXS20001/psm/Application/app.exe.sprx | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |

Validation: exact PID-column census and timing arithmetic; per-operation IPMI
return census; core/process identity check; SCE dynamic symbol/library/module
and relocation comparisons; original startup, serial/model and Mono JIT
control-flow checks with local llvm-objdump; Markdown relative-link and
`git diff --check` validation. Private scripts/disassembly are under
`/private/tmp/op-diag61/`; no Sony bytes or disassembly are copied into this
repository. Only this research document is changed, **uncommitted**. No VM,
console, `bd`, code edit, architecture/ADR edit, commit, push or sync was run.
