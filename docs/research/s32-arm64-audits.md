# S32: arm64 audits of the Orbis personality

2026-11-05. Preparation for `op-xe1.26.10` (M7a), with ordering/coherence inputs to
`op-xe1.26.11` (M8a). Research only; no kernel, module, build-script or architecture changes.
Source snapshot: OpenProspero `ba22e13527d72c925e05b980e4d22e8b96901209`, branch
`s32/arm64-audits`. `fbsd/` below means the read-only local FreeBSD checkout at
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`; repository paths are relative to the root.
For compactness, `orbis/`, `sce/`, `opgpu/` and `modules/` mean
`kernel/sys/compat/orbis/`, `kernel/sys/compat/sce/`, `kernel/sys/dev/virtio/opgpu/`
and `kernel/sys/modules/` respectively. Thus every abbreviated `file:line` identifies a source.

Markers:

- **MEASURED:** counted or checked in this worktree; commands and limits are in section 7.
- **READ:** source or document inspection, with `file:line`.
- **ASSUMED:** proposed repair, effort estimate or runtime consequence; not demonstrated by a
  kernel build or execution. All fixes below are proposals, even where the source defect is READ.

Inputs: [S32 design](s32-arm64-x86jit.md), sections 3.0–3.17, 5 and the M7a/M8a rows
(`docs/research/s32-arm64-x86jit.md:1866`), and
[ADR-018](../adr/ADR-018-arm64-translated-userspace.md), especially decisions 4, 5, 8 and 9.
ADR-018 is accepted and supersedes the older note's proposed-then-accepted sequence.
`bd prime` and `bd show op-xe1.26.10 op-xe1.26.11` were attempted read-only. The latter failed:
`failed to load database "op": openat LOCK: operation not permitted`; the workspace-gate file
was also denied. Bead descriptions/notes were **not verified**. Neither Beads skill location
named by AGENTS.md exists in this environment. No Beads writes or remote sync were attempted.

## 1. Result and scope

**READ:** the port cannot substitute ARM register names for x86 names. Under S32, the Sony
process's GPRs, RIP, RFLAGS, selectors, FS/GS bases and x86 FP state live in the translator's
**XI context block**. The kernel trapframe/PCB describe the ARM translator thread. Sony signal
and 634 layouts stay in the kernel (`s32-arm64-x86jit.md:370`, `:673`, ADR-018 decision 4).
`tf_elr` is useful for a host upcall, not for the lazy-bind guest-RIP test.

**MEASURED:** the three requested trees contain 141 C/H files, 56,329 lines: Orbis 26/13,652,
SCE 113/41,620, opgpu 2/1,057. The personality alone is 139 files/55,272 lines, matching the
scope of the original section 5 census. There are 16 repair groups of compile/link blockers in
eight files (section 2); these are source findings, **not 16 observed compiler diagnostics**.
There are zero inline-assembly sites, zero direct `casueword*` calls, one direct `fueword32`
call and two `suword` calls. Indirect native umtx atomics still matter.

**READ/ASSUMED:** no plain-char signed-byte defect was found (section 3). Ordering work must
cover publication and synchronization, rather than adding a barrier to every flag: most state
already has an sx/mutex/refcount owner. The definite source-level gaps are an unlocked lazy
process-state read, three unlocked rate-limit records and opgpu benchmark/sysctl access paths.
Their arm64 runtime effects have not been reproduced. DMA/HVF coherence remains an M8a question.

This is a census of the checked-in sources, including generated C/H files and module glue.
It is not a full build of FreeBSD, a translator audit, a scan of Sony code or a claim that
every transitively included FreeBSD header compiles. No Sony binary, firmware, title code,
shader or retail kernel was opened. No VM or GPU test was run.

## 2. Compile/link blockers and changes that merely compile

### 2.1 Blocker inventory

Each C-number is one independently reviewable repair group. Multiple occurrences serviced by
the same repair are one group; unrelated repairs in the same file are separate groups.
Evidence in the middle column is **READ**; replacements are **ASSUMED** design.

| ID | Site and break | arm64 equivalent or S32 replacement |
|---|---|---|
| C01 | `orbis/orbis_sysvec.c:29`, `:132`: `machine/fpu.h` resolves on arm64, but includes VFP definitions, not `savefpu`, `get_pcb_user_save_td`, `fpu_save_area_reset`, `cpu_mxcsr_mask` or `fpuuserinited` | Keep the native amd64 initializer in its MD adapter. Seed x87/MXCSR in XI/translator state for translated exec and handler entry. Native ARM VFP/FPCR belongs to the translator; it is not an FXSAVE image (`fbsd/sys/arm64/include/fpu.h:4`, `fbsd/sys/arm64/include/pcb.h:64`) |
| C02 | `orbis/orbis_sysvec.c:79`: `tf_rip` in the nosys log does not exist on ARM | Log guest RIP from the published XI block; use a separate host PC only for translator diagnostics |
| C03 | `orbis/orbis_sysvec.c:103`: `tf_r10`, `tf_rcx`, `tf_r11`, `tf_rflags` normalization is amd64 fast-entry-specific | Keep it on the native amd64 path. ARM tagged fetch uses `tf_x[8]` and argument registers, with guest effects written to XI. Native `cpu_fetch_syscall_args` alone does not implement the three tables or guest indirect-call convention (`fbsd/sys/arm64/arm64/trap.c:135`) |
| C04 | `orbis/orbis_sysvec.c:194`: `NBPDR` is an amd64 page-directory-size macro | Freeze the guest auxv's existing second page-size value as a guest ABI constant (2 MiB), independent of host superpages; do not change Sony's first 16 KiB entry |
| C05 | `orbis/orbis_sysvec.c:54`, `:268`: `la57` and `elf64_freebsd_sysvec_la48/la57` cannot link on arm64 | Define an Orbis-arm64 sysvec from exported native helpers and explicit fields. The ARM `elf64_freebsd_sysvec` is **static** (`fbsd/sys/arm64/arm64/elf_machdep.c:78`); an extern rename cannot work. Exporting it would instead require a supervisor-owned MD change |
| C06 | `orbis/orbis_signal.c:60`: `x86/x86_var.h` and `machine/segments.h` are x86-specific; kmod does not create the `x86` include link for aarch64 | Put native amd64 signal plumbing behind an MD source/guard. ARM `machine/frame.h`, `pcb.h`, `fpu.h`, `md_var.h` are valid headers with different contents. Do not import x86 headers into the ARM host implementation |
| C07 | `orbis/orbis_signal.c:81`: native `sigframe`/trapframe/mcontext overlay asserts and `TF_HASSEGS` are amd64-specific | Preserve measured Sony offsets and siginfo/mask assertions. Isolate native trampoline overlay assertions; guest frames use explicit x86 fields from XI. ARM `sigframe.h` describes a host signal frame, not Sony's (`fbsd/sys/arm64/include/sigframe.h:1`) |
| C08 | `orbis/orbis_signal.c:121`, `:125`, `:155`, `:173`: delivery copies native GPRs, accesses `tf_rsp`, x86 argument registers, segment selectors, `PSL_T/D`, PCB bases and x86 `get_fpcontext` | Build the existing Sony frame from XI, on the guest stack/altstack; enter the ARM translator's registered upcall separately. Host fields are `tf_sp`, `tf_elr`, `tf_spsr`, `tf_x[]` (`fbsd/sys/arm64/include/frame.h:45`), and are used only for that upcall |
| C09 | `orbis/orbis_signal.c:205`, `:209`, `:216`, `:227`, `:239`: sigreturn uses x86 `_MC_FLAG_MASK`, `EFL_SECURE`, `CS_SECURE`, `T_PROTFLT`, XSAVE helpers, frame memcpy and `pcb_fsbase/gsbase` | Validate guest flags, selectors, XSAVE shape and bases as x86 state, then update XI. Keep host sigreturn distinct. A synthetic guest protection trap retains FreeBSD/x86 ABI trap number **9**, not architectural vector 13 and not an ARM exception class (`fbsd/sys/x86/include/trap.h:46`) |
| C10 | `sce/sce_signal_context.h:72`: six native `mcontext_t` assertions and the in/out adapters require `mc_rdi`, `mc_len`, `mc_rip`, `mc_fpstate`, bases and `_MC_HASFPXSTATE` | Leave the fixed-width Sony structure/asserts available on both hosts; isolate the native amd64 adapter. Add the eventual XI↔Sony adapter only once XI v2 is settled. ARM mcontext has `mc_gpregs`/`mc_fpregs` (`fbsd/sys/arm64/include/ucontext.h:74`) |
| C11 | `sce/sce_thread_suspend.c:224`: `REG(n)` expands to missing `mc_rdi`, `mc_fs`, `mc_rip`, `mc_ownedfp`, etc.; `mc_fpstate` also differs | Snapshot XI at tagged calls/PARK. Retain PROC_LOCK, request refs, identity revalidation and the immutable entry snapshot; an ARM `get_mcontext` would otherwise export translator registers |
| C12 | `sce/sce_priv.c:28`, `:41`: ARM `machine/sysarch.h` has no `AMD64_GET_FSBASE`, `AMD64_SET_FSBASE`, `I386_SET_IOPERM` | Keep guest selector values in the Orbis contract; GET/SET copies the guest base through XI, preserves amd64 address/error policy, and never sets host TLS. ARM sysarch instead defines guard-page/SVE operations (`fbsd/sys/arm64/include/sysarch.h:44`) |
| C13 | `sce/sce_dynlib_bind.c:244`: lazy-miss admission reads `tf_rip` | Use XI's syscall-entry guest RIP; preserve the existing `resolver_stub + 21` check. Substituting `tf_elr` would reject every translated miss |
| C14 | `sce/sce_dynlib_bind.c:312`: ARM `machine/trap.h` is empty, so `T_PROTFLT` is undefined | A named guest x86 trap constant, with the existing SIGBUS/BUS_OBJERR behaviour routed through XI signal handling; do not pass an ARM syndrome as a Sony trap number |
| C15 | `sce/sce_vm.c:424`: `NBPDR`/`PDRSHIFT` do not exist in ARM machine headers | Separate guest alignment policy from host superpage optimization. Existing automatic threshold is 2 MiB/shift 21 (`fbsd/sys/amd64/include/param.h:98`). ARM 4 KiB L2 is also 2 MiB, but that is a host implementation detail (`fbsd/sys/arm64/include/pte.h:166`, `:196`); keep guest threshold fixed and use host VM hints independently |
| C16 | `opgpu/opgpu.c:196`, `:431`, `:441`, `:490`, `:491`, `:500`, `:518`, `:689`, `:692`: `rdtsc()`/`tsc_freq` are unavailable | Use `sbintime_t`, `sbinuptime()`, `mstosbt(timeout_ms)` for deadlines and `sbttons(end-start)` for reported ns; check timeout bounds and retain polling/sleep behaviour. This is host transport time, separate from virtual Sony TSC (`fbsd/sys/sys/time.h:127`, `:250`) |

**MEASURED:** 26 lines match `tf_*|td_frame`: sysvec 3, signals 21, bind 1, suspend 1;
the suspend match is only a comment. This grep therefore misses its much larger mcontext
dependency (C11). The 12 `rdtsc|tsc_freq` lines in opgpu include two comments.

### 2.2 Module Makefiles and machine includes

**READ:** no requested module Makefile currently contains a `MACHINE_CPUARCH` test or an
amd64-only compiler flag. There is no demonstrated Makefile parse break. They unconditionally
select the MD-dependent sources above, which causes the module failures.

| File | Existing dependency; proposed build work (ASSUMED) |
|---|---|
| `modules/orbis/Makefile:16`, `:17`, `:20`, `:33`, `:42` | Select native amd64 and arm64/XI adapters explicitly as the source split requires. Use `MACHINE_CPUARCH == "aarch64"`, **not** `"arm64"`, in FreeBSD make conditionals; `TARGET=arm64 TARGET_ARCH=aarch64` is the cross-build pair (`fbsd/sys/conf/kern.mk:145`, `kmod.mk:174`). Keep MI Sony layouts in the common sources |
| `modules/opgpu/Makefile:6` | `opgpu.c`, generated virtio/bus interfaces and `bsd.kmod.mk` are appropriate on ARM; C16 is in C, not make. Keep the same module after the clock conversion |
| `modules/systrace_orbis/Makefile:7`, `:15` | Keep the existing `SYSTRACE_ABI_HEADER` hook and Orbis generated argument definitions. The unmodified local FreeBSD source does not yet have that hook; normal builds apply the existing registered patch. The x86-only errors in `fbsd/sys/cddl/dev/systrace/systrace.c:58` are inside **LINUX_SYSTRACE**, not the Orbis provider. Do not disable systrace_orbis because fasttrap is unavailable |
| `modules/Makefile.inc:13` | Only a reproducible-path flag; no architecture dependency found. Keep it |

**READ:** the kernel build wrapper still hardcodes `TARGET=amd64 TARGET_ARCH=amd64`
(`tools/build/build.sh:99`). `kernel/conf/OPENPROSPERO:8` includes the selected architecture's
GENERIC. arm64 needs `COMPAT_FREEBSD10`: otherwise generated compat10 slots become unavailable,
rather than necessarily producing a compile error (`orbis/orbis_sysent.c:38`,
`orbis/syscalls.master:223`, `:1120`, `:1126`; present in `fbsd/sys/amd64/conf/GENERIC:69`,
absent from `fbsd/sys/arm64/conf/std.arm64`). Build wrapper/config/image work is outside this
source-only estimate; it belongs with P1/M7a infrastructure.

**MEASURED/READ:** 48 direct `machine/` or `x86/` includes occur in 31 files. Of these,
25 files include only `machine/atomic.h`; keep that MI API. The other six are sysvec (4),
signal (9), bind (3), priv (1), suspend (1), opgpu (5), as enumerated above. opgpu's bus,
resource, cpu and cpufunc headers have ARM counterparts; `cpu_spinwait()` stays. No inline
asm, `rdmsr/wrmsr`, segment-load instruction or handwritten x86 fence was found in scope.
The resolver/thunk byte arrays in `sce/sce_dynlib_plt.c:108` are **guest x86 code**, not ARM
kernel inline assembly; preserve and translate them. `EM_X86_64` and `R_X86_64_*` are guest
data semantics and must not become ARM ELF machine/relocation numbers.

### 2.3 Compiles but would be wrong under S32

Evidence is **READ**; the required adaptations are **ASSUMED** until the XI conformance tests.

| Site | Required distinction |
|---|---|
| `sce/sce_thread.c:187`, `:194`, `:196` | `cpu_set_upcall` would start at a guest x86 PC; `cpu_set_user_tls` would replace the translator's `TPIDR_EL0` (`fbsd/sys/arm64/arm64/vm_machdep.c:209`, `:231`). Use THR_PREPARE/host pthread/ADOPT and seed guest entry, argument, stack and FS base in XI. Preserve child/parent TID copyout/error order |
| `orbis/orbis_sysvec.c:117` | Native ARM ERESTART rewinds ELR by four bytes (`fbsd/sys/arm64/arm64/vm_machdep.c:158`). Guest restart rewinds guest RIP over the two-byte x86 syscall and preserves guest RAX; CF/RAX/RDX/RCX/R11 effects belong in XI, not ARM return registers |
| `orbis/orbis_sysvec.c:150`, `:304`; `sce/imgact_sce.c:79`, `:217` | Exec must enter the translator with a host stack/auxv, preserve guest `EM_X86_64`, guest stack/auxv and an x86 guest shared-page trampoline inside W. Native ARM shared page/stack addresses are in the 48-bit host range. Disable translated core dumps with a diagnostic until x86 XI notes are implemented; native ARM notes under an x86 header are invalid |
| `sce/sce_image.c:305`; `sce/sce_dynlib.c:539`, `:824`, `:890`, `:1068`, `:1394`; `sce/sce_dynlib_plt.c:93`; `sce/sce_dynlib_bind.c:86` | `VM_MAXUSER_ADDRESS` is the host limit, not W on ARM. Bound Sony image/relocation addresses to `[0, 2^47)`, with overflow-safe additions. The translated host may use `[2^47, 2^48)` |
| `sce/sce_mincore.c:44`; `sce/sce_dmem.c:1275`; `sce/sce_vm.c:348`; `sce/sce_vm_query.c:100`; `sce/sce_sysctl.c:732` | Cap placement, queries, residency and Sony-visible vmmap at W; exclude translator mappings. Direct-memory placement cannot follow the translator's heap/RLIMIT_DATA. Preserve existing guest stack top, 16 KiB granularity and 477 semantics |
| `sce/sce_dmem.c:1192`; `opgpu/opgpu.c:781` | WC compiles on ARM but aliases WRITE_THROUGH (`fbsd/sys/arm64/include/vm.h:45`). S32 proposes WB for dmem; Sony query `mtype` remains the Sony value (`sce/sce_vm_query.c:123`). BAR mapping needs a separate device/coherence decision, not a blind WB substitution for MMIO |
| `orbis/dev/dce/dce_exec.c:72`, `:375`, `:403`; `sce/sce_sysctl.c:571` | `cpu_ticks()` compiles but is not automatically the virtual x86 TSC. DCE timestamps, translated RDTSC/RDTSCP and Sony `machdep.tsc_freq` must share one domain. Native OID passthrough at the end of the sysctl adapter is insufficient on ARM (`sce/sce_sysctl.c:779`) |
| `sce/sce_fork.c:212`; `orbis/syscalls.master:297` | Kernel metadata copying remains MI. Copying fork, RFMEM and vfork still need XI prepare/adoption/child-state handling; compiling these files proves nothing about translator locks or the no-allocation RFMEM child |

## 3. Plain-char signedness

**MEASURED:** Homebrew clang 23.1.2, `-target aarch64-unknown-freebsd`, defines
`__CHAR_UNSIGNED__=1`; the x86_64 FreeBSD target does not. Both report 8-byte long and pointer.
This confirms the compiler default used for this audit, not the eventual pinned build compiler.

**READ:** reviewed plain-char declarations and uses in all three trees, including generated
syscall arguments/tracing, byte loads, comparisons, shifts, string indexing and sentinels.
There are **zero identified sites** where a plain char is compared against a negative value
or must sign-extend as a signed byte. Consequently there is no justified global
`-fsigned-char` workaround and no identified signed-byte fix to apply in this snapshot.

The potentially misleading cases are recorded so future edits do not introduce one:

| Site | Current type/use and disposition (READ; policy ASSUMED) |
|---|---|
| `sce/sce_cpuset.c:60`, `:63`, `:71` | `extra` is a char pointer for byte arithmetic; **int** `byte = fubyte(...)` is compared to -1. Keep int; narrowing before the test loses EFAULT on unsigned-char targets |
| `sce/sce_mincore.c:32`, `:33`, `:69` | `vec` is the byte output address; **int** `value` retains the fubyte error sentinel. Bits accumulate in int. Keep this |
| `sce/sce_umtx.c:53` | `word` is `int32_t`, not char; `fueword32`'s **return status** is compared to -1. No signedness change |
| `sce/sce_dynlib_plt.c:40`, `:49`, `:63` | Instruction bytes are `unsigned char`; signed displacements are memcpy'd into `int32_t`, then explicitly widened to int64_t. Keep both distinctions |
| `sce/sce_dynlib.c:66`, `:69`, `:430`, `:439`, `:459`, `:709` | Escaping converts to unsigned char, SHA bytes are uint8_t, NID output is ASCII, strchr tests alphabet membership, EH-frame signed displacement is int32_t. No plain-char signed interpretation |
| `sce/sce_mount.c:414`; `sce/sce_sandbox.c:56` | Classification casts high-bit bytes to unsigned char; digit tests at `sce/sce_mount.c:452` compare ASCII ranges. Keep unsigned conversion for byte classification |
| `sce/sce_regmgr_store.h:16`, `:48`; `sce/sce_regmgr.c:268`; `sce/sce_net.c:128` | CRC, stored binary values and P2P seed buffers use unsigned char/uint8_t. Names and paths use char strings. No signed-byte conversion |
| `sce/sce_signal_context.h:89`; `orbis/orbis_signal.c:109`; `opgpu/opgpu.c:247`, `:375`; `sce/sce_dynlib_bind.c:54`; `sce/sce_ufs_mkfs.c:294` | Char pointers address opaque bytes or compute offsets; memcpy does the transfer. Their pointee signedness is immaterial |

**ASSUMED future rule:** a signed wire byte uses `int8_t` with an explicit sign-extending
conversion; opaque bytes use uint8_t/unsigned char; fubyte stays int until its sentinel has
been tested. Test 0x00/0x7f/0x80/0xff and an inaccessible pointer where such a conversion is
introduced. No new signed-byte fixture is warranted for a zero-defect research-only change.

## 4. Kernel memory ordering

### 4.1 Findings and repairs

The following are **READ** access patterns; their failure modes and fixes are **ASSUMED**.
An unlocked C access race is relevant on amd64 too. x86 TSO neither makes a read-modify-write
atomic nor prevents the compiler from moving ordinary accesses. EnTSO must not conceal these
issues in M7a; `AcqRel` applies to translated guest code, not to native kernel C.

| ID | Site and dependency | Repair / verification obligation |
|---|---|---|
| O01 | `sce/sce_dynlib.c:241` reads `p_emuldata` without PROC_LOCK and returns initialized state; the lazy publisher stores it under PROC_LOCK at `:250`. The fast reader has no acquire edge to that unlock | Prefer using PROC_LOCK for the initial read too, with a locked helper for callers already holding it, and preserve the current-thread/exec lifetime rule. `sce_proc_hold` at `:340` is the existing locked/refcounted remote-reader pattern. A lock-free alternative needs **both** release publication and acquire reads on every competing access plus a lifetime argument; an acquire fence after a plain pointer read is not a complete repair |
| O02 | `orbis/orbis_sysvec.c:71`, `:82`: shared `last`/`curpps` in nosys are unprotected compound rate-limit state | Serialize ppsratecheck under a small mutex, then log outside it. A barrier or atomic increment alone does not protect the timeval/counter pair |
| O03 | `sce/sce_mdbg.c:47`, `:52`: same pattern in `sce_unsupported` | Same repair. Use the already locked refusal logger at `sce/sce_dynlib.c:92`/`:104` as precedent |
| O04 | `sce/imgact_sce.c:178`, `:190`: out-of-jail refusal explicitly accepts an approximate unlocked ppsratecheck | Make the rate-limit record synchronized for ARM; retain the refusal result and budget. Treat this as diagnostic correctness, not a process-authority flaw |
| O05 | `opgpu/opgpu.c:898`: direct RW sysctl of `wait_poll`; read inside request loops at `:505`, `:534` has no matching writer lock | A SYSCTL_PROC snapshots/updates under `sc->mtx`, or consistently use atomic load/store of the scalar. Relaxed atomicity is enough for an advisory mode if no other data is published by it; use acq/rel if it publishes configuration. Preserve the re-arm-before-sleep logic |
| O06 | `opgpu/opgpu.c:635`, `:643`: timeout reader is outside `sc->run`, writer inside it; direct counter/string sysctls at `:910`–`:929` do not share writer locks | Snapshot timeout under sx before sysctl_handle_int and update under sx after validation. Snapshot counters under mtx or use atomic operations consistently; snapshot result strings under sx/mutex, release the lock, then copy to userspace. Never hold a sleep mutex across SYSCTL_OUT |
| O07 | `opgpu/opgpu.c:689`–`:709`: benchmark writes shared BAR/RAM and reads `sc->seq` **before** taking `run`, then formats the result after releasing it. Concurrent shm_bench requests can write the same range | Own `run` for the complete benchmark/fill/result lifetime, use a stable seq snapshot under mtx, and expose result snapshots through the O06 handler. `volatile uint64_t` prevents some compiler elision; it supplies neither mutual exclusion nor a publish barrier. This overlap is not repaired by EnTSO |
| O08 | `opgpu/opgpu.c:401`, `:414`, `:426`, `:298`; `orbis/dev/gc/gc_exec.c:118`: shared DMA data must precede enqueue and completed device writes must precede event delivery/user observation | Preserve existing virtqueue release/acquire barriers (below). No missing ordinary-RAM descriptor barrier was identified. WB CPU↔vhost memory must be coherent on the ARM virt device; otherwise use the busdma sync/cache maintenance required by that mapping. `atomic_thread_fence_rel/acq` orders coherent CPU memory; it cannot make an incoherent DMA mapping coherent |
| O09 | `sce/sce_dynlib_bind.c:205`: aligned slot publication already uses `atomic_cmpset_rel_64`; unaligned slots use two byte copies at `:43` | Keep aligned release CAS; translated userspace needs the matching guest load ordering. For unaligned slots preserve/document caller synchronization with load/unload. A barrier around memcpy does not make an eight-byte unaligned publication atomic. Translator invalidation/code publication is a separate XI obligation |
| O10 | `sce/sce_dmem.c:1192`, `opgpu/opgpu.c:781`: WC/WT mappings and host shared pages | Dmem WB proposal and unchanged Sony-visible mtype require M8a tests with EnTSO off. For a true device BAR use bus-space access/barrier rules; for shared RAM establish compatible normal-memory attributes/cache coherence before treating it as a uint64_t array. Do not equate an atomic(9) fence with an MMIO barrier |

### 4.2 Existing synchronization that must survive the port

**MEASURED:** call-site census: 55 acquire/release operations (19 load-acq, 17 subtract-rel,
16 add-acq, 2 store-rel, 1 cmpset-rel-64), 19 unordered atomic RMWs and 2 acquire fences.
No release-fence call appears in these trees. This is not evidence of missing publication:
locks and virtqueue operations supply barriers in many paths.

**READ:** the 19 unordered RMWs comprise 13 log-once testandset operations, two add and one
subtract on `held_exports`, two cmpsets (AV one-shot failure selector and sysctl log budget)
and one fetchadd (AV log count). These counters/bitmaps do not themselves publish an associated
object. They need indivisibility; blindly making every RMW acquire/release would add no missing
object-lifetime protocol (`sce/sce_av.c:331`, `:497`; `sce/sce_sysctl.c:453`;
`orbis/dev/gc/gc_exec.c:54`, `:219`, `:327`, `:390`). If a counter becomes the last-reference
destruction trigger, use `refcount(9)` and its lifetime rules instead.

| Pattern (READ) | Why no new barrier defect was identified |
|---|---|
| opgpu `dead`, `detaching`, `completed`, `active`, slot busy flags, seq/epoch | Request/reap/reset/detach use `sc->mtx`; interrupt takes it too (`opgpu/opgpu.c:180`, `:385`, `:604`, `:960`). `msleep` releases/reacquires it. Keep these ordinary fields under the lock; `wakeup` alone is not synchronization |
| GPU `gpu_busy`, `gpu_changing`, `gpu_failed`, export lists | aspace sx plus graphics sx/reservation discipline (`orbis/dev/gc/gc_exec.c:461`, `:496`, `:511`). `quarantined` already uses release store/acquire load. `next_context` (`:352`) and submit counter (`:694`) rely on graphics serialization, not lock-free increments (`orbis/dev/gc/graphics.c:164`) |
| DCE timer/completion state and tokens | display_mtx protects timer/active/status (`orbis/dev/dce/dce_exec.c:68`, `:365`, `:519`). Graphics sx serializes ioctl/token lifetime (`:495`); callbacks currently run synchronously from opgpu_reap (`opgpu/opgpu.c:303`). Preserve this before changing callbacks to run on another thread: `p->sent/done`, `port->pending`, registration and retirement accesses would then need a common mutex, not isolated barriers |
| 632/633/634 request state | PROC_LOCK protects suspended/ready/in_syscall/parked/context; refs use refcount (`sce/sce_thread_suspend.c:27`, `:85`, `:143`, `:268`). XI must publish exact state before setting ready, but the existing kernel snapshots are not unlocked flags |
| IPMI/evf/sema publication and waits | Owners acquired/published under sp sx; domains under prison/domain mutexes, refs acquired while locked (`sce/sce_ipmi.c:253`, `:287`; `sce/sce_evf.c:204`; `sce/sce_sema.c:154`). Keep predicate locks around cv/msleep; do not replace them with volatile |
| timezone pointer, thread OSD, metadbg shutdown, HID history, scanin registration | Existing lock owners: `sce/sce_clock.c:140`, `:193`; `sce/sce_thread.c:40`, `:141`; `sce/sce_metadbg.c:72`, `:138`; `sce/sce_hid.c:78`, `:654`; `sce/sce_scanin.c:62`, `:75`. Immutable snapshots are filled before locked publication |
| HMD mapped status | Initialized under VM object lock before device publication and then immutable (`sce/sce_hmd.c:211`, `:227`, `:234`). No live sequence/data publication protocol exists here. The word offsets are four-byte aligned |
| module/device refs and sysvec lifetime | Acquire/release refs are already used, e.g. `sce/sce_npdrm.c:44`–`:62`; busy checks and process enumeration gate unload (`sce/imgact_sce.c:438`). Static init/uninit pointers are not hot-path lock-free queues. Barriers cannot replace the unload/drain protocol |

**READ:** upstream virtqueue writes descriptors before `wmb()` and avail idx
(`fbsd/sys/dev/virtio/virtqueue.c:688`), puts `mb()` before notify (`:438`), and uses `rmb()`
after observing used idx (`:584`). In our backend, response bytes precede a release fence
and `q.push` (`graphics/runtime/src/vhost.rs:795`); used idx has its own release publication
(`graphics/transport/vhost/src/virtq.rs:182`). Scalar guest labels are aligned, Release atomic
stores (`graphics/transport/vhost/src/mem.rs:151`, `:172`). These are the chain to preserve,
with the existing receive acquire fences. This static inspection establishes ordering intent,
not HVF cache/DMA coherence or correctness of every host GPU completion path.

**ASSUMED XI v2 obligation:** no XI ring/block is implemented in this snapshot. Before sharing
one, specify field ownership and aligned atomic widths. A producer fills payload then uses
`atomic_store_rel_*` on sequence/head; the consumer uses `atomic_load_acq_*` before payload.
Serialize multiple kernel producers with an existing lock; do not invent an SPSC ring where
dmem invalidations can have multiple producers. Return ownership with the corresponding
release/acquire tail. An exit/pending flag uses release store/acquire read when it announces
payload. Register snapshots also need an immutability/handshake rule: a single ready bit does
not make concurrent multiword rewrites safe. For full store→load ordering use
`atomic_thread_fence_seq_cst()`, not acq_rel. These API semantics are READ in
`fbsd/share/man/man9/atomic.9:189`, `:209`, `:299`; exact XI layout/operations remain deferred.

## 5. Misaligned access

### 5.1 User words and copy paths

**MEASURED:** direct calls in scope: `casueword*` 0, `fueword32` 1
(`sce/sce_umtx.c:55`), `suword` 2 (`sce/sce_thread.c:188`, `:190`), `copyin` 53 in 29 files.
Counts exclude functions whose names merely contain copyin. Per-file counts are in section 6.

**READ:** distinguish ordinary user loads from atomic updates. ARM `fueword32` uses `ldtr`
and `suword` uses `sttr`, not exclusive loads/stores
(`fbsd/sys/arm64/arm64/support.S:265`, `:321`). ARM `casueword32` uses `ldxr/stxr` or LSE CAS
(`:160`, `:180`); word-sized versions do likewise (`:200`, `:220`). Thus the old note's
combined “casueword/fueword fault when misaligned” hypothesis is too broad. **ASSUMED:**
ordinary accesses to normal memory can accept unaligned addresses, depending on configured
alignment checks; exclusives/atomics require natural alignment. Fault return/errno and absence
of torn observations must be measured on the intended ARM kernel, not inferred from x86.

| Site (READ) | Audit result and proposed action (ASSUMED) |
|---|---|
| `sce/sce_umtx.c:55`, `:87`, `:151`, `:175`, `:217`, `:242`, `:267` | Prefix reads reach owner/flags/waiter/clock fields at caller-provided addresses. Native `kern__umtx_op` subsequently rereads/updates owners, rwlock state, semaphore counts and waiter words (`fbsd/sys/kern/kern_umtx.c:1361`, `:1378`, `:3072`, `:3554`). Simple waits also use fueword/fueword32 (`:1279`). Neither this adapter nor `umtx_key_get` (`:850`) supplies a blanket alignment check |
| Same, and direct compat10 434/435 in `orbis/orbis_sysent.c:504` | Add an explicit reviewed policy per operation/word width: exercise object, associated mutex (`uaddr1`), native 32/64-bit wait address and cross-page cases. If native amd64 accepts an address ARM CAS cannot support, fail explicitly under an approved ABI deviation or design equivalent interoperation with translated userspace. Do **not** replace CAS with copyin/compare/copyout or a kernel-only mutex: guest atomics and other processes do not take that mutex |
| `sce/sce_thread.c:187` | child_tid/parent_tid are guest-supplied long pointers; ADOPT must preserve successful writes and failure order. If these are ordinary stores, copyout from an aligned local long can preserve byte-copy behaviour, but is not a replacement for any promised atomic store. Test each pointer independently and overlapping/cross-page pointers |
| `sce/sce_umtx.c:99`; `sce/sce_event.c:282`, `:313`, `:369`; `sce/sce_thread.c:216`, `:224`, `:289`; other copyins below | Arbitrary user alignment is not itself a copyin defect: bytes go into aligned kernel locals/allocations before field access. Keep copyin/copyout with EFAULT propagation. Do not turn user pointer casts into direct kernel dereferences. Fault-spanning copies need inaccessible-second-page fixtures and must not be advertised as atomic snapshots |
| `sce/sce_dynlib_bind.c:145`, `:193`, `:205`; `sce/sce_dynlib.c:1378`, `:1429` | JMP_SLOT is explicitly eight-byte aligned; only that path uses release CAS. Packed absolute relocations may cross pages; the separate two-page memcpy path pins both pages. Preserve it and its caller-synchronization limitation. proc_writemem writes bytes, not unaligned native atomic words |
| `sce/sce_dynlib_plt.c:47`, `:59`, `:71`, `:91`; `sce/sce_ipmi.c:611`; `sce/sce_av.c:143`; `sce/sce_vm_query.c:118` | Existing byte snapshots/memcpy decode packed scalar fields; keep them. They avoid treating an unaligned guest or wire address as a native scalar pointer |

### 5.2 Packed and kernel-local structures

**MEASURED/READ:** five `__packed` declarations in four files:

| Declaration | Alignment concern and disposition |
|---|---|
| `opgpu/opgpu.h:14` (16-byte header, ends at `:18`) | Keep wire packing. Header accesses through the packed type have declared alignment 1; no atomic field access is appropriate |
| `opgpu/opgpu.c:83` | 32-byte message contains uint64 payload/arg. `opgpu_req` starts with a four-byte cookie (`:95`), so do not assume its embedded packed message is naturally eight-byte aligned. Let the compiler honor packed accesses or memcpy to aligned locals; do not cast a member address to `uint64_t *`/atomic pointer |
| `orbis/dev/gc/gc_exec.c:414` | UNMAP body has uint64 fields after a four-byte ctx. Preserve exact offsets and byte serialization |
| `orbis/dev/gc/gc_exec.c:518` | MAP frame is 52 bytes: first uint64 at offset 20, subsequent frames have stride 52. Packed type/member accesses or memcpy are required; allocating the array aligned does not align every scalar |
| `orbis/dev/dce/dce_exec.c:324` | REGISTER body has uint64 VA at offset 12. Attribute extraction already uses memcpy at `:336`; retain wire packing, no atomic member pointers |

**READ:** casts in ioctl handlers refer to the kernel's copied ioctl buffer, not the original
user address, e.g. `orbis/dev/gc/gbase.c:36`, `orbis/dev/dce/dce.c:179`,
`sce/sce_dmem.c:990`. They still need the native ioctl buffer alignment guarantee at build/runtime
validation. Local UFS stores are at aligned offsets in allocated blocks
(`sce/sce_ufs_mkfs.c:173`, `:299`); HMD stores use a page alias plus 4-byte-aligned offsets
(`sce/sce_hmd.c:222`). No misalignment defect was identified at those sites. None of the
packed declarations contains the atomic state fields used by atomic(9).

**ASSUMED M7a/M8a fixture matrix:** user offsets 0…7, 4/8-byte words, addresses at the last
1…7 bytes of a mapped page, protected/unmapped following page, shared mappings across processes,
aligned and unaligned relocation targets, with EnTSO off. Compare native amd64 acceptance,
errno, output side effects and wakeups against translated ARM. Successful copyin of an object
must not be mistaken for support for a later misaligned CAS on its owner.

## 6. Per-file counts and M7a build-half size

### 6.1 Repair-group count and estimate

Counts of existing repair groups are **READ**, tied to C/O IDs above; line-change/day budgets
are **ASSUMED**. A count is not the number of replacements, compiler errors or changed lines.
“Now” means work independent of XI v2's final offsets/opcodes: MD isolation, MI policies,
ordering fixes, safe failure of the unavailable translated backend, and cross-build checks.
An unavailable backend must refuse exec explicitly; build scaffolding must not fabricate
guest context or claim runtime support. Some interface seams can be prepared now but cannot
be wired/tested until the amd64 XI implementation lands.

| Existing file | C groups | O groups | Work possible before XI v2; estimated changed/added C lines |
|---|---:|---|---|
| `orbis/orbis_sysvec.c` | 5 | O02 | Isolate native hooks/includes, fixed guest page-size policy, rate-limit lock, ARM sysvec preparation; 80–150. Tagged dispatch/retval/upcall/exec wiring deferred |
| `orbis/orbis_signal.c` | 4 | — | Isolate native AMD context/frame/FP code and retain Sony ABI checks; 30–60. XI frame read/write and guest security validation deferred |
| `sce/sce_signal_context.h` | 1 | — | Separate fixed Sony layout from native adapter; 10–25. XI adapter deferred |
| `sce/sce_thread_suspend.c` | 1 | — | Separate context source from the locked suspend state machine; 20–45. XI/PARK scheduling deferred |
| `sce/sce_priv.c` | 1 | — | Isolate native sysarch and preserve guest selector definitions; 10–25. Guest FSBASE storage/validation wiring deferred |
| `sce/sce_dynlib_bind.c` | 2 | O09 | Separate guest RIP/trap policy and preserve aligned/unaligned publication rules; 15–35. XI lookup/signal route deferred |
| `sce/sce_vm.c` | 1 | — | Replace host-specific alignment macros with explicit guest policy; 5–15 |
| `opgpu/opgpu.c` | 1 | O05–O08, O10 | Host clock conversion, synchronized settings/results/bench; 100–180. Coherence validation and BAR policy remain M8a |
| `sce/sce_dynlib.c` | 0 | O01 | Lock initial state read with correct handling of already-locked callers; 15–35 |
| `sce/sce_mdbg.c` | 0 | O03 | Protect rate-limit pair; 10–20 |
| `sce/imgact_sce.c` | 0 | O04 | Protect rate-limit pair; 10–20. Loader mapping/auxv/core-note changes deferred |
| `modules/orbis/Makefile` | 0 | — | Select MD source/guard boundary, include new ARM source when available; 5–15 |
| `modules/opgpu/Makefile`, `modules/systrace_orbis/Makefile`, `modules/Makefile.inc` | 0 | — | Verification; 0 expected source edits absent build findings |
| New ARM/MI adapter source under existing personality module, if needed | — | — | Explicit sysvec fields and buildable unavailable-backend boundary, not a new protocol; 100–200 |
| **Total** | **16** | **O01–O10 accounted for** | **410–825 C/make lines**, excluding tests and deferred XI integration |

**ASSUMED:** budget 200–400 additional fixture/harness lines for clocks, race regressions,
cross-target layout checks and misalignment cases, giving about **610–1,225 lines** including
tests. Expect 12 existing files changed (11 C/H plus Orbis Makefile), optionally one new MD
source; no reason to change the other three make files from this inspection. A different MD
split redistributes these lines; it does not remove the guest-state work.

**ASSUMED effort:** 1 day MD/header/sysvec separation; 0.5 day clock/alignment/guest constants;
1–1.5 days ordering/settings fixes and focused tests; 1–2 days cross-build iteration/layout
checks/misalignment fixtures; 0.5–1 day review and native regressions: **4–6 person-days**.
This assumes P1 supplies the cross toolchain/sysroot and an ARM kernel configuration. It excludes
world/image/QEMU work, XI design, functional signal/thread/fork integration, original Sony runs,
M7a's HVF fixture equivalence and M8a. A build-half result cannot close M7a.

The W-cap changes in `sce_image.c`, `sce_dynlib.c`, `sce_dynlib_plt.c`, `sce_mincore.c`,
`sce_dmem.c`, `sce_vm_query.c`, the sysctl filters and DCE virtual TSC can be prepared against
ADR-018's semantic constants now. They are **additional S32 integration**, excluded from the
small build-half budget above; address-space enforcement and a coherent virtual-time definition
need joint tests with XI. `sce_thread.c`, `sce_fork.c`, `syscalls.master` signal adapters and
loader core/auxv work are likewise not counted as “a few compile fixes.”

### 6.2 Per-file copy/packing census

**MEASURED:** exact direct `copyin(` call counts; all 29 nonzero files are listed. This is a
review-surface count, not 53 findings or 53 required edits. All other C/H files have zero direct
copyin calls. Packed counts refer to declarations, not attributes of transitive native types.

| File | copyin calls | Other alignment-sensitive sites |
|---|---:|---|
| `orbis/orbis_sysvec.c` | 1 | auxv local |
| `orbis/orbis_signal.c` | 1 | Sony context local |
| `orbis/orbis_misc.c` | 1 | length local |
| `orbis/dev/gc/gc.c` | 1 | descriptor snapshot allocation |
| `sce/sce_av.c` | 1 | scalar memcpy decoders |
| `sce/sce_budget.c` | 2 | count/entry allocation |
| `sce/sce_clock.c` | 1 | timezone allocation |
| `sce/sce_cpuset.c` | 1 | fubyte returns int |
| `sce/sce_dmem.c` | 1 | nested ioctl arg snapshot |
| `sce/sce_dmem_batch.c` | 1 | per-entry snapshot |
| `sce/sce_dynlib_bind.c` | 1 | aligned CAS; unaligned two-page copies |
| `sce/sce_dynlib_plt.c` | 4 | unsigned instruction bytes/int32 displacement |
| `sce/sce_dynlib_sys.c` | 3 | info size locals |
| `sce/sce_event.c` | 3 | bintime/kevent/timespec locals |
| `sce/sce_evf.c` | 1 | timeout local |
| `sce/sce_file.c` | 1 | nested ioctl arg snapshot |
| `sce/sce_hid.c` | 1 | focus-request snapshot |
| `sce/sce_ipmi.c` | 1 | generic byte-copy helper; many indirect callers |
| `sce/sce_lvd.c` | 2 | descriptor/nested ioctl snapshot |
| `sce/sce_mount.c` | 2 | string/iovec allocation |
| `sce/sce_net.c` | 1 | seed byte array |
| `sce/sce_netif.c` | 4 | kernel block/word/byte snapshots |
| `sce/sce_regmgr.c` | 4 | bytes/policy/status snapshots |
| `sce/sce_sema.c` | 1 | timeout local |
| `sce/sce_socket.c` | 1 | option scalar local |
| `sce/sce_start.c` | 1 | info-size local |
| `sce/sce_sysctl.c` | 6 | sizes/OIDs/appinfo/name snapshots |
| `sce/sce_thread.c` | 4 | two suword calls; thr_param/rtprio locals |
| `sce/sce_umtx.c` | 1 | one fueword32 helper; indirect native CAS |
| **Total** | **53** | **No direct casueword calls** |

The five packed declarations are in `orbis/dev/dce/dce_exec.c` (1),
`orbis/dev/gc/gc_exec.c` (2), `opgpu/opgpu.c` (1), `opgpu/opgpu.h` (1); those four files have
zero direct copyin calls. The audit does not confuse copied wire buffers with live user pointers.

## 7. Validation, limits and supervisor follow-up

**MEASURED checks performed here:**

1. Repository/source census using Python pathlib/re and `rg` over all 141 C/H files and four
   module make files. The counts above refer to the recorded snapshot. A syntactic occurrence
   count includes comments unless explicitly described as a call count; findings were read in
   their surrounding lock/lifetime context.
2. Two clang target-macro checks: aarch64 FreeBSD unsigned char, x86_64 FreeBSD signed char;
   both LP64. **2/2 pass**.
3. Two freestanding syntax checks, including both `sce_signal_context.h` and
   `sce_thread_context.h`, with `_KERNEL` unset, for aarch64 and x86_64 FreeBSD. The fixed Sony
   structures' static assertions pass. **2/2 pass**. This deliberately does not enable the
   native mcontext adapter and proves no kernel/header/sysvec compatibility.
4. Document consistency: **1/1 pass**, checking 140 explicit file:line anchors for existence
   and bounds, 16 blocker rows, 29 copyin rows summing to 53, and trailing whitespace.
   `git diff --no-index --check /dev/null docs/research/s32-arm64-audits.md` emitted no
   whitespace diagnostics (exit 1, the no-index added-file difference status).

Exact compiler commands (run from the repository root):

```sh
clang -target aarch64-unknown-freebsd -dM -E -x c /dev/null
clang -target x86_64-unknown-freebsd -dM -E -x c /dev/null
clang -target aarch64-unknown-freebsd -ffreestanding -fsyntax-only -x c -Ikernel/sys -include compat/sce/sce_signal_context.h -include compat/sce/sce_thread_context.h /dev/null
clang -target x86_64-unknown-freebsd -ffreestanding -fsyntax-only -x c -Ikernel/sys -include compat/sce/sce_signal_context.h -include compat/sce/sce_thread_context.h /dev/null
```

No kernel build, VM, QEMU, `tools/check.sh`, console/network probe or GPU execution was used.
The compiler here is not the pinned kernel toolchain. A clean cross-build may find additional
transitive declarations/layout asserts; full signal, TLS, core, restart and ordering behaviour
is unverified. The physical coherence of ARM/HVF/vhost shared mappings and guest misaligned
atomic acceptance are OPEN, not portability facts established by this note.

**Supervisor commands, not run here:** after implementing the build-half changes and supplying
an ARM configuration at a supervisor-chosen directory, build directly through upstream make.py
so the current amd64-only wrapper cannot silently build the wrong architecture. The command
below assumes the already verified, correctly patched pinned FreeBSD tree, a Mac LLVM 21
toolchain and `$ARM64_KERNCONFDIR/OPENPROSPERO` with COMPAT_FREEBSD10. Set that directory first;
the `:?` check makes the prerequisite explicit. Use an isolated object directory, one heavy
build at a time (the first command prepares host/cross tools in that object tree):

```sh
env MAKEOBJDIRPREFIX=/private/tmp/s32-arm64-audit-obj python3 /Users/mikolajmikolajczyk/src/orbkit-dev/freebsd-src/tools/build/make.py --cross-toolchain=llvm@21 -j4 -DWITH_REPRODUCIBLE_BUILD TARGET=arm64 TARGET_ARCH=aarch64 kernel-toolchain
env MAKEOBJDIRPREFIX=/private/tmp/s32-arm64-audit-obj python3 /Users/mikolajmikolajczyk/src/orbkit-dev/freebsd-src/tools/build/make.py --cross-toolchain=llvm@21 -j4 -DWITH_REPRODUCIBLE_BUILD TARGET=arm64 TARGET_ARCH=aarch64 KERNCONF=OPENPROSPERO KERNCONFDIR="${ARM64_KERNCONFDIR:?set the reviewed ARM kernel configuration directory}" -DWITH_LOCAL_MODULES LOCAL_MODULES_DIR="$PWD/kernel/sys/modules" LOCAL_MODULES="orbis systrace_orbis opgpu" buildkernel
python3 tests/orbis/run.py --only umtx --only thr_prio --only thread_suspend --only signal_frame --only dynlib
```

The second command is today's **amd64 VM baseline**, not an arm64 runner or an authorization
for this worker to boot it. It normally exits 5 on a partial pass (`tests/orbis/run.py:2306`);
inspect individual results. M7a still needs its new ARM harness/configuration, the new
misalignment/race fixtures, native-versus-translated results, and an EnTSO-off SMP run. An exact
ARM VM launch command cannot be supplied truthfully from this snapshot: the existing runner
and build wrapper target amd64. M8a must then verify the TSO litmus set, FPCR/TBI, WB dmem,
label→data visibility, vhost region alignment and interrupt/DMA behaviour under HVF.

**Proposed amendment for the supervisor** to append to S32 section 5 (no architecture edits
made here):

> READ/MEASURED (2026-11-05, `docs/research/s32-arm64-audits.md`, source `ba22e135`): the
> focused audit groups compile/link blockers into 16 repairs across eight files. Plain-char
> signed-byte defects found: zero. ARM fueword uses ordinary user loads, whereas casueword
> uses aligned exclusive/LSE operations; misaligned syscall compatibility remains a fixture
> question. Existing locks/virtqueue barriers cover most kernel publication, but lazy
> p_emuldata access, three rate-limit records and opgpu sysctl/benchmark paths need attention.
> ASSUMED: XI-independent build preparation is 4–6 person-days, about 410–825 C/make lines
> plus 200–400 test lines, after P1. It does not include XI integration, an ARM fixture pass
> or M8a coherence verification. Guest x86 state comes from XI, never the ARM trapframe.

Open decisions: XI v2 snapshot/ring ownership and guest validation APIs; the native ARM sysvec
construction/export choice; misaligned native-amd64 ABI acceptance policy; coherent shared-RAM
versus device-BAR attributes; translated core-dump policy; and the exact ARM runner command.
Bead status/dependencies must be re-read by the supervisor because access was denied here.
