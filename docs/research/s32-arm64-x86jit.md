# S32: arm64 kernel, Sony userspace translated by x86jit

Spike S32, bead `op-xe1.26` (type `spike`, label `spike`, P3, open; parent `op-xe1` T5;
`discovered-from: op-xe1.18`). `op-xe1.18` (owner, 2026-10-28, deferred) is where the idea started.
It holds the owner's measurements, the trigger and the rule "needs an ADR before any work" (READ
`bd show op-xe1.18`, `bd show op-xe1.26`). Bead and risk-map steps remain for the supervisor,
outside this round's write access:

- close `op-xe1.18` as superseded by `op-xe1.26`, so one idea has one bead (its notes stay
  readable);
- replace `op-xe1.26`'s description with this revision's text (QUESTION to FEEDS, including the plan
  B beads of section 6), and add the risk-map row to `15-risks.md` while the spike is open.

2026-11-04, revision 5: after review rounds 1–4, the owner decisions of 2026-11-04 and the
supervisor decisions on round 4 (dispositions in the appendix). Branch `spike/s32-arm64-x86jit` from
`8ddab5b6`. Desk study plus static measurements. Nothing was run in a VM, in QEMU or on a console.
No kernel was built and nothing was committed. No Sony kernel was read; no title code was read or
scanned.

Inputs:

- OpenProspero `main` `8ddab5b6`;
- the owner decisions of 2026-11-04 (private store, `s32-owner-decisions.md`): the AOT hybrid
  (section 3.17) and the code ownership and repository structure (section 3.16);
- x86jit `main` `96fd5c6` (`~/src/unemu-org/x86jit`, read-only), including its AOT execution plan
  `backlog/docs/design/aot-plan.md` (doc-17, not started). The worktree `x86jit-orbis-gaps` (branch
  `spike/orbis-sony-gaps`, never pushed) is at the same commit, with no extra commit and a clean
  status (MEASURED: `git log main..HEAD`, `git status --porcelain`);
- unemups4 `6774735` (`~/src/unemu-org/unemups4`) and unemulinux `fbf275e`
  (`~/src/unemu-org/unemulinux`), both the owner's x86jit embedders, read as **reference only**
  (ADR-008: not reviewed code, nothing copied). unemups4 pins x86jit `03b7326`, 75 commits behind
  `96fd5c6` (MEASURED, `git rev-list --count`);
- pinned FreeBSD stable/15 `03d26200a59` (`~/src/orbkit-dev/freebsd-src`, cited as `fbsd/`) and
  pinned QEMU v11.1.2 `4fc49f4` (`tools/pins:20-21`);
- the macOS SDK Hypervisor.framework headers; the Rust std sources of the installed stable
  toolchain (rustc 1.98.1);
- the host: Apple M5 Pro, macOS 27.0.1, timebase 24 MHz (MEASURED: `sw_vers`,
  `sysctl hw.tbfrequency`);
- the decrypted PS4 11.00 userspace modules in `~/ps4-abi-store/ps4/firmware/11.00`, scanned for
  instruction counts, and the store manifest `~/ps4-abi-store/MANIFEST.tsv` (columns `path`,
  `sha256`, `bytes`, `from`; READ header). No title code was read or scanned, and no Sony bytes
  appear in this note;
- the scan output, kept in the **private store** `/Volumes/Dane/orbkit-dev/private/s32-orbis-gaps/`
  (`summary.md`, `README-results.md`, `modules.csv`, `mnemonics.csv`, `unsupported_forms.csv`,
  `categories.csv`, `features.csv`). It holds Sony module addresses and disassembly and is never a
  repository file; "scan `X`" below means that file there;
- the scanner `orbis-gaps` itself, in the private store at `s32-orbis-gaps/tool-src/` (moved there
  by the supervisor on 2026-11-04; its `Cargo.toml` depends on `x86jit-core` of the
  `x86jit-orbis-gaps` worktree by absolute path, READ). The scanner never lives in a repository
  with a public remote;
- upstream FEX, box64, QEMU and Apple documentation, read by a sub-investigation (Sources).

Markers:

- **MEASURED**: counted here (scans, greps, line counts);
- **READ**: read in code or documents, with `file:line`;
- **OWNER**: an owner statement, decision or measurement, with its source;
- **ASSUMED**: a conclusion or design proposal that has not been tested;
- **PLAUSIBLE**: a failure mode argued from code, not reproduced;
- **OPEN**: unknown; the milestone that answers it is named.

## Summary

**What S32 asks.** Can the OpenProspero kernel run natively as arm64 under Hypervisor.framework (HVF)
on the Mac, with only Sony's x86-64 userspace translated by x86jit inside each Sony process (the
Rosetta 2 model), and does that beat today's full-system TCG per frame and per boot? Owner direction
(3.17): Sony system modules are translated ahead of time (AOT) once per firmware, titles at run time,
and the JIT is the fallback.

**The gain has an Amdahl bound, and nobody has measured it yet.** TCG and S32 both translate Sony
userspace. S32 only removes the emulation of the kernel and drivers and TCG's soft MMU and system
overhead. So G_x, the guest CPU time per frame under S32, is at least U × r, where:

- U is the Sony userspace share of today's guest frame;
- r is x86jit's cost per user instruction divided by TCG's.

Worked example: if U is 80 % of the frame and r = 1, then G_x ≥ 0.8 × G_tcg and the owner's "halve
guest time" fails, whatever the native kernel gains. M0.1 measures U on the frame's critical path
(the main and render threads between flips), not as CPU time summed over vCPUs. M0.3 measures r,
with a qemu-user run that separates TCG's soft-MMU and system cost from translator quality. Today's
x86jit lacks S32's correctness costs (trap sites, exact flags, exit checks, real fences), so the
decision uses a corrected ratio r_c, measured with x86jit variants (section 6).

**On the owner's numbers, TCG does not block the 30 fps aim today.** The guest costs about 22 ms
per UI frame under TCG and the opgpu host about 115 ms (OWNER, `op-xe1.18`, live S24 r27). The
30 fps budget is 33 ms. The guest-only case does not have to wait for the owner's host trigger
(opgpu host time under about 30 ms): `opgpu vhost --no-draw` exists (READ
`graphics/runtime/src/main.rs:162-165`), so M0.1 can measure the guest frame and boot without any
host GPU cost now.

**Nothing shows that x86jit beats TCG.** x86jit's README puts the JIT at "roughly an order of
magnitude slower than native for hot code (a tight scalar loop is ~20× native …), and worse for
startup-heavy or run-once code" (READ `x86jit/README.md:94-98`). Celeste gameplay in unemups4 ran at:

- 130–150 guest MIPS, about 30 host instructions per guest instruction;
- 19.8–22.7 ms of guest execution per frame;
- 34.6–39 fps.

That is OWNER-measured (READ `unemups4/backlog/tasks/task-227` lines 114-117, 161-165, 184-185,
208-210; the owner's "about 40 fps" in `op-xe1.18` agrees). It was a best case: a Zen 4 Linux host
(task-227:192), the `Fast` ordering tier, HLE libkernel, a constant `rdtsc` and no-op fences (next
paragraph). **A 2× gain over TCG is not supported a priori.**

**x86jit lifts `mfence`, `lfence` and `sfence` as no-ops (round 4; a plain bug).** The lift arm is
`Mfence | Lfence | Sfence => Ok(false)`, commented "single-threaded ordering is already TSO" (READ
`x86jit-core/src/lift/mod.rs:1146-1147`). x86jit's own spec says `mfence` becomes a full barrier
"in every tier including `Fast`" (READ `backlog/docs/design/spec.md:850`; `ir.rs:13-16` agrees).
x86-TSO still lets a store pass a later load, so code that relies on `mfence` (Mono's thread-state
handshakes and hazard pointers, ASSUMED) loses that ordering:

- in the interpreter, on every host;
- in the `Fast` and `AcqRel` tiers on arm64, with or without EnTSO;
- in every tier on x86 hosts, where all tiers emit the same code (READ `x86jit-core/src/vm.rs:227-228`).
  Celeste on Zen 4 ran with this defect.

On arm64, `FullTso` hides the bug in compiled code, because it puts a DMB after every guest store (READ
`x86jit-cranelift/src/codegen/mod.rs:2568-2570`; 3.13). MEASURED (scan `mnemonics.csv`,
`categories.csv`): `mfence` 1,552 in 55 modules; all fences 1,635 in 61 modules, all counted as
"lifted". The fix goes upstream before ADR-018 (3.16, G6).

**x86jit is proven on title-class code and unproven on the system stack.** It runs Celeste in
unemups4: Mono, FMOD, threads, and the title's packaged Sony `libc.prx` and `libSceFios2.prx` (OWNER
2026-11-04; the packaged modules load: READ `task-29` lines 55, 64, 77). unemups4 is an HLE emulator,
though:

- it replaces libkernel and the Gnm driver with Rust (ADR-008:9; READ
  `unemups4/backlog/docs/architecture.md:32-34`);
- it delivers no guest signals (`crates/libs/src/libkernel/mod.rs:707-717`);
- it treats every guest fault as fatal (`crates/cpu/src/exec.rs:597-612`);
- it maps one RWX arena where `mprotect` is a no-op (READ `crates/libs/src/libkernel/mman.rs:72`,
  `crates/cpu/src/guest_vm.rs:320-324`) and has no handler for Sony JIT memory (MEASURED: no
  `JitCreate`, `sceKernelJit` or `jitshm` in `crates/`).

So:

- **ISA gaps on title paths are lower risk.** The find-and-lift loop already works there (`fnstenv`
  and `vextractf128` were found by Celeste and lifted, `status.md:157-158`).
- **The main unknowns** are what no HLE emulator exercises:
  - the original libkernel and the system processes (SysCore, ShellCore, ShellUI, daemons);
  - exact guest state for signals and Mono's stop-the-world;
  - the kernel–translator interface;
  - enforced page protections and dual-mapped JIT memory;
  - memory ordering on an ARM host.

**Kernel side.** The Rosetta model keeps the Orbis personality in the kernel. A translator runtime
runs inside every Sony process, and its guest syscalls go straight to the Orbis table. The kernel
change is one versioned translator interface (XI, section 3.0) plus edits in about 20 existing
files (section 5), all in `sys/compat` and `sys/dev` (ASSUMED, not shown).

**AOT hybrid (OWNER, 3.17).** One translation image per firmware version, built locally from the
owner's own firmware, kept on a writable VM-local cache disk and never distributed, is mapped
read-only into every Sony process. Its effects:

- system processes pay no per-process compile cost;
- the code is shared across processes;
- fault metadata is computed offline;
- the SysCore `rfork(RFMEM)` child can run without allocating.

It needs three new things: position-independent translation, object emission and a persistent
cache key in x86jit, plus static code discovery beyond the unwind ranges, which cover only 48.74 %
of the executable bytes. AOT changes none of the semantic gaps. Its size is unbounded today: a
first estimate for all 543 modules is several GB (ASSUMED, 3.17), so AOT covers the system code
that M0.2 sees executing, not every module.

**Code ownership (OWNER, 3.16).** There is no hard fork:

- x86jit stays the general upstream engine; the general fixes S32 needs go upstream under x86jit's
  differential oracle;
- Orbis-specific code lives in a new private embedder crate `orbis-xlate` in orbkit-dev;
- x86jit gets a Forgejo mirror, an exact pin in `tools/pins`, and cargo features for use-case
  optimisations.

Nothing is created before the ADR. Until then, prototype x86jit changes stay on a local, never
pushed branch; plain bugs such as the fence lift may go upstream at any time (3.16).

**Bring-up order (round 3).** Every functional bring-up of Sony system code runs translated on the
**amd64** kernel first (M1t–M6t). There, the same image also runs natively as the oracle, the Legion
boots it under KVM in 94 s, and DTrace `pid` and the full gate are available. arm64 comes after, for
its deltas only (M7a–M9a). A performance checkpoint with a stop rule sits at M2t.

**x86jit ISA coverage** on Sony userspace (MEASURED, CFG-aware scan): 2,299 of 87,458,704
instructions are rejected. One rejected instruction fails its whole block, so the useful figure is
per module: 102 of 543 modules (18.8 %) contain at least one. They include the whole boot chain
except `SceSysCore.elf` and `libmonosgen-2.0.sprx` (section 4). Without CPUID-gated and debug-only
forms (G22) the figures are 2,234 instructions and 101 modules (MEASURED, scan `modules.csv`,
`unsupported_forms.csv`), so the headline is not inflated. "Lifted" does not mean correct: the
fences above lift and are wrong.

**Recommendation.** Run M0 now: the bead is open, M0 is measurement only and needs no trigger. The
cheap deciding steps (M0.1, M0.10, M0.2) run first; the toolchain milestone P1 follows only if they
do not stop the spike. Write ADR-018 as "proposed" only if M0 says go. It becomes "accepted" after
the spike prototype (M1t–M3t) and before any crate, repository or mirror exists.

## Contradictions with the architecture

These are direct contradictions; S32 cannot proceed past M0 without an ADR and amendments.

- **Chapter 13.** Goal: "One kernel build and one VM image" (`13-environments-build.md:5`). "What we
  do not do": "We do not keep a separate kernel for the Mac VM and the BC-250" (`:64`). An arm64
  build is a second kernel build and a second image for the Mac.
- **Chapter 02.** No separate kernel tree (`02-kernel.md:59`). The tree stays one, but the
  architecture becomes two.
- **ADR-010.**
  - Rule 5 is "one backend per layer: one renderer, one GPU runtime, one kernel configuration, one VM
    image" (READ `docs/architecture/README.md:26-27`). S32 breaks it twice: a second kernel
    configuration, and a **second execution backend for all Sony userspace** (native on amd64,
    translated on arm64). From then on, every kernel change that touches registers, signals,
    threads, suspend, fork, mmap/W or time needs an XI path and tests in both modes. MEASURED (git
    log at `8ddab5b6`): 108 of the 294 commits since the repository started on 2026-10-16 touched
    the 21 files of section 5, and 23 of the 57 commits in the last 7 days did.
  - The decision lists only `opsupervisor` and `opgpu` as own userspace parts (`ADR-010:7`). The
    translator is not a process: it is own code that runs inside **every** Sony process. The only
    precedent for own code inside a Sony process is the VM trophy library
    (`runtime/vmlib/libSceNpTrophy`, ADR-017, `README.md:73`). That is one library loaded by titles,
    not a runtime under every process.
  - The translation image is a new data format, and `orbis-xlate` a new component (3.16, 3.17).
- **Stable boundaries** (`15-risks.md:15-18`). Three boundaries are contracts from day one; XI would
  be a fourth.
- **ADR-003.**
  - Machine roles change: the Mac would move to arm64/HVF, while the Legion and the BC-250 stay
    amd64. The Mac's daily gate (amendment 2026-10-21, `ADR-003:20`) would then run on a different
    setup from the Mac's drawing runs.
  - Our QEMU build is "not a maintained fork: no change beyond this patch" (`ADR-003:13`), so an
    EnTSO patch (3.13) needs an amendment.
  - "No component may depend on QEMU" binds the TSO design.
- **ADR-012 and ADR-015.** The kernel opens two new files: the translator binary, which ships in the
  system image outside the jail tree, and the per-firmware translation image (3.2, 3.17). The image
  cannot sit beside the modules: firmware trees are UFS images that mini-syscore mounts read-only
  (READ `ADR-012:69-73`, amendment 2026-10-26). It goes on a separate writable VM-local cache
  disk, outside the firmware manifest. Its builder is a tool run at install, against ADR-012
  decision 1, "There is no separate import tool" (READ `ADR-012:19`); ADR-018 amends decision 1
  explicitly. The archive intake and manifest check it builds on do not exist yet (op-mol.1).
- **Chapter 06.** FPU state seeding, signal delivery and thread suspend change hands (sections 3.6,
  3.7, 3.12).
- **Chapter 10.** The DTrace `pid` provider does not exist on arm64 (section 3.15).
- **Chapter 12.** The gate gains a translated subset on amd64 and an arm64 stage for changes to XI
  or arm64 code (section 6).

Chapter 05 is no longer contradicted. Round 2 had forced the retail stack top; on arm64 the window W
is now the whole x86 lower half, so today's stack top stays (3.3).

The clean-room rules are not touched:

- the translator runs only Sony userspace, and nothing in this design needs the Sony kernel;
- for this note two libkernel functions were disassembled (userspace, allowed) to answer what the
  TSC loop reads (section 3.11);
- the AOT image is derived from Sony userspace and stays private and VM-local (3.17).

## 1. Question and why

Today every Sony process runs in an amd64 FreeBSD guest. On the Mac that guest is full-system QEMU
TCG with MTTCG (chapter 13; READ QEMU `accel/tcg/tcg-all.c:127-128` enables MTTCG by default for
x86 guests). The owner treats the Mac as the worst-case performance target and aims for about
30 fps there (`opgpu` on MoltenVK). TCG costs time in four places:

- it translates every guest instruction, including the kernel and drivers;
- every memory access goes through the soft MMU;
- on an arm64 host it adds barriers for x86 ordering (READ, QEMU `tcg/tcg-op-ldst.c:117-124`, via
  the sub-investigation at `f29ccc28`; to re-check at the pin `4fc49f4` in M0);
- it pays for system emulation such as exits and the APIC.

S32 removes the first item only for the kernel and drivers, and the second and fourth entirely. Sony
userspace is still translated, by x86jit instead of TCG; hence the Amdahl bound in the Summary and in
H1 (section 6).

**The measured split (OWNER, `op-xe1.18`).** At the setup page the guest costs about 22 ms per UI
frame under TCG and the opgpu host about 115 ms. So the host dominates today. If guest and host
work overlap (ASSUMED; the owner's "TCG caps the Mac at roughly 45 fps" implies it), TCG alone
limits the UI to about 45 fps. Two earlier baselines were not TCG measurements and are dropped: the
14 fps estimate (`s27-virtual-pad.md:28`) and the 2.1–5.8 fps fence-wait regression
(`t5-perf-wait.md:9-12`).

**Boot and the dev loop.** An S24 title run takes about 15 minutes under TCG on the Mac. That run
draws, and compiles shaders with no binary cache. Legion KVM reaches a logged-in home screen in 94 s
with opgpu no-draw (`13-environments-build.md:85-87`). The two are not comparable, so the boot
baseline for H1(c) is a Mac TCG **no-draw** boot, measured in M0.1. The trade-off at boot:

- HVF's likely largest gain is there: the kernel and the boot run natively;
- so is x86jit's largest cost: cold code in every Sony process, interpreted below the tier-up
  threshold and compiled above it.

The AOT hybrid (3.17) moves that cost offline for system modules. Boot time is therefore part of the
question (H1(c)).

**Question.** Is guest CPU time per frame, or boot time, the limit on the Mac once the host GPU cost
is out of the way? If it is, can an arm64 OpenProspero under HVF cut it enough, with only the Sony
x86-64 userspace translated by x86jit (as Rosetta 2, FEX-Emu and box64 do), system modules ahead of
time?

- **Gains (ASSUMED):** the kernel, drivers and page tables run natively; there is no soft MMU;
  hardware TSO is possible (3.13); the GPU path stays as it is.
- **Costs:**
  - a translator and its protocol, and a second kernel build and image;
  - a second execution backend to maintain (rule 5);
  - the x86jit gaps, and x86jit's throughput (about 20× native on hot code);
  - JIT compile cost for titles and for code that AOT misses (section 4, G10);
  - building and verifying an AOT image per firmware (G20, G21).

## 2. Architecture options

| | Option | Who implements the Orbis ABI | Verdict |
|---|---|---|---|
| A | **Translator runtime inside each Sony process**, mapped by `imgact_sce` (Rosetta model). A guest `syscall` becomes a tagged `svc` into the Orbis table | the kernel, as today | **recommended, after M0 and an ADR** |
| B | Translator started as an interpreter through `imgact_binmisc`, the way qemu-user, FEX and box64 start | the process runs under the native arm64 sysvec | rejected: it gives up `imgact_sce` (loader, dynlib, Sony auxv, `p_sysent` = Orbis), which is the ADR-004 conflict. It could still use the XI gate, but only through a "become Orbis" call that re-creates `imgact_sce` in userspace |
| C | A separate translator process per Sony process, reached through a gateway | kernel, plus a cross-process hop for every syscall and fault | rejected: no production translator does this; every fault and signal would cross processes |
| D | Translator in the kernel | kernel | rejected: x86jit is `std` Rust plus Cranelift JIT with `mmap`/`mprotect` (no `no_std`). The JIT, code cache and fault recovery would become kernel code |
| E | Status quo: full-system amd64 guest (TCG on the Mac, KVM on the Legion and BC-250) | kernel | stays the reference, the gate and the only path on x86 hosts |
| F | Translate on macOS itself (a Rosetta-like process on the host) | a userspace Orbis kernel | rejected: there is no FreeBSD kernel on that path, so the Orbis personality would have to be reimplemented in userspace (option B in its HLE form), which rule 2 rejects. macOS also reserves everything below 4 GiB while Sony executables load at 0x400000 (`09-graphics.md:43-46`), but that is secondary |

Why A:

- **Only where x86 registers are stored moves. Every Sony contract stays where it is now** (rule 2).
- **Every production translator runs in the guest process.** None runs in the kernel or in a
  separate process; out-of-process parts only do ahead-of-time caching (sub-investigation).
  Rosetta translates whole binaries ahead of time and keeps a JIT for what that misses; the owner's
  AOT hybrid (3.17) follows the same model, with the translation done once per firmware.
- **macOS loads Rosetta the same way.** The kernel maps Rosetta's `runtime` into the process and
  sets the PC to its entry (ProjectChampollion part 1, lines 414-419).
- **A adds one part and one protocol** (3.0). B, C and F reimplement an operating system.

**Scope: Apple Silicon under HVF only.** The BC-250 and the Legion are x86 and keep the amd64
kernel; an arm64 kernel would run there only under TCG. The owner's "bare-metal arm64" variant is
out of scope. FreeBSD stable/15 has only early Apple SoC drivers (READ `sys/arm64/apple/`:
`apple_aic.c`, `apple_pinctrl.c`, `apple_wdog.c`, an Exynos-style UART), and the GPU path runs on
macOS (MoltenVK) anyway. On other arm64 hardware there is no TSO mode, so only `AcqRel`/`FullTso`
would work there: the worst case, not a target.

**Why x86jit and not FEXCore.** FEX is the mature alternative (production use, LRCPC and hardware
TSO support, signal deferral; sub-investigation). x86jit is chosen here because:

- it is the owner's choice in `op-xe1.18`;
- its core is guest-agnostic with a return-based `Exit` API (READ `x86jit/README.md:17-20`), which
  is the shape XI needs, while FEX's frontend is a Linux-syscall emulator;
- it runs on x86-64 hosts too (README:17), which makes the M1t bring-up on the amd64 kernel possible,
  with native execution as the oracle;
- it is pure Rust with a differential oracle CI, and already runs a Sony title.

FEX was not evaluated in depth. If M0.3 shows that x86jit's throughput cannot meet H1(b), a FEXCore
port to FreeBSD is the next candidate and needs its own evaluation.

## 3. Interface between the translator and the Orbis personality

**Premise.** The translator runs inside the Sony process, and guest VA equals host VA (identity
mapping). The process's `p_sysent` is an Orbis sysvec (Orbis-arm64, or Orbis-amd64 in translated
mode for M1t). Guest pointers are host pointers, so `copyin`/`copyout`, relocations, PLT/GOT writes,
dmem, kevent/umtx words and the GPU `MAP` export work unchanged. unemups4 uses the same identity
model with x86jit (READ `unemups4/backlog/docs/architecture.md:32`). Translation is hybrid: system
modules come from a per-firmware AOT image, everything else from the JIT (3.17).

### 3.0 One versioned interface (XI)

ADR-010 rule 3 asks for one protocol per boundary. The kernel–translator boundary gets a single
interface, called XI here, with one version number. It has four parts (ASSUMED design):

| Part | What it is |
|---|---|
| **Gate** | A tag in the syscall-number register (`x8` on arm64, `rax` on amd64): GUEST → the Orbis table; CTL → XI control operations; none → the native table through an Orbis-specific native-table copy (3.3, 3.4) |
| **Control call** (CTL ops) | `REGISTER_PROCESS` (version; upcall entry; the reply carries the TSO state, the virtual-TSC definition and the ring address); `REGISTER_THREAD` (context block and host signal stack); `THR_PREPARE` and `ADOPT` (guest 455, 3.8); `FORK_PREPARE` (guest fork, rfork, vfork, 3.9); `PARK` (safepoint for 632); `SIG_DELIVER` (build the Sony frame, or apply the default action); `RAISE_TRAP` (signal, `si_code`, address, trap number for a trap the translator detected); `SIGRETURN` (417); `QUERY_PROT` (permissions of a code page); `REPORT` (lift failures, guest faults and trap deliveries, fired as SDT probes, 3.15) |
| **Shared layouts** | the process block (with the invalidation ring and the module feed: dynlib load and unload events with module identity, base and segments, 3.17), the per-thread context block, the upcall frame |
| **Kernel behaviour** | translated exec, mapping the translator and the translation image, two auxv vectors and the guest shared page (3.2); the window W (3.3); the runtime's native-table copy and the no-descriptor rule (3.4); one time domain (3.11); signal routing with shadow dispositions (3.6); thread teardown through `sv_ontdexit` (3.4) |

The guest can never produce a CTL tag: the translator builds the number register from the guest
`rax` and always adds GUEST.

**XI is an own protocol, not a Sony fact.** It does not go into `contracts/` (which records the
status of Sony facts, ADR-009, chapter 11; `tools/contracts` emits only C `_Static_assert` headers,
READ `tools/contracts/contracts.py:5-12`). Its precedent is the GPU device protocol: one
specification document (`graphics/protocol/SPEC.md`). The C header in the kernel tree is the single
source of the layouts; the Rust runtime mirrors it by hand and a runtime test compiles a C probe
against that header and compares every size and offset. No C-plus-Rust generator is built (it would
be a new moving part). XI is listed as a fourth stable boundary in `15-risks.md`.

**The translator never sees a Sony layout.** The kernel keeps building and parsing the measured Sony
signal frame and the 634 context (`sce_signal_context.h`, `sce_thread_context.h`, both hand-written
from measurements, READ `sce_signal_context.h:1-4`); it only reads the guest registers from the XI
context block instead of the amd64 trapframe (3.6, 3.7). The XI layouts are x86 architectural state
(GPRs, RFLAGS, the FXSAVE format and the YMM upper halves, SDM), not x86jit's `CpuState`, so no
x86jit internal becomes a contract either.

**The gate is architecture-neutral.** On amd64 the translator issues `syscall` with the tag in `rax`,
and `orbis_fetch_syscall_args` dispatches on it for translated processes. That is what makes M1t
possible.

### 3.1 Gate and syscall forwarding

1. A guest `syscall` makes x86jit return `Exit::Syscall`, with RIP past the instruction and RCX/R11
   latched (READ `x86jit-core/src/exit.rs:24,45`).
2. The translator writes the guest GPRs and the FP state to the context block (3.5).
3. It sets `x8` = GUEST | `rax` and `x0`–`x5` = `rdi, rsi, rdx, r10, r8, r9`, then executes
   `svc #0`. The call is issued from the dispatcher with no translator lock held.

Details:

- **The tag goes in `x8`.** An `svc` with a non-zero immediate raises SIGILL (READ
  `fbsd/sys/arm64/arm64/trap.c:200-206`).
- **The Orbis-arm64 fetch hook reimplements the arm64 fetch.** `cpu_fetch_syscall_args` indexes
  `p_sysent->sv_table` itself (READ `trap.c:135-169`), so the hook does the same lookup against the
  Orbis table, the CTL table or the native-table copy. No MD patch is needed; the linuxulator's
  arm64 sysvec is the in-tree precedent (`sys/arm64/linux/linux_sysvec.c:429-453`,
  sub-investigation).
- **Indirect syscalls 0 and 198.** amd64 fetches the last argument from the user stack. The
  translator loads it from the guest stack into `x6` before the `svc`.
- **The tag removes number collisions.** Native and Orbis numbers clash, for example `MAP_SYSTEM`
  0x2000 against `MAP_GUARD` (`05-memory.md:53-62`).
- **Return values.** For tagged calls the kernel computes every guest-visible register effect of the
  return path (RAX, RDX, CF, RCX, R11, and RIP on restart) to match amd64 exactly, and writes them to
  the context block. On amd64 the fast-syscall entry stores the caller's `r10` in the `tf_rcx` slot
  (READ `fbsd/sys/amd64/amd64/exception.S:546`), so these corners are not obvious; M1t compares them
  against the same image run natively.
- **Restart is a guest-level restart.** For tagged calls the Orbis-arm64 `sv_set_syscall_retval`
  never rewinds ELR (arm64 would rewind by 4, READ `vm_machdep.c:158-160`). ERESTART instead moves
  the guest RIP back over the 2-byte `syscall` and keeps the guest RAX, exactly as amd64 does at user
  level (READ `fbsd/sys/amd64/amd64/vm_machdep.c:576-580`). The dispatcher then re-executes the
  guest `syscall`. EINTR returns RAX = EINTR, CF = 1, RIP after the instruction. Section 3.6 covers
  the case where a signal handler runs in between.
- **Tracing.** `systrace_orbis` keeps working because the probes belong to Orbis table entries
  (ASSUMED; checked in M1t). ktrace/kdump would decode a mixed process with one ABI's names; accepted,
  DTrace is the project's tracer.
- **The gate catches the instruction, not a library.** Besides the three libkernel variants,
  `mini-syscore.elf`, `safemode.elf` and `SceSysAvControl.elf` contain `syscall` themselves: 1,529
  instances in 6 modules (MEASURED, scan `categories.csv`).

### 3.2 Exec, auxv and the guest shared page

**`imgact_sce` keeps everything it does today:** the `EM_X86_64` probe; mapping the executable, the
selected libkernel and the fixed 2 MiB stack; the Sony auxv (16 KiB `AT_PAGESZ`,
`orbis_copyout_auxargs`); setting `p_sysent`.

**It also has to:**

- map the translator image above the translator floor (3.3; image format in 3.16);
- map the per-firmware translation image (3.17) read-only and executable above the floor, shared
  between processes through the page cache;
- give it a host stack there;
- start the thread at the translator's entry. The Orbis-arm64 `sv_setregs` wraps the native arm64
  one and forces TBI off (`md_tcr`; arm64 `exec_setregs` enables TBI0 from `p_osrel`, READ
  `fbsd/sys/arm64/arm64/exec_machdep.c:443-447`). With TBI on, a junk top byte in a guest pointer
  would not fault.

**Two auxv vectors.**

- **Native** (on the host stack, for the translator's libc): its own `AT_PHDR`/`AT_PHENT`/`AT_PHNUM`/
  `AT_ENTRY`, `AT_PAGESZ` 4 KiB, `AT_HWCAP`/`AT_HWCAP2`, the native `AT_TIMEKEEP`, `AT_CANARY`,
  **no `ELF_BSDF_SIGFASTBLK` in `AT_BSDFLAGS`** (3.4), plus one new entry pointing at the guest start
  block. (The amd64 slice instead hands the start block over through `REGISTER_PROCESS` and has
  no `AT_TIMEKEEP`, `AT_CANARY` or `AT_HWCAP`; see the 2026-11-05 note at the end of 3.3.)
- **Guest** (on the guest stack inside W): exactly today's Sony auxv.
- **Guest start block:** guest RIP = the libkernel entry, guest RSP = `&argc`, and `rsi` as libkernel
  expects (`03-personality.md:107-110`; libkernel reads only `AT_ENTRY` from auxv).

**Guest shared page.** Today the Orbis sysvec inherits the native shared page: sigcode, vdso
timekeep and RNG (READ `orbis_sysvec.c:263-306`). Sony signal delivery returns through
`PROC_SIGCODE(p)` there (READ `orbis_signal.c:174`). On arm64 the native shared page sits at
2^48 − 4 KiB (READ `fbsd/sys/arm64/include/vmparam.h:280-287`): outside W, non-canonical for x86,
holding arm64 sigcode and an ARM generic-timer timekeep.

- The translator's libc keeps the native shared page.
- The guest gets its own page inside W, on its own 16 KiB page below the stack top as today. It holds
  the x86 sigcode as a byte template, the way `sce_dynlib_plt.c:103-185` holds the resolver stub.
- libkernel does not read `AT_TIMEKEEP` (`03-personality.md:107-108`), so no x86 timekeep is needed
  (3.11).

**It is not `imgact_binmisc`** (option B). The kernel opens both files itself, like libkernel, and
neither goes through the process's descriptor table (3.4).

**Where the two files live (ADR-012, ADR-015; round 3).** The proposal (ASSUMED, settled in M1t):

- **Translator binary.** It is our own code, so it ships in the system image, outside the Sony jail
  tree and outside the retail-named partitions that mini-syscore mounts (ADR-015). `imgact_sce`
  opens it by a fixed path in prison0's namespace, named by a loader tunable, so nothing new
  appears inside the jail.
- **Translation image (round 4).** It is derived from Sony modules, so it is never in the system
  image. It cannot live beside them either: the firmware trees are UFS images that mini-syscore
  mounts read-only, and their content is checked against the manifest (READ `ADR-012:21-23,69-73`).
  It lives on a separate writable VM-local cache disk, outside the manifest, one file per firmware
  version and host target. `imgact_sce` opens it from there by firmware version, through a fixed
  path in prison0's namespace like the translator. Deleting the disk only costs a rebuild.

### 3.3 Address space: the window W

**Split (round 3: on arm64, W is the whole x86 lower half).** arm64 user VA is `[0, 2^48)` (READ
`fbsd/sys/arm64/include/vmparam.h:280-287`).

- **arm64.** Sony mappings live in W = `[0, 2^47)`, which is exactly amd64's 48-bit user range. The
  translator's image, heap, code cache, translation image and host stacks live in `[2^47, 2^48)`.
  So every Sony-side limit keeps today's amd64 value; the Orbis-arm64 sysvec only replaces the
  native constant with the x86 one.
- **Stack top.** Today's stack top 0x7fffffffc000 stays on both architectures. It was kept on purpose
  (`m2-self-entry.md:290-295`), and nothing in S32 needs to move it.
- **amd64 (M1t–M6t).** There is no upper half there, so the translator lives in a hole inside the
  47-bit space that Orbis calls refuse (enforcement below). A wild guest pointer into that hole
  corrupts the translator instead of faulting. This is accepted for the oracle mode; arm64 is exact.

**x86jit's span cap (G15).** x86jit asserts a span of at most 16 TiB. The reason is its SMC store
watermark: it packs `(lo_page, len_pages)` into one `u64`, so that a torn read can never narrow the
range (READ `x86jit-core/src/memory.rs:325-337`). W = 2^47 = 128 TiB therefore needs an upstream
change: a seqlock'd two-word range, a 128-bit atomic load, or per-region watermarks. The two
code-page bitsets are committed lazily: 32 MiB of VA each per TiB (`:318-321`), so 4 GiB each at
128 TiB, all in the translator half.

The alternative keeps x86jit as it is and moves the Sony stack top to the retail 0x7eeffc000 on both
architectures, so that a W ≤ 16 TiB suffices. ADR-018 compares the two. The alternative would need
its own justification (retail fidelity) and would change `main` only after the ADR is accepted.
Round 2 had made it a precondition of M1t; that is dropped.

**Enforcement, Sony side.** These sites cap at 2^47 on arm64, the value they already use on amd64:

- the `VM_MAXUSER_ADDRESS`/`USRSTACK`/`SHAREDPAGE` uses: 14 lines in 5 files (MEASURED:
  `sce_dynlib.c` 7, `orbis_sysvec.c` 2, `sce_dynlib_plt.c` 2, `sce_image.c` 2, `sce_dynlib_bind.c`
  1);
- `sce_mincore.c:44` (`vm_map_max`);
- the 477, dmem, blockpool and stack placement;
- 572/674 `virtual_query`, 615 residency and `kern.proc.vmmap` for Sony callers, which also hide the
  translator's half.

**Enforcement, native side.** Hint-less native `mmap` is placed at `vm_daddr +
lim_max(RLIMIT_DATA)` (READ `fbsd/sys/vm/vm_mmap.c:357-362`), and arm64 `MAXDSIZ` is 1 GiB (READ
`vmparam.h:52-53`). Rust std, jemalloc and cranelift-jit all call `mmap` without hints, so the
translator's memory would land inside W. The native-table copy (3.4) therefore:

- places native `mmap` at or above the floor;
- refuses native `mmap` (including `MAP_FIXED`), `munmap`, `mprotect`, `madvise` and `minherit` on
  any range that touches W.

**Invariant:** only Orbis calls create, remove or re-protect mappings in W. Test: a Sony
`MAP_FIXED|MAP_EXCL` mapping never collides with translator memory, and a native call into W fails.

**x86jit side.** `HostRam.guest_base` gives identity mapping (READ `memory.rs:42-55`). x86jit can
read guest memory only through a registered region; these all need one:

- the interpreter's `Memory::read` (READ `memory.rs:1283-1292`);
- the lifter's `code_slice` (`:1300-1306`);
- the x87 helpers (READ `x86jit-core/src/x87.rs:38-44`).

The translator therefore registers **one region over all of W** before any vCPU runs (the unemups4
model, READ `unemups4/crates/cpu/src/guest_vm.rs:320-325`), and the kernel owns the real mappings.
Consequences:

- an access to unmapped or protected memory inside W is a **host SIGSEGV wherever it happens**: in
  JIT or AOT code, in the interpreter, in a Rust helper, or in the lifter's code fetch. Section 3.6
  and G1 define how each is recovered;
- x86jit's per-access bound check stays (READ `x86jit-cranelift/src/codegen/mod.rs:2424-2497`). It
  turns an access at or above W, including a non-canonical x86 pointer, into a precise exit instead
  of a hit in translator memory.

**The 16 KiB Sony page is unchanged.** arm64 `PAGE_SIZE` is 4 KiB (READ
`fbsd/sys/arm64/include/param.h:94`).

**Note 2026-11-05: the first translated process on amd64 (M1t slice, `op-xe1.26.4`; prototype code
on `spike/s32-arm64-x86jit`, never counted towards M1t's done-when).** A test-only exec knob
(`debug.sce_xlate.translator`, `debug.sce_xlate.match`) makes `imgact_sce` start one named
Sony-format image translated. The kernel maps a static translator (`runtime/orbis-xlate`, x86jit
`JitBackend` at 5c7f991) in the same process. The translator registers over XI v1 and runs the
image. Every guest `syscall` reaches the Orbis table through a tagged gate in
`orbis_fetch_syscall_args`. The fixture is our own `xlate_min` (write, write to a bad descriptor,
exit; no fences, ADR-018 decision 8). MEASURED in the 8 GiB Mac VM (TCG), `tools/check.sh orbis
--only xlate --only syscalls --only self`:

- The translator runs as a static FreeBSD program and its JIT executes (smoke mode).
- The translated run has the native stdout and exit status, and its `systrace_orbis` trace equals
  the native one: five records with the same arguments, results and errno.
- The translated process registered once (`sce:xi::register-process`) and made 60 native calls
  during translator start and run; the native process made none. No `report` or `refused` probe
  fired. The `syscalls` and `self` groups pass, so the gate leaves native Orbis processes unchanged.
- The static translator is 19,288,448 bytes and is copied at every translated exec.
- From the translator's first native `mmap` to the guest `_exit` took 94.6 ms, of which 66.7 ms lay
  between registration and the first guest syscall (JIT of the first blocks, under TCG). The
  native run took 0.34 ms from its first syscall to `_exit`. Exec itself was not timed.

Findings that change this note for amd64 (slice design, not yet in ADR-018):

- **The amd64 translator sits below 2 GiB.** FreeBSD's static libraries use the small non-PIC code
  model (`R_X86_64_32`/`32S` in code sections: libc 8,545, libthr 416, libm 278), so a translator
  linked at a high base does not link. The slice maps it at 0x70000000, in a hole
  `[0x70000000, 0x80000000)` that the Sony executable cannot reach (image span cap 1 GiB at
  0x400000; modules from 0x800000000). The "hole inside the 47-bit space" above holds, but low,
  not high. On arm64, ADRP is PC-relative and the upper half stays the plan.
- **The translator's heap follows the exec'ing parent.** `exec_new_vmspace` reuses the vmspace,
  so `vm_daddr` keeps the value `jexec` (a PIE, ASLR on) got. Hint-less native `mmap` lands at
  `vm_daddr` + 32 GiB (`MAXDSIZ`), a different address on each run. Two runs: 0x494827400000 and
  0x5c458f200000, both above x86jit's 1 TiB span. It can fall inside the span on other runs, so the native-table
  copy's floor placement (above) is needed before dynlib runs translated (M2t).
- **`p_osrel` is 0** in a Sony process, so the translator's native calls take the osrel-0
  compatibility paths. This is an M1t item for the native-table copy.
- **The guest start block comes from the XI control call `REGISTER_PROCESS`.** The kernel records
  the guest registers right after the native `exec_setregs`, and the call copies them out. This
  replaces 3.2's "one new entry pointing at the guest start block".
- **Deviations from 3.2.** The translator path is a runtime sysctl instead of a loader tunable. The
  native auxv has no `AT_TIMEKEEP`, `AT_CANARY` or `AT_HWCAP`; amd64's native auxv has no
  `AT_HWCAP` at all.
- **Static link.** The link keeps three LOCAL HIDDEN undefined crt symbols (`.startof..ctors`,
  `.startof..dtors`, `.sizeof..dtors`) and weak undefined ones. FreeBSD's `crtbegin.c` and
  `crtend.c` declare them weak and treat 0 as absent, and the stock static `rescue` has the same.
  The translator build accepts exactly those and fails on any other undefined symbol.

**Note 2026-11-05, later: XI v2 (slice 2, stage A) and the first arm64 measurements.** Prototype
code on `spike/s32-arm64-x86jit` (`09619730`); design and review dispositions in the private store
(`s32-m1t2-slice.md`). MEASURED in the Mac VM (TCG), `tools/check.sh orbis --only xlate`, 43 of 44:

- XI v2 adds a per-thread context block. It holds the guest registers in the image a native
  syscall leaves (finding F1: native Orbis syscalls return through the full iret path, so
  RCX = R10 and R11 = RFLAGS | IF). One accessor serves the unknown-syscall RIP, the 601 lazy-bind
  check and the 634 snapshot. Guest FS base for 165 lives in the block.
- The translator's run-time memory lives in a band `[0x7e0000000000, 0x7f0000000000)`. A per-call
  policy on the translator's native calls replaces the native sysent copy of 3.4, because a copy
  would stop the `syscall:freebsd` probes. Orbis calls refuse the hole and the band. The native
  policy refuses descriptor and process creation, compatibility mmap (197) and zero-length msync.
- A translated process never runs a guest signal handler before M3t. A caught signal kills it
  with a named probe (containment), and its core dump is refused.
- About 30 stackless fixtures of our own: translated equals native in stdout, exit status, the
  `systrace_orbis` trace, return registers and the trapsignal record (signo, si_code, trapno,
  address). This covers 13 trap kinds, 10 fault kinds, descriptor and address-space refusals and
  both containment cases. NX keeps its documented divergence.
- The translator's own native calls at start-up come from libc, libthr, jemalloc and Rust std. None
  creates descriptors or processes.
- The only failure is a lift gap in x86jit `5c7f991`: `clc`/`stc`/`cmc` lift only in Real16
  (x86jit `xj-6vd.4`).

MEASURED on arm64 (M0.4 remainder and M0.5, `op-xe1.26.2`), FreeBSD stable/15 arm64 under QEMU HVF
with 8 vCPUs:

- The static arm64 `orbis-xlate` runs its JIT.
- x86jit's suite passes (946 tests).
- x86jit's benchmark runs as fast as native macOS on the same Mac: fib32 65.7 against 67.4 ms, hot
  loop 25.6 against 25.4 ms, so HVF adds no measurable compute cost.
- With the opt-in `-accel hvf,tso=on` patch, `ACTLR_EL1` reads 0x2 (EnTSO) on CPU 0 and on
  secondary CPU 7, and 0x0 with `tso=off`. TSO costs nothing measurable in that benchmark.

**Note 2026-11-05, evening: translated threads (slice 2, stage B) and x86jit `69c0305`.** Prototype
code on `spike/s32-arm64-x86jit` (`357b68d1`). MEASURED in the Mac VM (TCG), `tools/check.sh orbis
--only xlate --only thr_prio --only umtx --only thread_suspend --only syscalls --only self`, 86 of 86:

- A guest `thr_new` (455) becomes a host thread. The translator prepares it in the kernel first
  (`THR_PREPARE`), and the guest call adopts it, so the guest gets the native result and the
  `systrace_orbis` trace stays native.
- `thr_exit` (431) of the last guest thread exits the process, even while translator-internal
  threads are alive. Eight live children, 2,000 create/exit cycles with flat RSS and the
  last-thread exit match native.
- No thread exits by unwinding through Rust: libthr's `pthread_exit` runs a forced unwind, so it
  is called from a C trampoline only. A failed host thread creation is a translator failure (exit
  70). The frozen XI ABI cannot carry a host errno to the guest.
- x86jit `69c0305` closes every blocker asked for M1t and M2t's start: fences (`xj-0w3.1`),
  `clc`/`stc`/`cmc`, `pushf`/`popf`, `iretq` and segment moves (`xj-6vd.4`), spans up to 2^47
  (`xj-aau.2`), FreeBSD host-fault recovery (`xj-obx.12`) and a closed libcall table with no
  implicit environment or file access (`xj-ir6.1`). The arm64 `dlsym` workaround is gone.
- x86jit now raises #GP for non-canonical data addresses and #SS for SS references, as the SDM
  does. This closes G13 for data accesses. QEMU TCG raises #GP for every non-canonical address
  (QEMU 11.1.2 `target/i386/tcg/system/excp_helper.c:588-597`), so on the Mac the native side of
  the #SS fixture is wrong. The verdict names that divergence.
- The translator's identity window stays capped at 2^40, although x86jit allows 2^47. A 2^47
  window would contain the translator band, so raising the cap belongs to M2t, together with a
  guest view that leaves the band unmapped.

Still open for M2t's done-when on the x86jit side: MXCSR as state (`xj-pi7.1`) and as rounding,
FTZ and DAZ control in every tier (`xj-pi7.2`; the console's 0x9fc0 sets FTZ and DAZ), the x87
forms (`xj-pi7.3`), and SSE4A/ADX (`xj-6vd.7`, needed for M5t/M6t and for the reference CPUID).

**Note 2026-11-05, night: first light of M2t (slice M2t-1).** Prototype code on
`spike/s32-arm64-x86jit` (merge of D6); design and logs in the private store
(`s32-m2t-slice1.md`, `m2t-s1-*`). MEASURED in the Mac VM (TCG), full gate `tools/check.sh all`,
404 of 404, exit 0:

- Two orbsdk images of our own, linked against the original 11.00 `libkernel.sprx`, run translated
  by x86jit `d5f2069` through libkernel init into `main` and exit as natively. Every traced Orbis
  record is equal per thread (1641 records for the single-threaded image, 1659 for the one that
  creates and joins a thread), as are stdout, exit status and trap records.
- The guest view now reaches `vm_map_max`; the hole and the translator band are left out of
  x86jit's region table (ADR-018 amendment 2026-11-05). CPU identity, `rdtsc` and selectors come
  from the host on this oracle; MXCSR is seeded from the kernel (0x9fc0).
- Discovery took the x86jit pin from `69c0305` to `d5f2069`: the v3 memory forms (`xj-6vd.12`,
  first stop `VPSHUFLW xmm, m128, imm8`), MXCSR state and controls, x87 forms, and Long64 MMX
  (`xj-6vd.5`, stop `PXOR mm, mm`). Stops were decoded privately; only form names left the store.
- The native calibration needed exact rules, not loose matches: `retval[1]` compared only for
  syscalls that write it (otherwise the caller's RDX must be preserved), bijective renaming of
  kernel-allocated ids (event flags, semaphores, budgets, HID registrations, IPMI KIDs, TIDs) with
  ids returned through pointers recorded by DTrace, causal cross-thread ordering (DTrace
  timestamps are not ordered across CPUs), and one named normalisation for the join wait on the
  child's exit word.
- First timings (not C1): native exec to exit about 1.05 s; translated 13.7 s, of which 11.7 s
  is eager JIT compilation under TCG, for 704 guest syscalls. C1 is slice M2t-2.

### 3.4 The translator runtime inside a Sony process

One process now has two users of the same kernel objects: Sony code through the Orbis table, and the
translator through the native-table copy. Rust std and FreeBSD libthr would otherwise install
process-wide signal state (READ):

- Rust's runtime init ignores SIGPIPE and installs SIGSEGV and SIGBUS handlers with an alternate
  stack (Rust std `library/std/src/sys/pal/unix/mod.rs:23-39,168-179`,
  `stack_overflow.rs:166-188`);
- libthr installs a SIGCANCEL (= SIGTHR) handler and unblocks it at init (READ
  `fbsd/lib/libthr/thread/thr_sig.c:502-511`);
- in one sigacts table that would leave Sony processes with SIGPIPE ignored (an ignored disposition
  survives exec) and the kernel treating SIGSEGV as caught by a host function.

**Rules (ASSUMED design, each tested in M1t):**

- **No Rust runtime init.** The runtime is a `#![no_main]` binary whose C `main` is called by libc's
  start code; Rust's `lang_start`, and with it the SIGPIPE and stack-overflow setup, never runs.
- **libthr stays.** Rust threads and x86jit's background compile worker (READ
  `x86jit-cranelift/src/lib.rs:2359-2369`, `std::thread::Builder`) need pthreads. libthr uses
  `sigfastblock` only when `AT_BSDFLAGS` asks for it (READ `thr_sig.c:150-165`), and the native auxv
  does not.
- **The native-table copy virtualises signal calls.** Native `sigaction`, `sigprocmask`,
  `sigaltstack` and `sigfastblock` from the translator act on translator-private records that the
  kernel never delivers from. They never touch the guest dispositions, `td_sigmask` or the guest
  altstack. libthr's SIGCANCEL registration "succeeds" and is never used; the translator never
  cancels a thread.
- **Internal threads.** A native `thr_new` (libthr's `pthread_create`) creates an *internal* thread:
  every signal blocked in the kernel, no `sce_thread` state, hidden from Sony thread enumeration and
  never a 632 target. It becomes a Sony thread only through `ADOPT` (3.8). Which Sony calls enumerate
  threads is OPEN (M3t).
- **Internal thread placement (round 4).** x86jit starts its compile worker lazily from whichever
  thread first asks for a tier-up (READ `x86jit-cranelift/src/lib.rs:2359-2369`), so it would
  inherit that Sony thread's cpuset and class (ASSUMED). The native-table copy gives every internal
  thread an explicit full cpuset and the timeshare class. M1t measures how long `Mutex<Jit>` is
  held during a region compile (about 3.25 ms per region, READ
  `unemups4/crates/cpu/src/guest_vm.rs:88-89`). Sony FIFO is recorded, not enforced
  (`06-processes-threads.md:104-109`), so priority inversion is bounded today.
- **Test.** A newly started translated process shows exactly the dispositions, signal mask and
  altstack that the same image shows at entry when run natively on amd64 (M1t, differential).

**No translator file descriptors (round 3).** The translator and Sony code share one descriptor
table. Any descriptor the translator held would:

- shift Sony's lowest-free numbers, which breaks the M1t differential traces and any code that
  assumes the numbering;
- appear in descriptor enumeration;
- be closed by Sony `closefrom` and `dup2`;
- vanish in `RFCFDG` children (SysCore spawns with `RFCFDG`, `03-personality.md:225-232`);
- live inside the Sony jail.

**Rule:** after `REGISTER_PROCESS` the translator holds no descriptors.

- Its two files are mapped by the kernel at exec (3.2). Diagnostics go only through `REPORT` (3.15).
- x86jit opens files only behind environment variables or in tests: `X86JIT_PERF_MAP`
  (READ `x86jit-cranelift/src/perfmap.rs:62-67`), `X86JIT_LOCKSTEP`
  (`x86jit-core/src/lockstep.rs:360-366`), and `/proc/self/statm` in a Linux-only test
  (`memory.rs:2138-2143`). `orbis-xlate` builds with those paths compiled out, through an upstream
  cargo feature, and never reads the environment for them.
- The native-table copy refuses descriptor-creating calls from the translator (`open`, `socket`,
  `pipe`, `kqueue`, the `dup` family) with a named error.
- Test (M1t): the descriptor table, its enumeration and its numbering in a translated process equal
  the native run's at entry and after every fixture.

**Teardown.**

- **Guest thread exit** (431 `thr_exit`): the translator leaves the thread's dispatcher, frees its
  vCPU record and context block, and calls `pthread_exit`; libthr frees the host stack. The kernel
  drops the thread's XI registration in the Orbis sysvec's `sv_ontdexit`, the hook
  `sce_thread_context_exit` already uses for thr_exit and SINGLE_EXIT (READ
  `sce_thread_suspend.c:196-207`).
- **Process exit and exec:** the kernel single-threads the process; XI's per-process kernel state is
  freed in the exit and exec hooks (precedent `sce_thread_context_exec`, `:209-215`); translator
  memory goes with the vmspace.
- **Test:** a thread-churn image (create and join many threads, as ShellCore does) keeps translator
  RSS flat.

### 3.5 Per-thread context block

**Content.** At every tagged `svc` the translator publishes, before the call:

- the GPRs, RIP, RFLAGS and the FS/GS base (about 20 words);
- **the FP state, eagerly** (an FXSAVE-format area plus the YMM upper halves, about 768 B). A thread
  blocked in a syscall counts as suspended at once and 634 must return its FP state then (3.7), so a
  lazily written FP image does not work. M1t measures the copy against the `svc` round trip. If it
  matters, a later optimisation may skip it for calls that cannot block, as a reviewed list.

**Kernel readers** (all read the block instead of the amd64 trapframe, pcb and FPU area):

- 634 at syscall entry (`sce_thread_suspend.c:78-110,222-246`);
- the lazy-binding check `td_frame->tf_rip == resolver_stub + 21` (`sce_dynlib_bind.c:244`) and the
  `orbis_nosys` log (`orbis_sysvec.c:79`). Without the guest RIP, every lazy miss becomes EINVAL;
- signal frames (3.6), syscall return effects (3.1) and core dumps;
- DTrace scripts through `copyin` (3.15).

### 3.6 Signals and exceptions

**Why it is critical.** On every title launch, ShellUI's Mono turns a null dereference into
`NullReferenceException`. Its SIGSEGV handler reads the PC from the ucontext, edits the saved context
and returns (READ `s28-shellui-title-launch.md:43-50`). No signal path of this kind has ever run on
x86jit: unemups4 delivers none (READ `unemups4/crates/libs/src/libkernel/mod.rs:707-717`), and
unemulinux's signal model is "enough for Go's runtime to start" (READ `unemulinux/README.md:88`).

**Constraint from FreeBSD.** `trapsignal` calls `sv_sendsig` only for a signal that is caught and not
masked (READ `fbsd/sys/kern/kern_sig.c:2151-2162`); otherwise it kills the process or posts the
signal (`:2163-2175`). `postsig` also calls `sv_sendsig` only for a caught signal (`:3507`). arm64
has no `sv_trap` hook: amd64 calls one (READ `fbsd/sys/amd64/amd64/trap.c:473,1525`), arm64 has
only `call_trapsignal` (READ `fbsd/sys/arm64/arm64/trap.c:123`). So "every trap goes to the
translator, whatever the guest disposition" cannot be built inside `sv_sendsig` alone.

**Design (ASSUMED; keeps the semantics in the kernel, rule 2):**

1. **Shadow dispositions for the five trap signals.** For SIGSEGV, SIGBUS, SIGILL, SIGFPE and SIGTRAP
   the Orbis-arm64 416 adapter stores the guest's action in a per-process shadow table and keeps the
   real sigacts entry "caught", with the guest's mask and flags. 416 reads back the shadow; exec
   resets it by the `execsigs` rules. All other signals keep the guest's action in the real table,
   and the kernel applies SIG_DFL and SIG_IGN as today. A trap signal the guest has masked still
   kills the process through `kern_forcesigexit`, as on amd64, because `td_sigmask` is the guest's
   mask. This stays in `sys/compat`. The alternative is an MD hook in arm64 `call_trapsignal`, an
   ADR-011 entry; it is the fallback if the shadow table proves leaky in M1t.
2. **Delivery.** The Orbis-arm64 `sv_sendsig` never builds a frame. It enters the upcall registered
   by `REGISTER_PROCESS`, on the thread's registered host signal stack (never `td_sigstk`), with the
   signal, the siginfo, the host context and a reason (TRAP, ASYNC, SUSPEND).
3. **Translator-detected traps.** `ud2`, `int3`, `int 0x41`, `int 0x44`, the non-canonical #GP, #DE
   and the misaligned legacy-SSE fault are found by the translator, not the CPU. It reports them
   with `RAISE_TRAP` (signal, `si_code`, address, trap number); the kernel applies `trapsignal`
   semantics and continues as for a hardware trap. M1t records today's amd64 signal and `si_code`
   for each vector as a conformance test (MEASURED counts: `int 0x41` 6,144 in 15 modules, Mono's
   JIT-mapping failure, `t2-diag-r61.md:228`; `int 0x44` 927 in 10, the libkernel/libc abort,
   `s05-init-libkernel.md:65`; `int3` 47,125; `ud2` 447,645).
4. **`SIG_DELIVER` (kernel).** The translator calls it once the guest state is exact (3.6 fault
   recovery below, or a safepoint for asynchronous signals). The kernel reads the guest registers
   from the context block, applies the shadow action for a trap signal (SIG_DFL: the amd64 default;
   SIG_IGN on a trap: as amd64 `trapsignal`), and otherwise builds the Sony frame as
   `orbis_signal.c` does today, on the guest stack or the guest altstack. It returns the guest RIP
   (handler), RSP, RDI, RSI and RDX; the return address is the x86 sigcode on the guest shared page.
   The Sony layout stays in the kernel only.
5. **417.** The sigcode issues 417 as a guest syscall. The kernel parses and checks the frame as
   today (RFLAGS, selectors), restores the mask and writes the possibly edited registers into the
   context block. The translator loads them into the vCPU.
6. **Where execution resumes: no `longjmp` (round 3).** The upcall always returns normally (host
   `sigreturn`) and never unwinds Rust frames. Two facts rule out the round-2 design, which used
   unemulinux's `sigsetjmp`-based `guarded_run` as the recovery point:
   - Rust does not model returns-twice, so binding `sigsetjmp` is unsound;
   - a `longjmp` over frames that implement `Drop` is undefined behaviour.

   `guarded_run` is safe only because it unwinds "destructor-free JIT frames" and re-raises every
   other fault (READ `unemulinux/unemulinux/src/sigsegv.rs:1-18`). Instead, by where the thread was:

   - **A fault in JIT or AOT code.** The handler rewrites the host context:
     - PC goes to the landing pad of the entry trampoline;
     - SP and FP go to the values that trampoline recorded on entry;
     - the guest RIP and the register flush come from the faulting site's metadata (G1).

     Only translated frames, which hold no destructors, lie between the trampoline and the fault.
     The trampoline returns `Exit::Fault` to the dispatcher.
   - **A fault in Rust code** (interpreter, helpers, lifter fetch). Every guest access from Rust goes
     through a few assembly probe and copy routines with a fault-fixup table. This is the pattern
     FreeBSD's kernel uses for `copyin` (`pcb_onfault`, READ `fbsd/sys/arm64/arm64/trap.c:401-402`).
     The handler moves PC to the routine's fixup label, which returns `Err(fault)` to ordinary Rust
     code, so `Drop` runs normally.
   - **An asynchronous signal.** The upcall records it and sets the exit-request flag (G2). For a
     thread blocked in a tagged `svc`, the handler returns into the dispatcher right after the
     `svc`, and the dispatcher sees the pending event.
   - **Any other fault** is a translator bug: outside translated code and the probe routines, or
     while already on the host signal stack. The process dies with a named log entry.

   Back in ordinary Rust, the dispatcher calls `SIG_DELIVER`. Guest handlers run from the dispatcher
   on the thread's normal host stack, so an edited context is honoured (execution continues at the
   edited RIP), and a fault inside a guest handler is an ordinary new fault.
7. **Asynchronous signals in critical sections.** An asynchronous signal that arrives while the
   thread is inside the translator (holding a lock, compiling, in an untagged call) is only marked
   pending and delivered at the next tagged `svc` or safepoint (G2). The kernel considers it
   delivered at `sv_sendsig` time, which is when the mask changes; the guest observes the handler at
   the next instruction boundary, as on x86. FEX defers the same way.
8. **A signal during a blocked syscall.** The kernel has already applied the restart rule of 3.1 to
   the context block when the upcall runs. So the Sony ucontext RIP points at the `syscall`
   instruction (RAX unchanged) for a restartable call, or after it with RAX = EINTR and CF set, as on
   amd64. After 417 the dispatcher re-executes the `syscall` or continues; nothing is left pending at
   the host level.
9. **The guest altstack.** Orbis 53 is native `sigaltstack` today (READ `syscalls.master:245`,
   NOPROTO). For translated processes it becomes an adapter that stores the guest altstack in a
   separate per-thread field.
10. **Shadow-table corners (round 4; ASSUMED from FreeBSD semantics, each an M3t test):**
    - `SA_RESETHAND` and `SA_NODEFER` on a trap signal: the kernel would reset the real entry to
      SIG_DFL after one delivery and break "always caught". The 416 adapter strips both from the
      real entry and applies them to the shadow entry and to the mask at `SIG_DELIVER`.
    - A trap signal sent by `kill`, `thr_kill` or `sigqueue` (SI_USER, SI_QUEUE) takes the ASYNC
      path; the shadow action decides, so a guest SIG_IGN discards it as on amd64.
    - `sigwait` and its variants, `kevent` EVFILT_SIGNAL and `sigpending` on the five signals must
      show what amd64 shows for the guest's disposition.
    - Several signals in one AST (the `postsig` loop) nest upcalls. The kernel queues each
      delivery's ksiginfo and saved mask, because the mask changes at `sv_sendsig` while the frame
      is built later, at `SIG_DELIVER`.

**Host faults in translated code (G1).** Because W is one registered region (3.3), every guest
fault is a host SIGSEGV. The translator must turn each into an exact guest fault:

- the guest RIP of the faulting instruction;
- the full guest register file as it was before that instruction;
- nothing of the instruction committed.

All of this is an explicit x86jit API requirement under G1, and none of it may use `longjmp` (point
6).

**Two holes in that requirement today (round 4, READ).**

- **GPRs in region mode have no shown recovery.** In a region the 16 guest GPRs are Cranelift SSA
  variables (`codegen/mod.rs:322-335`, `:2782-2783`). They reach `CpuState` only at `ret()`
  (`:3805-3811`) and before helper calls (`flush_gprs`, `:2791-2805`; for example `integer.rs:295`,
  `memory.rs:111`), never at an inline guest access. Today's precise faults come from the software
  bound check, which branches to a flush-and-return block (`:2424-2497`), not from host traps. A
  host SIGSEGV inside a region needs the location of all 16 GPRs at every trapping access.
  Cranelift 0.115 offers trap offsets, best-effort value-label ranges and stack maps at calls only
  (ASSUMED); none guarantees that. M0.9 answers this before ADR-018. The fallbacks, each with a
  cost M0.3(3) measures: (i) flush the GPRs before every access that can fault, the pattern the
  code already uses before a helper that can fault (READ `vector.rs:138`, "helper's fault path
  reads the committed CpuState"); (ii) a software permission check per access, which reuses today's
  flush-and-return path; (iii) no regions in system code. Outside regions, GPR writes go through to
  `CpuState` at once (`:2784-2788`), so (iii) is exact for GPRs. Regions gave Celeste 5–8 % of
  guest execution time (READ `unemups4/backlog/tasks/task-219`:62-65), so (iii) is cheap.
- **RFLAGS is stale at a fault inside a block.** Dead-flag elision treats flags as live only at
  block ends (READ `lift/mod.rs:867-897`), and `op_reads` does not count loads and stores as flag
  readers (`:778-784`). A fault after an elided flag write leaves old RFLAGS, in the interpreter and
  in the JIT, which both run the lifted IR. Fix: any op that can fault keeps all flags live; or the
  site metadata rebuilds them; or XI and the ADR document the deviation (rule 6). The upper bound
  of the first fix's cost is measurable today with `X86JIT_NO_FLAG_ELISION` (READ `:859-865`).

| Where the fault happens | Recovery |
|---|---|
| JIT or AOT code | Host PC → site metadata: a 64-bit guest RIP (today the CodeMap stores `u32`, task-351), a register flush map (GPRs can be stale in region mode; mechanism open, M0.9) and exact RFLAGS (the elision hole above); then the landing-pad rewrite of point 6. Under AOT the metadata is computed offline and found by binary search without a lock (3.17); today `CodeMap::lookup` scans linearly inside the handler. **Every guest access must be a real trap site.** x86jit marks all 42 guest loads and stores `MemFlags::trusted()`, which is `notrap` plus `aligned` (READ `codegen/mod.rs:2548,2566`; MEASURED 36 uses there, 4 in `memory.rs`, 2 in `vector.rs`). That has three effects (PLAUSIBLE): no attributable trap site; Cranelift may drop an unused load, so a Mono-style null check whose flags are dead would not fault; and on x86 hosts `aligned` lets loads fold into legacy-SSE memory operands that fault on misalignment, the case under `HostTarget::Baseline`, which forbids AVX (READ `x86jit-cranelift/src/lib.rs:2245-2266`). Needed: a trap code on every guest access, and `aligned` only where it is proven. Their cost enters r_c (section 6) |
| interpreter (cold code until tier-up) | Guest accesses go through the probe routines; an `Err` leaves the instruction uncommitted. task-336, where a vector result is half-committed before a faulting access, is the known exception to fix. No lock may be held across an access |
| Rust helpers (x87, `rep movs`, vector fallbacks) | The same rule as the interpreter |
| lifter code fetch (`code_slice`) | The lifter must not read guest memory directly. The translator copies the code bytes through a probe routine **before** taking `Mutex<Jit>`, and the lifter works on the copy (an x86jit API change). An `Err` is a guest instruction-fetch fault at that RIP. This also closes the race where another thread unmaps the page between `QUERY_PROT` and the fetch |

Whether cold code runs in the interpreter depends on the tier policy:

- x86jit's default is eager compilation (READ `x86jit-core/src/vm.rs:410-421`,
  `tier_up_after: None`);
- unemups4 uses hot-background tier-up (READ `unemups4/crates/cpu/src/guest_vm.rs:205-207`), under
  which a block is interpreted until it is hot;
- under the AOT hybrid, system code covered by the image runs translated from its first execution.

ShellUI's NRE fault fires once per title launch, in ShellUI's eboot or its Mono AOT assemblies.
Those are system modules, so it most likely lands in AOT code when discovery covers it, and in the
interpreter otherwise. Titles under tier-up still interpret cold code. All three paths need the
rules above.

### 3.7 Thread suspend 632/633/634

**Retail (MEASURED).** A thread blocked in a syscall is suspended at once; a spinning thread stops in
about 1 ms (`06-processes-threads.md:111-117`, amendment op-mol.81). Mono's stop-the-world uses
632/634/633, and wrong registers silently corrupt its GC heap. Our 632 waits until the target's
context is ready, either at once for a thread in a syscall or when it parks at its AST (READ
`sce_thread_suspend.c:446-470`). That stays; only who publishes the context changes.

**Rule.** A translated thread can be suspended only where it holds no translator lock and its context
block is current:

- **Blocked in a tagged `svc`** (a guest-level wait): suspended at once, as on retail. The block,
  including the FP state, was published before the call (3.5).
- **Inside an untagged call** (waiting for `Mutex<Jit>`, an `mmap` for the code cache): the request
  only sets a pending flag. The thread parks (`PARK`) when it next reaches a tagged `svc` or
  safepoint, and 632 keeps waiting until then. If such a thread counted as suspended, the GC thread
  could then need a translation that the suspended thread's lock blocks: a deadlock.
- **Spinning in translated code:** the kernel sets the pending flag and posts the AST. The upcall
  (reason SUSPEND) sets x86jit's exit-request flag; the vCPU leaves at a safepoint, publishes and
  parks; 632 returns. Meeting the retail ~1 ms needs the exit check at chain edges and loop
  back-edges (G2); M3t measures it.

Internal threads (3.4) are never 632 targets.

### 3.8 Threads and TLS

**The problem.** `sce_thr_init` calls `cpu_set_upcall` and `cpu_set_user_tls`
(`sce_thread.c:194-196`). On arm64, `cpu_set_user_tls` writes `TPIDR_EL0` (READ
`fbsd/sys/arm64/arm64/vm_machdep.c:231-246`), which is the translator's own TLS register, and a
thread the kernel starts at a raw entry would have no libthr thread record.

**The split (guest 455):**

1. `THR_PREPARE` (kernel): validates the guest `thr_param` and returns the errors amd64 455 returns;
   records class and priority and the name from `spare[0]`.
2. The translator creates a host thread with `pthread_create` (an internal thread, 3.4).
3. The new thread calls `ADOPT`: the kernel attaches the `sce_thread` state, sets its signal mask to
   the creator's guest mask, writes the child and parent tids into guest memory as 455 does, and
   makes it visible to Sony calls.
4. The new thread seeds its vCPU (RIP = `start_func`, RDI = `arg`, RSP = stack top, FS base =
   `tls_base`) and enters its dispatcher. The creator returns the guest 455 result after `ADOPT`.

unemups4 does the same per guest thread at the HLE level (READ `unemups4/backlog/docs/architecture.md:34`:
one host thread and one `Vcpu` per guest thread, TLS in `Reg::FsBase`).

**Related calls:** `sysarch` 165 FSBASE becomes translator-local (arm64 `sysarch` has no such
operation); `TPOFF64`/`DTPMOD64` relocations are unchanged.

### 3.9 fork, rfork(RFMEM), vfork, exec

The kernel side keeps `sce_fork.c` and ADR-013 semantics. What changes is how the translator enters
and leaves the call.

**Copying fork** (fork, or rfork without `RFMEM`). The kernel copies the address space, including any
translator lock held at that moment, but only the calling thread exists in the child. So:

1. The translator quiesces: every other vCPU reaches a safepoint, and x86jit's compile worker drains
   and parks (x86jit has `TierUpHandle::wait_idle`, READ `x86jit-cranelift/src/lib.rs:2371-2375`).
2. It calls `FORK_PREPARE` with the guest arguments, then libc's `fork`/`rfork`, so that libthr's
   and jemalloc's fork handlers run (READ `fbsd/lib/libthr/thread/thr_fork.c:195-198`). The kernel
   sees the pending guest fork on that thread and runs the Orbis fork path for the call.
3. In the child the translator drops the other vCPUs' records and resets x86jit's worker handle, so
   the next tier-up starts a new worker. x86jit has no such post-fork API today (G18), and its own
   model returns an error for a threaded fork (README:114), which does not apply because the kernel
   does the copy.

**Shared-VM rfork: what the child runs (round 3).** SysCore spawns with `rfork_thread` flags 0x1030,
`RFPROC|RFMEM|RFCFDG` (`03-personality.md:225-232`). The child then uses 603 `rdup` to fetch
transports its parent owns, and calls `execve` (`03-personality.md:186-190`).

The child shares the parent's vmspace, and with it the parent's x86jit `Vm`, jemalloc and libthr
state. Its own thread, however, has a `TPIDR_EL0` that is not a libthr record. So it must not:

- allocate: libc's malloc locks key on `curthread` through `TPIDR_EL0` (ASSUMED);
- compile: x86jit's `Mutex<Jit>` and its maps;
- call into libc at all.

Round 2's "only Rust code that works without libthr" did not say what the child executes. The design:

- **(a) Chosen: an AOT-only child.** The child runs only code that the translation image covers
  (3.17): libkernel's `rfork_thread` child branch, the start function in the calling executable, and
  the libkernel wrappers it calls. It also needs:
  - one fixed dispatch path;
  - a vCPU record, host stack, TLS block and small scratch area that the parent pre-allocates in
    `FORK_PREPARE`;
  - lookups only in the image's immutable entry tables, with no IBTC or cache insertion;
  - guest syscalls issued directly by `svc`.

  A block the image does not cover is a named error (`REPORT`, then the child is killed), never a
  compile.
- **(b) Fallback: a parent-driven child.** If (a) cannot cover the path, the parent's translator runs
  the child's guest code on a parent helper thread; RFMEM means the guest memory is the same. The
  child itself runs only a native mailbox loop. It is woken by umtx and executes the guest's syscalls
  by `svc` on request, because they must act on the child's process (`rdup`, `execve`). The kernel
  posts the child's exec or exit into the parent's invalidation ring.
- **Rejected: parent pre-translation alone.** The parent cannot know the child's path in general.

M0.2 measures the child's path: the functions, instructions and syscalls between the `rfork` return
and `execve`. M0.8 checks that static discovery covers that path. Test (M5t): the child path runs
with an allocation hook that aborts. This blocks M5t, SysCore boot.

**vfork** (Orbis 66, `orbis_vfork`, READ `syscalls.master:297-298`) uses the same scheme, with the
parent blocked (`RFPPWAIT`); the child gets its own host stack, while the guest stack stays shared.

**Exec** maps a fresh translator (3.2).

### 3.10 Mapping, dynlib, code coherence and fetch permissions

**Unchanged in the kernel:** the 477 bits, dmem and blockpool (apart from the W cap); dynlib load and
relocation (the 25 `R_X86_64_*` references are data writes); the x86 resolver stub and PLT thunks
(`sce_dynlib_plt.c:103-185`), which are guest code.

**Translations must be dropped whenever code changes behind x86jit's store barrier:** 594/595 unload
and reload that reuse addresses; 73 `munmap`, 74 `mprotect`, a `MAP_FIXED` 477 over code; 655
decommit; exec. All of these pass through the translator as guest syscalls, so a conservative range
flush after each one is enough for M1t–M3t. Relocations never write code (`04-loader-dynlib.md:57-58`).

**Kernel-initiated unmaps in other processes.** dmem release unmaps every mapping of the range, in
every process (`05-memory.md:75`). The trigger is defined: the release path itself writes the
affected ranges into each process's invalidation ring (XI process block), and each translator reads
its ring after every `svc` and at safepoints. M5t needs this.

**AOT code follows the module (3.17).** A translation-image unit is valid only while its module's
bytes are unchanged. A write to a covered page disables that module's AOT entries for the process,
and the JIT takes over. Such a write can come from an `mprotect` followed by a store, or from
594/595 reuse of the address.

**The kernel's x86 stubs stay, and they run on an error path only.** The resolver stub and the PLT
thunks (`sce_dynlib_plt.c:103-185`) run only for an import that has no binding. The stub issues the
private 601 `OPLT` operation, which logs `lazy-miss` and delivers SIGBUS (READ
`sce_dynlib_plt.c:103-106`, `04-loader-dynlib.md:235`). Bound imports go through the GOT straight
into module code. So the stubs are cold error-path code that the JIT fallback handles, and the
owner's "native resolver stubs" item (3.17) is not needed for speed.

If the owner wants no JIT in system processes at all, the translator can serve the two fixed
templates as built-in intrinsics, recognised by the address range that XI publishes. The kernel's
bytes stay as the guest-visible contract and as the native-run oracle.

**JIT memory (533–537): OPEN, with a trigger (round 3).** Round 2 scoped JIT runtimes out of M5/M6
on the premise that ShellUI does not generate code. That premise is not checked:

- **ShellUI's libmonosgen has a live code-allocation path.** When the code manager's storage runs out
  it calls `mono_valloc` RWX, which goes through 533/534 and the JIT map and executes `int 0x41` if
  no mapping comes back (READ `t2-diag-r61.md:220-232`, which itself calls this an ASSUMED
  conditional next blocker).
- **The path has not fired on our runs so far.** ShellUI runs with 533–537 UNIMPL today (READ
  `syscalls.master:1456`).
- **Sce.Vsh.dll's mode is undetermined.** Whether its embedded IL image runs interpreted, AOT or JIT
  is not known (scan `README-results.md`, "Limits").
- **Celeste does not settle it.** unemups4 has no 533/534 handler (MEASURED: a grep for `JitCreate`,
  `sceKernelJit` and `jitshm` in `crates/` finds nothing). It maps one RWX arena where `mprotect` is
  a no-op (READ `mman.rs:72`, `guest_vm.rs:320-324`), so whatever code Mono generated there ran
  from a single RWX view. The owner's "Mono JIT" and the status page's "Mono AOT" (`status.md:11`;
  unemups4's own `task-178` uses both terms) agree on what matters here: neither dual-mapped JIT
  memory nor enforced page protections were exercised.

**Trigger.** M0.2 probes the code-manager path across an S24 run that includes a title launch: 533/534
calls, `int 0x41`, and RWX `mmap`. If it fires, or if the amd64 path ever implements 533–537, G8
becomes M6t-blocking. The design sketches for that case:

- **In-process aliases** (Mono's `mono_mmap_rwx` through 533/534). Guest 533/534 and the alias `mmap`
  pass through the translator, so it records each RX↔RW pair. When it translates from an RX page, it
  marks the RW alias page as code. That needs alias-aware invalidation in x86jit (G8).
- **Cross-process producers.** Compiler processes are recognised by name in Sony code (READ
  `t2-preload-param.md:111`): `MonoCompiler.elf`, `orbis-jsc-compiler.self`, `JavaJitCompiler.elf`,
  `ps2-emu-compiler.self`. The producer is translated too:
  - its translator watches its own RW view of JIT objects and posts written ranges with a CTL op
    before its next `svc`;
  - the kernel fans them out into each consumer's ring, in that consumer's addresses;
  - consumers read the ring after every `svc`, so they see the invalidation before any IPC message
    that announces the code.

  This is a new kernel mechanism and needs its own ADR-010 justification when a JIT runtime is
  wanted.

**Fetch permissions.** Without a check, a jump into non-executable memory would be translated and run
instead of raising SIGSEGV. One example is a graphics mapping, which has a non-executable maximum
protection (`09-graphics.md:255-256`). The fix:

- `QUERY_PROT` when a page is first translated, plus a cache that the flush rules above invalidate.
  It costs one call per new code page, small next to a block compile of about 0.13 ms (G10);
- AOT entries are bound only to the module's RX segments, so they need no per-page query.

x86jit has never run under enforced protections ("Prot is advisory", README:116). M1t names that as
a check of its own (section 6).

### 3.11 Time

**What the guest reads (READ, `libkernel.sprx` disassembly).**

- One libkernel helper returns the raw `rdtsc` (at +0x1a690).
- Another loops: it reads a global, runs `rdtsc`, re-reads the global and retries until the two
  reads agree, then returns TSC minus that global (+0x1a700–0x1a71e).
- The global is filled through the sysctl wrapper with the name `kern.proc.ptc` (string at
  +0x3768a); a neighbouring helper does the same for `machdep.tsc_freq` (+0x37679).

So the "generation counter" is a per-process TSC base read by sysctl, not the timekeep page. Today
the kernel answers `kern.proc.ptc` with ENOENT and a log entry (`sce_sysctl.c:605-611`) and passes
`machdep.tsc_freq` through to the native OID. Six other modules read `machdep.tsc_freq` by name
(firmware string scan, sub-investigation). The `kern.proc.ptc` meaning is a `read:` fact: chapter 11
requires a console experiment before a contract depends on it (`11-contracts.md:37-41`); M2t carries
that experiment.

**One definition: virtual TSC = `CNTVCT_EL0` scaled to a stated frequency**, published in the XI
process block and used by:

- a Sony-only `machdep.tsc_freq` answer in `sce_sysctl.c` (arm64 has no such OID);
- `kern.proc.ptc`, if it is ever implemented, in the same domain;
- the dce flip, vblank and submit TSC fields (READ `dce_exec.c:72,375,403`, `cpu_ticks()` today);
- the translator's `rdtsc` and `rdtscp` (G3).

FreeBSD arm64 lets EL0 read the counter, so a translated `rdtsc` costs a few instructions.

**Resolution (round 3).** The host counter runs at 24 MHz (MEASURED: `hw.tbfrequency` = 24000000 on
the M5 Pro). The guest's `CNTFRQ_EL0` under HVF is ASSUMED to be the same; M0.4 reads it. One counter
tick is therefore about 41.7 ns. Scaled to a GHz-class TSC, two consecutive translated `rdtsc` can
return the same value and short intervals measure 0, which real x86 never does.

Proposal (ASSUMED): each vCPU returns `max(scaled counter, last value + 1)`. That keeps the TSC
strictly increasing per thread, with an error below one tick. Conformance tests (M2t):

- `rdtsc` is non-decreasing across threads and strictly increasing within one thread;
- libkernel's time helpers give sane results on small deltas.

### 3.12 FPU environment

**Contract.** MXCSR 0x9fc0 and FPUCW 0x037f at exec and at handler entry; threads and fork inherit
them (`06-processes-threads.md:50-57`). These become per-vCPU state that the translator seeds.

**Mapping to arm64.** 0x9fc0 sets both FTZ and DAZ. AArch64 `FPCR.FZ` flushes both denormal inputs
and outputs, so the measured Sony value maps to plain FZ. FEAT_AFP is needed only for FTZ ≠ DAZ and
for x86's after-rounding tininess detection. Rounding control maps to `FPCR.RMode`.

**Other ARM-host FP differences** x86jit must emulate, each to be checked against a real CPU: the x86
"real indefinite" against the ARM default NaN and the order of NaN propagation; `min`/`max` operand
rules for NaN and signed zero; out-of-range float→int conversions (x86 integer indefinite against
ARM saturation). x86jit task-348 (`dppd` NaN rule on ARM) is one known case.

**FPCR is per host thread.** x86jit ignores MXCSR today (G5). Round 3 said the translator sets the
guest FPCR on JIT entry and restores the host value on exit, "so Rust code never runs under FZ".
That conflicts with the interpreter and the Rust helpers, which also execute guest SSE float
operations: their denormal results would differ from the JIT's, and tier-up timing would make
results nondeterministic. The rule per tier (round 4, ASSUMED design, part of G5):

- **Every tier runs guest float operations under the guest mode.** JIT and AOT code run under the
  guest FPCR. The interpreter and the helpers either run their guest-float sections under the
  guest FPCR too, or apply FZ, DAZ and RC in software; G5 picks one and tests both tiers against
  each other (G19).
- **Translator-only code** (lifter, compile worker, allocator) runs under the host FPCR. The
  dispatcher switches at the boundary; the compile worker never runs guest code.
- **Folding.** Cranelift's constant folding assumes round-to-nearest without flushing (ASSUMED). A
  translation therefore records the MXCSR mode it assumed. Float folding is off unless the mode is
  the default, and a guest `ldmxcsr` that changes the mode ends the block.

### 3.13 Memory ordering (TSO)

**HVF can run a vCPU in TSO mode from the host side.** Hypervisor.framework has
`HV_SYS_REG_ACTLR_EL1` (macOS 15.0+), which "only allows getting / setting of the ACTLR_EL1.EnTSO
bit … [to] cause the vcpu to use a TSO memory model" (READ SDK
`Hypervisor.framework/Headers/hv_vcpu_types.h:344-350`). The pinned QEMU does not use it (READ: no
ACTLR or TSO handling in `qemu-src/target/arm/hvf/hvf.c` at `4fc49f4`).

**Proposal (ASSUMED, verified in M0.5):** a small QEMU patch that sets EnTSO on every vCPU, so the
whole VM runs TSO. In M0.5 it is a throwaway patch on the spike branch only; it enters
`tools/qemu/patches` and the ADR-011 register only with the ADR, together with the ADR-003
amendment (see "Contradictions with the architecture"). With it:

- the per-thread ACTLR switch in the guest kernel (the old K8) is unnecessary;
- **hardware** reordering of x86jit's `Fast` and interpreter accesses is excluded, except the
  store→load reordering that TSO itself allows;
- native code in the VM (kernel, translator) pays the TSO cost; M0.5 measures it.

**What hardware TSO does not cover.**

- **Explicit fences (round 4).** TSO lets a store pass a later load; `mfence` exists to stop that.
  x86jit lifts `mfence`, `lfence` and `sfence` to nothing (READ `lift/mod.rs:1146-1147`), against
  its own spec (`spec.md:850`). So "Fast becomes correct" is false for code that relies on
  `mfence`, on arm64 with EnTSO and on x86 hosts alike. `AcqRel` misses it too: its barrier comes
  before a store, not after it. On arm64, `FullTso` hides the bug in compiled code, because it
  adds a barrier after every guest store (READ `codegen/mod.rs:2560-2570`); the interpreter
  ignores the tier (G6) and stays exposed. So M0.3's `FullTso` runs hide the bug in compiled code,
  and its `AcqRel` runs do not. The upstream fix: `mfence` becomes a full barrier (Cranelift
  `fence`, `DMB ISH` on arm64) in every tier and in the interpreter. `lfence` and `sfence` may stay
  no-ops under TSO only while non-temporal stores are lifted as ordinary ordered stores (ASSUMED);
  the fix states this. Mono is the main user: a linear sweep found 629 `mfence` in
  `libmonosgen-2.0.sprx`, 6 in `libc.sprx` and none in `libkernel.sprx` (MEASURED by the round-4
  review with `llvm-objdump`; an upper bound, not re-run here).
- **Compiler reordering.** "Fast becomes correct" also needs the compiler not to reorder or merge
  plain guest loads and stores. Cranelift's opt level follows the tier-up policy (READ
  `x86jit-cranelift/src/lib.rs:2094-2101`), and "speed" turns on alias analysis. In region mode the
  fuel counter is an SSA variable (READ `codegen/mod.rs:335-343`), so a spin-wait on a plain load
  inside a region, with no store in the loop, could have its load merged by redundant-load
  elimination (PLAUSIBLE). The Rust model likewise allows the compiler to reorder the interpreter's
  Relaxed accesses. M0.5 tests both.

**Litmus tests.** Store buffering (SB) is **allowed** under x86-TSO, so SB alone cannot detect missing
TSO. The set is:

- message passing (MP), load buffering (LB) and 2+2W, whose relaxed outcomes TSO forbids: must never
  appear;
- SB with `mfence` and SB with a locked op: the relaxed outcome must never appear. Until the fence
  fix lands (G6), SB with `mfence` is expected to fail in the interpreter, in `Fast` and `AcqRel`
  on arm64, and in every tier on x86 hosts; under `FullTso` on arm64 the JIT passes and hides the
  bug;
- plain SB: the relaxed outcome may appear (sanity check that the test can observe reordering);
- a spin-wait inside a superblock region released by another thread: must terminate.

Each runs on the interpreter, the JIT without regions and the JIT with regions, under `Fast`,
`AcqRel` and `FullTso`, with and without EnTSO. The seed is x86jit's own MP test (READ `x86jit-tests/tests/tso.rs:103-140`), which uses
`JitBackend::new()` without superblocks.

**Correctness must not depend silently on a QEMU setting** (ADR-003; rule 6):

- the kernel publishes the TSO state in the XI process block, read from the hardware if ACTLR_EL1
  is readable in the guest (OPEN, M0.5), otherwise from a loader tunable set by the VM launcher;
- the translator uses `Fast` only if TSO is reported; otherwise `AcqRel`/`FullTso`, or a named error
  when configured to require TSO;
- the arm64 gate stage runs the litmus set above, so a wrong claim fails a test.

**Without hardware TSO.** x86jit's `AcqRel` emits a full barrier after every load and before every
store (READ `x86jit-cranelift/src/codegen/mod.rs:2546-2569`), not the LDAPR/STLR its documentation
describes (`vm.rs:237-239`). A real LDAPR/STLR lowering must also handle unaligned x86 accesses
(FEAT_LSE2 or a split; ASSUMED). The software-TSO cost is reported as up to about 10× by FEX
(<https://fex-emu.com/FEX-2404/>); box64 forces strong ordering when it detects Mono (box64
`27a2d1f8` `docs/USAGE.md:156-162,308-313,510-518`); both via the sub-investigation.

**An external dependency, with plan B named (round 3).** EnTSO is an Apple API (macOS 15.0+), not a
FreeBSD or QEMU mechanism. Apple said at WWDC 2025 that general Rosetta 2 ends after macOS 27 and
that a subset aimed at games stays later (recalled, ASSUMED; M0.5 checks Apple's current
documentation). This host already runs macOS 27.0.1 (MEASURED). Whether `HV_SYS_REG_ACTLR_EL1` stays
is unknown. The fallbacks, both named in the risk row:

- **Plan B: `AcqRel`.** Today it emits a full `dmb` per access (READ `codegen/mod.rs:2546-2569`), and
  FEX reports up to about 10× for software TSO.
- **Plan B+: a real LDAPR/STLR lowering**, done upstream.

A macOS process cannot turn TSO on for itself (ASSUMED), so M0.3's `Fast` numbers on macOS are only
valid single-threaded (section 6).

**The kernel's own ordering.** Whole-VM EnTSO also hides missing barriers in our kernel code, which
`AcqRel` hosts and any non-Apple arm64 would expose. MEASURED in `kernel/sys/compat` and
`kernel/sys/dev/virtio/opgpu` (occurrences): 0 plain `atomic_load_*`/`atomic_store_*`; 55 acquire
or release operations (`atomic_load_acq_int` 19, `atomic_subtract_rel_int` 17, `atomic_add_acq_int`
16, `atomic_store_rel_int` 2, `atomic_cmpset_rel_64` 1); 19 unordered read-modify-writes, mostly
`atomic_testandset_int` log-once bits; 2 acquire fences (`opgpu.c:256`, `gc_exec.c:118`); no release
fence; 7 `volatile` uses. opgpu shares memory with the host. An audit task for these paths goes into M7a, and the arm64
gate stage runs once with EnTSO off.

Celeste's numbers in unemups4 do not inform this risk: they were taken with `Fast` on an x86 host,
where `Fast` is correct for ordinary accesses (READ `unemups4/crates/cpu/src/guest_vm.rs:228-233`;
host READ task-227:192), but not for `mfence`, which was a no-op there too.

### 3.14 GPU and `opgpu` memory sharing

**Unchanged:** the kernel gc/dce; the `MAP` export (`gc_exec.c:533-545`, in `PAGE_SIZE` runs); the
vhost region table, which works on guest physical addresses; the host runtime, MoltenVK and the
4 KiB host import. GPU addresses written by Sony code are process VAs, and identity mapping keeps them
equal to guest VAs.

**To change:**

- `opgpu.c`: 12 lines use `rdtsc()`/`tsc_freq` (MEASURED); they move to `sbinuptime()`.
- dmem type WC: on arm64 `VM_MEMATTR_WRITE_COMBINING` is `WRITE_THROUGH` (READ
  `fbsd/sys/arm64/include/vm.h:45`; selected at `sce_dmem.c:1193`). Coherence with the host's
  cacheable view under HVF is OPEN, so the proposal maps Sony dmem write-back on arm64.
- Label polling: Sony code reads the label, then the data. That relies on x86 load→load order, which
  hardware TSO or `AcqRel` provides (3.13).
- **Fidelity details (round 4, OPEN for M8a).** Sony-visible queries (572/674) still report WC for
  dmem that arm64 maps write-back. DMA coherence on `virt` must be confirmed for the custom opgpu
  path. The vhost-user shared memory regions must be aligned for `hv_vm_map`, whose host pages are
  16 KiB (ASSUMED).

**OPEN (M7a/M8a):** a QEMU built with `aarch64-softmmu`, vhost-user and the kick patch (today the build
has only `x86_64-softmmu`, READ `tools/qemu/build-qemu-macos.sh:103`); `-M virt -accel hvf` with
8 vCPUs; interrupt latency, 40 µs under TCG today, through the pinned QEMU's
`hw/intc/arm_gicv3_hvf.c` (MEASURED present).

### 3.15 Diagnostics

**Unchanged:** `systrace_orbis` and the SDT probes stay in the kernel, an advantage over userspace
translators.

**Lost on arm64:**

- **No DTrace `pid` provider.** `fasttrap` is built only for amd64, i386 and powerpc; aarch64 gets
  only `kinst` (READ `fbsd/sys/modules/dtrace/Makefile:13-24`). USDT depends on it too, so the
  translator cannot carry USDT probes. Even ported, fasttrap would write arm64 BRK instructions into
  x86 code. Users today: `tests/orbis/pad_native_guest.sh:48-49`, `tests/orbis/run_s20.py:52-54`,
  `tests/experiments/s27_netctl_trace.py:65`, `pad_native_register.c`,
  `test_pad_native_trace.py` (MEASURED grep).
- **`uregs[]` and `ustack()`** see the translator's arm64 registers: 22 files, 206 uses in `tests/`
  and `tools/` (MEASURED). They read guest registers from the context block with `copyin` instead,
  valid at `syscall:orbis` probes; `sce-ustack` walks the guest rbp chain.
- **ptrace and procfs** (`PT_GETREGS`) return arm64 registers; the QEMU gdbstub
  (`10-diagnostics.md:35`) under HVF shows only arm64 translator code.

**What replaces them, so DTrace stays the only tracer** (`10-diagnostics.md:10`):

- **`REPORT` → SDT probes.** The translator reports lift failures, guest faults, trap deliveries and
  (opt-in, rate-limited) guest-RIP samples through the CTL op; the kernel fires SDT probes such as
  `sce:::xi-fault` and `sce:::xi-lift-fail` with the pid, tid, guest RIP and the module and offset it
  resolves from its dynlib state.
- **Module + offset in every translator log line**, resolved through `kern.sce.dynlib_maps` (READ
  `sce_dbg.c:18,137`).
- **An interpreter-against-JIT lockstep mode** for a chosen process: both tiers execute each block and
  their states are compared. x86jit has only an env-gated trace of vector instructions for native
  replay (READ `x86jit-core/src/lockstep.rs:1-18`); the whole-state mode is new (G19).
- **M1t on amd64** gives the native-against-translated comparison, with fasttrap, `uregs` and the
  gate, for everything that does not depend on arm64.

**Profiling translated code (round 3).** The project's performance loop is `profile-997` with
`ustack()` and `sce-ustack` (READ `tests/orbis/run_s20.py:49-51`). On arm64 the samples land in
unsymbolised translated code. Replacement:

- **AOT code.** The translation image carries, per module, a table from host offset to guest module
  offset (3.17). A D script aggregates host user PCs (`arg1`), and an offline resolver maps them to
  module plus offset.
- **JIT code.** The translator reports each compiled range (host range, guest RIP, module plus
  offset) through `REPORT` as an SDT probe, and the same D script records them. This replaces
  x86jit's perf map, which writes a `/tmp` file (READ `perfmap.rs:62-67`) and would break the
  no-descriptor rule (3.4).
- **Frames (corrected in round 4).** x86jit does not set Cranelift's `preserve_frame_pointers`
  today (MEASURED: no match in `x86jit-cranelift/src`; the flags are set at READ `lib.rs:2223-2245`).
  `ustack()` walks the dispatcher and translated frames only once that flag is on, as an upstream
  option whose cost M0.3(3) measures. Guest stacks are walked from the context block only at
  syscall probes; between syscalls, guest registers may live in host registers.
- **Hardware counters.** hwpmc under HVF is likely unavailable (ASSUMED).

M2t–M6t bring up system processes that have never been translated. They do it on amd64, where the
native run is the oracle. On arm64 (M7a–M9a) these tools are the observation path. Guest-level
ptrace debugging is not provided; the ADR accepts that. Core dumps: `imgact_sce` reuses the native
`elf64_coredump` with machine `EM_X86_64` (READ `imgact_sce.c:73-83`), which on arm64 would write
arm64 register notes under an x86-64 header. An Orbis-arm64 core-dump hook writes x86 notes from
the context block (3.5), or core dumps are disabled for translated processes (section 5 table).

### 3.16 Where the code lives, how it is built, and its review

**Owner decision (2026-11-04): no hard fork.**

| Part | Where | What it holds |
|---|---|---|
| x86jit core | upstream, the owner's public repository; pinned | The general engine features S32 needs, all covered by x86jit's differential oracle and fuzzing: 64-bit guest RIPs and exact fault state with probe routines and trap codes (G1); safepoints and asynchronous exits (G2); an embedder TSC callback (G3); MXCSR (G5); `cmpxchg16b` (G9); MMX, x87 and AVX memory forms (G4, G11, G12); the AOT API, meaning position-independent translation, object emission and a cache key (G20); TSO with a real LDAPR/STLR lowering and hardware-TSO detection, and `mfence` as a full barrier (G6); a span above 16 TiB (G15); Cranelift `preserve_frame_pointers` and `is_pic` as options (G16, G20); fork hooks (G18); whole-state lockstep (G19). Task text cites only SDM/APM semantics, never Sony module names, addresses or disassembly |
| `orbis-xlate` | new, private, orbkit-dev | The XI client (gate, upcall, dispatcher, no-descriptor runtime); the reference CPUID profile as data (G7); the virtual TSC; the Sony AOT cache policy and its builder; Sony-specific static discovery (G21); Sony-module conformance tests. Sony-derived data never reaches x86jit's public repository. The `orbis-gaps` scanner is not part of it: it names Sony modules, so it stays in the private store and never lives in a repository with a public remote (OpenProspero may get a public mirror, CLAUDE.md "Git") |
| x86jit mirror | orbkit-dev Forgejo | Short-lived S32 branches, merged upstream. They hold no Sony-derived content, since everything on them is meant to go upstream |
| x86jit pin | `tools/pins` | One exact x86jit commit. The build refuses any other commit, as it does for FreeBSD and QEMU (`13-environments-build.md:10`) |
| use-case optimisations | cargo features in the same core | For example, compiling out lift paths that Jaguar lacks (AVX2, AVX-512). A fork happens only if an optimisation truly conflicts with the core's generality, and then through an ADR |

**Where `orbis-xlate` sits (proposal).** Inside the OpenProspero repository, as `runtime/orbis-xlate/`,
not as a separate repository:

- XI's C header and its Rust mirror then change in one commit, under one gate run (rule 4);
- no pin is needed between two private repositories;
- OpenProspero is already a private orbkit-dev repository (CLAUDE.md, "Git").

A separate repository is the alternative. It is a new moving part (a second pin, and XI versioned
across repositories) and needs ADR-018's justification (ADR-010). The owner decides in ADR-018. The
code is ours, so it is under ADR-007 BSD; x86jit stays MIT/Apache, which is the owner's call under
ADR-007.

**Order.** ADR and M0 come first (`op-xe1.18`'s rule). No crate, repository or mirror is created
before ADR-018 is accepted. Until then the M0 tools stay in the private store, and the spike
prototype stays on `spike/s32-arm64-x86jit`.

**Where modified x86jit lives before ADR-018 (round 4, supervisor decision).**

- Prototype x86jit changes (G1, G14, G15, the M0.3(3) variants) live on the local branch
  `spike/orbis-sony-gaps` in the `x86jit-orbis-gaps` worktree. That branch is never pushed; its
  origin is the public GitHub repository.
- `spike/s32-arm64-x86jit` refers to it by path (a cargo path dependency). Each milestone report
  records the x86jit commit it ran.
- The branch holds only SDM/APM-level changes and no Sony-derived content.
- Upstreaming starts when ADR-018 is accepted. Plain bugs are the exception: defects that are
  wrong for every embedder, such as the fence lift (G6), go upstream whenever the owner chooses,
  before ADR-018, with SDM-only text.

**Clean-room hygiene of the scan (resolved 2026-11-04).** The supervisor moved the scanner source to
the private store (`s32-orbis-gaps/tool-src/`) and deleted `scratch/` from the x86jit worktree,
which is now clean (MEASURED: `git status --porcelain` empty; no `scratch/`). Earlier steps had moved
the results README and the six `/private/tmp/s32-isa` copies, including `full-bytes` with raw
encodings, into the private store. The scanner never lives in a repository with a public remote.
Its README still shows the old `scratch/` path (READ `tool-src/README.md`); that is harmless.

Remaining before M0.7 (M0.0): the scanner takes an allow-list of system paths, skips `PPSA*` as
well as `CUSA*`, and refuses kernel and secure images explicitly. It also flags lift arms that emit
no IR, so that "lifted" stops hiding no-ops: prefetch (READ `lift/mod.rs:937-938`), `ldmxcsr`
(`:1126`), the fences (`:1147`) and `emms` (`:1362`). The scanner builds against the worktree's
`x86jit-core`, which will carry prototype changes, so every scan records that commit.

**Review cost (owner decision).** MEASURED (`find src -name '*.rs' | xargs cat | wc -l`):
`x86jit-core` 38,517 lines, `x86jit-cranelift` 13,545, plus 22,365 lines in `x86jit-tests/tests`.
Dependencies: `iced-x86` 1.21, `cranelift`/`cranelift-jit`/`cranelift-module`/`cranelift-native`
0.115, `memmap2` 0.9 (READ `x86jit/Cargo.toml:18-27`). The README calls it "Early-stage — not
production quality" (READ `README.md:7`). An ADR-008-style line-by-line review of about 52,000 lines
would take months (ASSUMED) and is not in any time box. The owner chooses in ADR-018:

- **(A) pinned external dependency.** x86jit keeps its own oracle CI (native == interpreter == JIT
  on x86 hosts). OpenProspero reviews only `orbis-xlate` and the kernel side, and adds Sony-path
  conformance tests. Recommended; it matches the owner's upstream-plus-pin decision. Round 4
  narrows what that oracle proves (READ):
  - x86jit's CI runs only on manual trigger (`.github/workflows/ci.yml:1-21`, `workflow_dispatch`);
  - its aarch64 leg has no real-CPU oracle: interpreter == JIT and interpreter == Unicorn only
    (`ci.yml:10-13`);
  - MXCSR's sticky flags and the x87 tag word are not compared (`README.md:57-60`);
  - no oracle sees a silent no-op (the fences) or multi-thread ordering.

  So (A) also needs: an arm64 run of x86jit's suite at every pin bump, in the FreeBSD arm64 guest
  (gate strategy, section 6); a rule 6 audit of approximate and no-op lifts (prefetch, `ldmxcsr`,
  `stmxcsr`'s constant, the fences, `emms`, the constant `rdtsc`); and OpenProspero's conformance
  set as the gating oracle.
- **(B) full review** before target code depends on it.

**Image.** The translator is a static arm64 ELF linked at a fixed base above the floor, which
`imgact_sce` maps like a static executable. That avoids both rtld and a self-relocating static PIE.
Translator ASLR is given up; security is not a goal here. M0.4 tests exactly this artifact (round 3):

- x86jit builds its JIT with `cranelift_module::default_libcall_names()` (READ
  `x86jit-cranelift/src/lib.rs:2271`). Libcalls it does not register explicitly fall back to
  cranelift-jit's `dlsym` lookup, which likely fails in a static binary (ASSUMED).
- AOT object emission (3.17) resolves libcalls through the loader's own table instead.

**Build, all new:**

- an arm64 `buildworld`, which is also the translator's sysroot;
- `buildkernel` for arm64 with `COMPAT_FREEBSD10` added (`std.arm64` lacks it; the Orbis table uses
  it for 42, 434 and 435, READ `syscalls.master:223,1120,1126`);
- a UEFI image with edk2-aarch64 firmware. That is not a new pin: QEMU ships it at the pin as
  `pc-bios/edk2-aarch64-code.fd.bz2` (MEASURED by the round-4 review; not re-checked here);
- a QEMU build with `aarch64-softmmu`, the kick patch and the EnTSO patch (P1, section 6);
- a cargo cross-build of `orbis-xlate` with vendored crates, a pinned rustc and the x86jit pin in
  `tools/pins`, and reproducible output. `aarch64-unknown-freebsd` and `x86_64-unknown-freebsd` are
  listed by `rustup target list` (MEASURED, rustc 1.98.1), not installed;
- the translation image, built after the firmware intake (op-mol.1) onto the VM-local cache disk,
  not at image build (3.17).

**Unproven:**

- `cranelift-jit` instruction-cache coherence on FreeBSD/aarch64; x86jit's aarch64 CI is Linux only
  (READ `.github/workflows/ci.yml:36-37`);
- **cross-thread code publication (round 4).** Code that the background worker compiles and other
  threads run needs an instruction sync on the executing cores; on Linux that is `membarrier`
  SYNC_CORE, through `wasmtime-jit-icache-coherence` 28.0.1 (READ `x86jit/Cargo.lock:745-746`).
  FreeBSD has `membarrier(2)` (ASSUMED, since 14.1); the native-table copy must allow it, and M0.4
  checks the crate's FreeBSD path, whose source was not read here (G16);
- the fault upcall, the landing pads and the probe routines, which are S32's to write. x86jit core
  and cranelift contain no `sigaction`; `codemap.rs:1-6` and `control.rs:7` only describe the
  embedder's guarded run.

### 3.17 AOT hybrid (owner decision, 2026-11-04)

**Decision (OWNER).**

- Sony system libraries and executables are translated ahead of time, once per firmware version.
- Titles are translated at run time.
- The JIT stays as the fallback, for code that static discovery misses and for code generated at
  run time.

The owner's reasons:

- no per-process compile of cold system code in about 30 processes (G10);
- translated code shared read-only across processes, which saves RSS;
- precise-fault metadata computed offline (G1).

Rosetta 2 works the same way (sub-investigation). The semantic gaps are unchanged by AOT: signals and
safepoints, TSO, MXCSR, `cmpxchg16b`, `rdtsc` and XI.

**What x86jit already has.** An AOT execution plan exists (doc-17, `backlog/docs/design/aot-plan.md`,
"not started"; READ).

- Its first step is in the code: relocation-free codegen, with helper calls through `call_indirect`
  (READ `codegen/mod.rs:44-48`, `lib.rs:2500-2504`).
- The plan keys a per-block cache on an IR hash, and "a hit still pays lift" (`aot-plan.md:75-81`).
- It leaves guest RIP constants and return addresses baked, so a unit is "valid only for identical
  guest load addresses" (`:67-69`).
- x86jit deferred the cache because "a cache that is wrong once is worse than no cache" (READ
  `backlog/docs/deferred.md:169-173`).

S32 needs more than that plan:

| Need | Why | Where |
|---|---|---|
| **Position-independent translation**: every guest RIP the code materialises is module base + offset, read from a per-module base slot. That covers return addresses pushed by `call`, RIP-relative addresses and block identities | Sony modules load at per-process addresses; one translation must serve every process | x86jit (G20) |
| **Object emission and a loader**: units with an entry table, a symbol table and relocations for helpers, libcalls and per-process slots | the image is mapped, not compiled; libcalls never go through `dlsym` (G16) | x86jit API (G20); loader in `orbis-xlate` |
| **Cache key and verification**. Key: the module file's SHA-256 ⊕ the x86jit pin ⊕ codegen flags (host ISA target, ordering tier, guest CPU profile) ⊕ the XI version. The SHA-256 is the one ADR-012's manifest records (decision 2); the store holds it in `MANIFEST.tsv`. At bind time the translator also checks a hash of the loaded RX bytes. A mismatch means JIT, never a wrong translation | x86jit's own warning above | key API in x86jit; policy in `orbis-xlate` |
| **Static code discovery beyond the FDE ranges** | MEASURED (scan `summary.md`, corpus table): FDE ranges cover 48.74 % of the 687 MB of R-X bytes in the 543 modules; recursive descent outside them adds 0.35 %; 40.04 % stays unclaimed (`.rodata`, padding, unreached code). Code reached only through vtables or function-pointer tables is not found. Seven Mono AOT assemblies and `libScePrecompiledShaders` have no FDE at all ("Modules with no FDE coverage") | generic ELF discovery upstream; Sony heuristics (Mono constant pools, inline jump tables) in `orbis-xlate` (G21) |
| **JIT fallback** | a guest RIP with no entry in the image is a miss, translated by the JIT as today | unchanged |
| **Offline fault metadata** | each AOT site carries its guest offset and register flush map, found by binary search without a lock (3.6) | x86jit (G1, G20) |
| **Kernel-written x86 code** | the resolver stub and the PLT thunks are written per process at run time and run only for unbound imports (3.10) | none: JIT fallback |

**Correct by construction (ASSUMED design).**

- A unit translates the bytes at its entry address and is entered only through the module's entry
  table. So a wrong discovery (data decoded as code) is never executed, and a jump into the middle
  of a unit is a miss.
- A write to a covered page disables the module's entries in that process (3.10). Relocations never
  write module text (`04-loader-dynlib.md:57-58`).
- A test mode runs AOT and JIT in lockstep on the same blocks (G19).

**The translation image.**

- One file per firmware version and host target. `imgact_sce` maps it read-only and executable above
  the floor (3.2), and every Sony process shares it through the page cache.
- The module feed in the XI process block (dynlib load and unload, with module identity, base and
  segments) tells the translator which unit table to bind at which base.
- One file keeps the kernel side small: no per-module kernel work and no descriptors (3.4).

**Where it is built, and its status (OWNER).** The image is derived from decrypted Sony userspace:

- it is built locally from the owner's own firmware, inside the VM, by an `orbis-xlate` tool that
  runs after the archive intake and manifest check (ADR-012 discovery and install). That intake
  does not exist yet (op-mol.1), and a builder run at install contradicts ADR-012 decision 1 ("no
  separate import tool", READ `ADR-012:19`), so ADR-018 amends decision 1 explicitly;
- it is stored on a separate writable VM-local cache disk, outside the firmware manifest, because
  the firmware trees are read-only UFS images (round 4; 3.2);
- it is never committed, never part of the system image and never distributed.

The precedents are ADR-000 (no Sony binaries in the repository), ADR-012 decisions 4 and 5 (reports,
never binaries; firmware on its own disk) and the ADR-016 amendment of 2026-11-03 (the owner's own
content is processed only inside the VM). ADR-018 states it explicitly.

Titles: their static code (eboot, bundled prx) can be translated at install time the same way, as
owner content kept VM-local; only runtime-generated code then needs the JIT. Our tools never inspect
title code; the translator only translates it.

**Consequences across this note:**

- 3.2: exec maps the image;
- 3.6 and G1: fault metadata is offline for AOT code;
- 3.9: the RFMEM child runs AOT code only;
- 3.10: a write to a covered page disables AOT for that module;
- 3.15: AOT code is symbolised offline.
- **G10.** The cold-code compile cost moves offline for system modules. It remains for titles not
  translated at install, for discovery misses and for runtime-generated code. Steady-state code
  quality is unchanged, unless the offline compiler uses whole-function units and the "speed" opt
  level, which offline compile time allows (an ASSUMED gain, measured in M10).

**First estimate (ASSUMED; M0.8 measures it).** There are 87.5 M code instructions. Assume 5 to 8
instructions per block and x86jit's 0.131 ms per block compile (Zen 4, READ
`unemups4/crates/cpu/src/guest_vm.rs:89-90`). Then 11 to 17 M blocks take 24 to 38 CPU-minutes, a
few minutes when spread over the M5 Pro's cores. M0.2(b) measures the dynamic coverage of discovery.

**Size has no bound yet (round 4).** Every guest access gets its own out-of-line fault block (READ
`codegen/mod.rs:2462-2497`), and x86jit's README reports about 8 KiB and 1.3 executable mappings
per re-translated block (READ `README.md:126-128`, task-352). At 40–100 B of arm64 code per guest
instruction (ASSUMED), all 87.5 M instructions give 3.5–9 GB, plus G1 metadata per access. That is
large next to the `MEM=4G` S24 VM and any cache disk. So:

- M0.8 reports bytes per guest instruction first, against a size threshold the owner sets;
- AOT covers the system code that M0.2(b) sees executing, plus what static discovery reaches from
  it, not all 543 modules (WebKit, WebRtc, Razor and the PS2 emulator rarely load). The JIT takes
  the rest;
- the image counts in the footprint budget: touched pages once in RSS, the file against the cache
  disk.

## 4. x86jit gaps

### Method

- **(a) CFG-aware lift scan `orbis-gaps`** (MEASURED). Every instruction of the 543 unique PS4 11.00
  userspace modules goes through the real `x86jit_core::lift::lift_one` in Long64 mode.
  - Code is found through `.eh_frame` ranges; inline jump tables and Mono constant pools are
    skipped; each function's control flow is walked.
  - Result: 87,458,704 instructions; 2,299 rejected, 2,142 of them reachable through the CFG (scan
    `summary.md`).
  - Limits: occurrences, not executions; runtime-generated code is invisible; "lifted" does not mean
    correct; titles and PS5 not scanned.
  - Output lives in the private store only. The tool's hygiene is in 3.16.
- **(b) Linear-sweep census** with `llvm-objdump`, used only for instructions that lift with wrong
  semantics; upper bounds. Its `clc`/`stc`/`cmc` counts were data noise; the CFG scan finds `cmc` 8,
  `clc` 2, `stc` 1.
- **(c) Reading** the x86jit code and backlog, and unemups4 and unemulinux as reference for what is
  exercised.
- **(d) Dynamic profile:** not done; M0.2.

### What Celeste on unemups4 has and has not exercised

| Exercised (gaps here are lower risk) | Not exercised (main unknowns) |
|---|---|
| Sony-compiled title code, Mono AOT, FMOD, the title's packaged `libc.prx` and `libSceFios2.prx` (READ `task-29`:55,64,77, `status.md:11`) | the original libkernel (HLE replaces it; imports become `mov eax,id; syscall; ret` stubs, READ `architecture.md:34`) |
| many threads, one `Vcpu` each, TLS through FS base (READ `architecture.md:34`) | signals, the Mono NRE context edit, 632/634 (none delivered, READ `libkernel/mod.rs:707-717`) |
| x87 and SIMD-heavy game code; missing lifts were found at run time and added (`status.md:157-158`) | faults as signals: every `UnknownInstruction`, `UnmappedMemory` or `Exception` exit is fatal (READ `exec.rs:597-612`) |
| background tier-up and superblocks; compile cost and throughput measured on Zen 4 (task-227) | memory ordering on an ARM host, and `mfence` as a real barrier on any host (G6); any performance on Apple Silicon |
| runtime code, if any, in one RWX view, with SMC tracked by guest VA | dual-mapped JIT memory (no 533/534 handler) and enforced page protections (one RWX arena, `mprotect` a no-op: `mman.rs:72`, `guest_vm.rs:320-324`) |
| | SysCore, ShellCore, ShellUI and the statically linked daemons |

The packaged `libc.prx` is ASSUMED comparable to firmware `libc.sprx`. The libc gaps below (G9, G11)
are therefore off Celeste's path but not proven off the system processes' paths.

### Core modules (MEASURED, scan `modules.csv`)

| Module | Code instructions | Rejected | What |
|---|---:|---:|---|
| `SceSysCore.elf` | 145,079 | 0 | |
| `libmonosgen-2.0.sprx` | 637,008 | 0 | |
| `libkernel.sprx` (also `_sys`, `_web`) | 58,170 | 22 | `pxor mm` 16, `mov m,sreg` 2, `pushfq` 2, `popfq` 1, `iretq` 1 |
| `libc.sprx` | 210,523 | 102 | x87 `fcmov*` 70, `vperm2f128` 8, `cmpxchg16b` 6, `fprem1` 6, … |
| `libSceLibcInternal.sprx` | 223,152 | 149 | `cmpxchg16b` 51, `fcmov*` 72, `vperm2f128` 8, `cmc` 2, … |
| `mini-syscore.elf` | 102,434 | 16 | `pxor mm` 8, x87 7, `iretq` 1 |
| `safemode.elf` | 553,496 | 29 | `vperm2f128` 9, `pxor mm` 8, x87 8, … |
| `SceSysAvControl.elf` | 143,253 | 25 | `pxor mm` 8, `vperm2f128` 8, x87 8, `iretq` 1 |
| `SceShellCore.elf` | 3,607,665 | 25 | `vperm2f128` 19, `prefetch` 2, … |
| ShellUI `eboot.bin` | 2,031,525 | 173 | `extrq` 96, `rdtscp` 25, AVX shift by memory count 43, `vlddqu` 6 |
| `GnmCompositor.elf` | 43,879 | 1 | `rdtscp` |

### Ranked gap list

**How it is ranked.** By risk: severity, weighted by whether Celeste on unemups4 exercised the area,
then by the first milestone the gap blocks. The owner's fact that x86jit runs Celeste puts gaps on
title paths lower. Gaps in system modules and at the kernel interface rank higher.

**Columns.**

- Gap numbers are kept from earlier revisions, so the list is not in numeric order.
- "Celeste": yes (exercised, lower risk), no (never run on x86jit), or n/a.
- "Where" follows the owner's code split (3.16): **up** is x86jit upstream, **ox** is `orbis-xlate`.
- Milestones are those of section 6. Fix sizes are ASSUMED.

| Rank | # | Gap | Evidence | Blocks | Celeste | Severity | Where | Fix |
|---|---|---|---|---|---|---|---|---|
| 1 | G1 | **Exact guest state at host faults, in every tier, without `longjmp`** | The CodeMap stores guest RIPs as `u32` (READ `codemap.rs:42,118-133`, `control.rs:7-12`: task-351), but Sony modules load from 0x800000000. GPRs can be stale in region mode. All 42 guest accesses are `MemFlags::trusted()` (`codegen/mod.rs:2548,2566`): no trap site, removable unused loads, and legacy-SSE folding on x86 hosts (PLAUSIBLE, 3.6). Faults in the interpreter (`memory.rs:1283-1292`), helpers (`x87.rs:38-44`) and the lifter (`:1300-1306`) are host faults inside Rust. The tiers disagree on fault addresses (task-347) and commit half results (task-336). Round 4: region GPRs are SSA variables with no shown recovery at a host trap (`codegen/mod.rs:322-335,3805-3811`; M0.9), and dead-flag elision leaves RFLAGS stale at a fault inside a block (`lift/mod.rs:778-784,867-897`; 3.6). `CodeMap::lookup` scans linearly inside the handler. unemulinux's recovery longjmps (3.6) | M1t (first fault, enforced protections), M3t, M6t (Mono NRE) | no | CRITICAL | up (probe routines, landing pads, trap codes, 64-bit metadata, flags live at faulting ops); ox (handler) | large; M0.9 picks the region strategy |
| 2 | G2 | **No asynchronous exit or safepoint** | compiled code checks only `has_dirty_code` and fuel (READ `vm.rs:1191-1205`); nothing another thread sets makes it exit; IRQ injection is real-mode only. 632 must stop a spinning thread in about 1 ms | M3t (signals, suspend), M6t (Mono stop-the-world) | no | CRITICAL | up | medium (exit flag at chain edges and back-edges, plus a register flush) |
| 3 | G10 | **Throughput, cold-code cost and footprint** | JIT ~20× native on a tight loop, interpreter 40–250× (READ `x86jit/README.md:94-98`). Celeste on Zen 4: about 30 host instructions per guest instruction, 130–150 MIPS (task-227:161-165,190-215). Block compile about 0.131 ms, region about 3.25 ms (READ `guest_vm.rs:89-90`). Without AOT every Sony process re-translates libkernel, libc and Mono AOT code; one `Mutex<Jit>`, one compile worker. The Amdahl bound (section 6) caps the gain at the user share × r | M0 (go/no-go), C1 (M2t), M5t (boot, RSS), M10 | yes, on x86 | CRITICAL for H1 | up | large; AOT moves system cold code offline (G20) |
| 4 | G6 | **Memory ordering, and fences lifted as no-ops** | **Fences (round 4, every host):** `mfence`/`lfence`/`sfence` lift to nothing (READ `lift/mod.rs:1146-1147`) against x86jit's spec (`spec.md:850`); `mfence` 1,552 in 55 modules (scan `mnemonics.csv`); Mono relies on it (3.13). A plain bug: upstream before ADR-018. **ARM host:** `Fast` is the default, with no barriers; `AcqRel` is a full barrier per access; the interpreter is always Relaxed (READ `codegen/mod.rs:2546-2569`; `interp/` has no tier handling). The compiler may merge plain loads inside regions (PLAUSIBLE, 3.13). Mitigation: HVF EnTSO, an Apple dependency with an announced Rosetta sunset (ASSUMED, 3.13) | P2 (fence fix), M0.5 (verify), M8a | no (fences wrong there too) | CRITICAL (fences); HIGH for the rest, "verify" if M0.5 works | up (fence fix as a plain bug; LDAPR/STLR, detection); QEMU patch | small (fences); small or medium |
| 5 | G3 | **Time base** | `rdtsc` is lifted as the constant 0x12345678 (READ `lift/mod.rs:1065-1078`). libkernel's process time is `rdtsc` − `kern.proc.ptc` (3.11). `rdtsc` 374 in 20 modules; `rdtscp` not lifted, 31 in 5 (ShellUI 25, GnmCompositor 1). No embedder hook. A 24 MHz host counter gives 41.7 ns steps (3.11) | M2t | no (HLE libkernel) | CRITICAL | up (callback); ox (virtual TSC) | small |
| 6 | G4 | **Original libkernel and daemon context code** | MMX: 1 of 60 encodings lifts. `pxor mm` 88 in 8 modules (all three libkernels, libSceFiber, the static daemons). `pushfq` 8, `popfq` 5, `iretq` 6, `mov m16,sreg` 6, mostly libkernel. These need decisions on the EFLAGS image, selector values and user-mode `iretq` | M2t (libkernel), M3t (static daemons) | no | HIGH | up (lifts); ox (selector and EFLAGS values) | medium |
| 7 | G9 | **`cmpxchg16b` missing although advertised** | the v2 preset advertises CX16 (READ `features.rs:107-118`). 67 in 4 modules (`libSceLibcInternal` 51, `libc` 6); 33 reachable through the CFG. Needs a 128-bit CAS (CASP or LDXP/STXP) | M2t | no | HIGH | up | small–medium |
| 8 | G5 | **MXCSR and ARM FP rules** | `ldmxcsr` is a no-op and `stmxcsr` stores 0x1F80 (READ `lift/mod.rs:1114-1126`); 142 MXCSR loads and stores in 13 modules. The console's 0x9fc0 changes `strtod` (`06-processes-threads.md:50-57`). Also the NaN, min/max and conversion rules, and FPCR switching (3.12). Round 4: the mode must hold in every tier, interpreter and helpers included, and float folding must respect it (3.12) | M2t, M8a (FPCR) | partly | HIGH | up | medium |
| 9 | G11 | **x87 gaps and lifted-but-wrong forms** | rejected: 246 in 29 modules (`fcmovcc` 196, `fsqrt` 23, `fprem1` 12, `fscale` 11, `fxtract`, `frndint`) in libc, libSceLibcInternal, the static daemons and Mono AOT `Math.Sqrt`. Lifted but wrong: next table | M2t, M3t, M6t | partly (`fnstenv` hit and lifted) | HIGH | up | medium |
| 10 | G7 | **CPU identity** | CPUID is a hardcoded GenuineIntel Haswell (READ `interp/mod.rs:5789-5817`); there is no SSE4A feature bit (`features.rs:17-55`); `stable()` advertises AVX2 (`features.rs:162-175`). The translator must serve the amd64 reference CPUID (EPYC-Rome-v1 with retail leaf 1, chapter 13 "CPU", `09-graphics.md:259-260`), recorded once as data. That profile advertises ADX, RDRAND, AVX2 and SSE4A, so ADX (263), the AVX2 memory forms (8, libSceWebRtc) and `rdrand` (5) must lift | M2t | partly (v2 preset) | HIGH | up (CPUID hook, SSE4A bit); ox (profile data) | small + small lifts |
| 11 | G20 | **AOT: position-independent translation, object emission, loader, cache key** (new, owner decision) | doc-17 is not started; it leaves RIPs baked (`aot-plan.md:67-69`) and keys per block on an IR hash (`:75-81`). Its first step, relocation-free helper calls, is done (`codegen/mod.rs:44-48`). x86jit's own warning about wrong caches (`deferred.md:169-173`). `is_pic=false` (`lib.rs:2226`). Size is unbounded: one fault block per access, ASSUMED 3.5–9 GB for all modules (3.17) | M0.8 (cost), M5t (boot, RSS, the RFMEM child) | n/a | HIGH for H1(c) | up (API); ox (policy, loader, builder) | large |
| 12 | G21 | **Static code discovery beyond FDE ranges** (new) | FDE ranges cover 48.74 % of R-X bytes; recursive descent adds 0.35 %; 40.04 % is unclaimed. 8 modules have no FDEs (7 Mono AOT assemblies, `libScePrecompiledShaders`). Code reached only through vtables is not found (scan `summary.md`) | M0.8, M5t | n/a | MEDIUM | up (generic ELF); ox (Sony heuristics) | medium |
| 13 | G8 | **SMC: aliases, kernel writes, leak** | The code bitmap is keyed by guest VA (`memory.rs:517-530`), so the RW view of 533/534 never invalidates the RX view, and kernel writes bypass the barrier (only `note_write`). Nothing reclaims dropped translations: about 8 KiB per patch, ending in a panic (task-352). `Vm::unmap` untags a shared code page while a translation on it survives (task-349: the 594/595 reload case). SMC watch/mark ordering is unproven on aarch64 (task-353). Same-block SMC is seen one block late (README:129) | M5t (flush and dmem ring); M6t if the Mono trigger fires (3.10) | no (single RWX view only) | HIGH, later | up | medium–large |
| 14 | G15 | **Span cap** | 16 TiB, because the store watermark is packed into one `u64` (READ `memory.rs:325-337`); W = 2^47 needs 128 TiB (3.3) | M1t | n/a | MEDIUM | up | small–medium (seqlock'd or 128-bit range) |
| 15 | G18 | **No embedding hooks for fork** | the compile worker is a `std::thread` started lazily (READ `x86jit-cranelift/src/lib.rs:2359-2369`); after a copying fork it no longer exists in the child, and x86jit has no API to reset it or its queues | M3t | no | MEDIUM | up | small |
| 16 | G13 | **#GP and fetch semantics** | a non-canonical address reports `UnmappedMemory`, not #GP; there is no #GP for a misaligned legacy SSE `m128` (FreeBSD raises SIGBUS, `s19-sse4a-tcg.md`); `Prot` is advisory (README:116, task-330); fetch has no NX check (3.10) | M2t, M3t | no | MEDIUM | up | small |
| 17 | G19 | **No whole-state lockstep** | only an env-gated vector-instruction trace for native replay (READ `lockstep.rs:1-18`). Interpreter-against-JIT and AOT-against-JIT comparison per block is needed as an arm64 observation tool and as the AOT test mode (3.15, 3.17) | M3t | n/a | MEDIUM | up | medium |
| 18 | G12 | **AVX/SSE memory forms and SSE4A** | AVX memory-operand forms: 904 in 57 modules (`vperm2f128 m256` 646 in 37, of which ShellCore 19; shift count from `m128` 52, of which ShellUI 43; `vpshuflw` 91; `vpermilps` 39; `vpabsd` 39; `vptest`, `vpalignr`, `vlddqu` 6). `vpblendw xmm0,xmm0,[m]` 92 in 26 modules, rejected on purpose (READ `lift/vector.rs:2441-2461`). `pmaddwd m128` 308 (WebKit). SSE4A 161 in 7 modules (`extrq` 131, `movntsd` 16, `insertq` 14; scan `features.csv`, `mnemonics.csv`), 96 `extrq` in ShellUI | M5t (ShellCore), M6t (ShellUI) | partly (same class fixed for Celeste) | MEDIUM | up | medium, mechanical |
| 19 | G14 | **An unliftable instruction fails the whole block** | an invalid opcode and a lifter gap produce the same exit (`lift/mod.rs:250-297`), so the translator cannot decide when to raise SIGILL. Stopgap: `step_instruction` up to the address, then emulate | M1t | n/a | MEDIUM | up | small |
| 20 | G16 | **Host toolchain and the real artifact** | `aarch64-unknown-freebsd` is listed but not installed; `cranelift-jit` icache coherence on FreeBSD is untested; libcalls resolve through `dlsym` (`lib.rs:2271`), which a static fixed-base binary may lack (3.16); aarch64 CI is Linux only. Round 4: cross-thread code publication needs `membarrier` SYNC_CORE or the FreeBSD equivalent (3.16); `preserve_frame_pointers` is never set and `is_pic` is false (`lib.rs:2223-2245`) | M0.4 | n/a | MEDIUM | up; ox (static build) | small–medium |
| 21 | G17 | **Locked-op corners** | a misaligned locked RMW is not atomic; `lock adc`/`sbb` rejected (1 instance) | — | n/a | LOW | up | small |
| 22 | G22 | **CPUID-gated, privileged and debug-only forms** (round 4) | MEASURED (scan `unsupported_forms.csv`, `modules.csv`, `mnemonics.csv`): XOP `vprotq` 32 in `libmono-btls-shared`; EVEX (AVX-512) 12 in `libSceWebRtc` (NPXS21002); `rdpmc` 5 and `movntsd` 16 in `libSceRazorCpu`, a profiler library (ASSUMED debug-only). Three classes. (1) XOP and EVEX are CPUID-gated: the reference CPU has neither (ASSUMED from EPYC-Rome-v1), so these paths must not run, and if reached must fault as on that CPU (SIGILL conformance). (2) `rdpmc` faults in user mode unless CR4.PCE is set (ASSUMED, SDM), so it must fault as on the amd64 kernel. (3) `movntsd` is SSE4A, which the reference profile advertises (G7), so on that CPU it executes and does not fault. Only the debug-only argument removes it from the headline. If it is reached, it must lift under G12, whose SSE4A 161 already counts these 16. Without the 65: 2,234 rejected instructions in 101 modules, a figure that rests on the debug-only argument for `libSceRazorCpu` | M2t (fault conformance); G12's milestones for `movntsd` if reached | n/a | LOW | up (G14's invalid-opcode exit; the `movntsd` lift in G12); ox (profile data, G7) | small |

**Lifted but wrong** (MEASURED counts from scan `mnemonics.csv`; defects READ in `x86jit/README.md`
and the backlog):

| Form | Count | x86jit defect |
|---|---:|---|
| `fstp` | 4,061 in 34 modules | task-340: `fst`/`fstp` to m32/m64 ignore RC, never set PE, double-round |
| `fst` | 32 in 22 | task-340 |
| `fisttp` / `fistp` | 93 in 28 / 4 in 2 | task-339: stores 0 instead of the integer indefinite, no IE |
| `fnstenv` | 33 in 5 | task-341: leaves a masked `#MF` armed |
| `emms` | 13 in 9 | MMX/x87 aliasing is unmodelled while MMX is missing |
| `ldmxcsr`/`stmxcsr` and VEX forms | 142 in 13 | G5 |
| `mfence` / `lfence` / `sfence` | 1,552 in 55 / 45 in 1 / 38 in 17 | lifted as no-ops (`lift/mod.rs:1147`); `mfence` must be a full barrier on every host (G6, round 4) |

`fprem` does not occur (only `fprem1`, 12), so task-342 does not matter here.

### What is ready (READ, sub-report and README)

- **Integer and bit manipulation:** the full scalar integer set; BMI1, LZCNT, POPCNT, MOVBE, CRC32.
- **Vector:** SSE through SSE4.2 and SSSE3 register forms; most AVX; F16C; AES-NI; PCLMUL; `fxsave`.
- **x87:** true 80-bit arithmetic.
- **Exits:** `syscall` exits with RCX/R11 latched; synchronous exits are precise for RIP and GPRs.
  Not for RFLAGS at a fault inside a block, because of dead-flag elision (G1, round 4).
- **State and threads:** one `Vcpu` per thread over a shared `Vm`; a tested protocol for code that
  another thread modifies; identity mapping; SMC tracked at 4 KiB, below the 16 KiB Sony page.
- **Not ready, although "lifted":** the fences (G6) and the other lift arms that emit no IR (3.16).

## 5. OpenProspero amd64 coupling

MEASURED at `8ddab5b6` unless marked.

- **Size:** `kernel/sys/compat` has 139 C/H files and 55,272 lines. Inline assembly: 0.
- **x86 machine headers:** 6 files include them: `orbis_signal.c`, `orbis_sysvec.c`,
  `sce_dynlib_bind.c`, `sce_priv.c` (`sysarch.h`), `sce_thread_suspend.c`, `opgpu.c` (`cpufunc.h`).
- **Trapframe fields** (`tf_*`, `td_frame`): 26 lines in 4 files (`orbis_signal.c` 21,
  `orbis_sysvec.c` 3, `sce_dynlib_bind.c` 1, `sce_thread_suspend.c` 1).
- **x86 context layouts:** `sce_signal_context.h` (123 lines), `sce_thread_context.h` (55). They stay
  kernel-only (3.0).
- **User VA limits:** 14 lines in 5 files (3.3), plus `sce_mincore.c:44` and the `RLIMIT_DATA`
  placement in `sce_dmem.c:1276-1283`.
- **amd64-only symbols:** `elf64_freebsd_sysvec_la48`/`la57` (`orbis_sysvec.c:54-56,268-269`);
  `rdtsc`/`tsc_freq` (12 lines in `opgpu.c`); `get_fpcontext`/`set_fpcontext`, pcb,
  `EFL_SECURE`/`CS_SECURE` (`orbis_signal.c`).
- **Layout asserts:** 41 (26 + 11 + 4), all on MI LP64 types. They check arm64 only once they are
  compiled for arm64, which the gate's cross-build does (section 6).
- **Kernel configuration:** `OPENPROSPERO` uses `include GENERIC` and is arch-neutral, but
  `COMPAT_FREEBSD10` must be added on arm64 (3.16).

**Non-layout amd64 assumptions** (to settle in M7a):

- **`char` signedness.** `char` is signed on amd64 and unsigned on arm64. M7a decides between an
  audit of `kernel/sys/compat` (comparisons and conversions of `char`) and building `orbis.ko` with
  `-fsigned-char`; the audit is preferred, because MI headers are shared with the kernel.
- **Unaligned atomics.** On amd64 the kernel's `casueword`/`fueword` on a misaligned user address
  work; on arm64 exclusive and atomic accesses need alignment (ASSUMED: they fault, giving EFAULT).
  Sony umtx and similar words are aligned by convention; the differential tests show whether any
  call passes a misaligned one.
- **`struct reg`, ptrace and core notes** are arm64 for translated processes (3.15).
- **Memory ordering** of the kernel's own shared-memory paths (3.13).

**Existing files that change (H2's list):** about 20.

| File(s) | Change | Section |
|---|---|---|
| `orbis_sysvec.c` | MD split: arm64 sysvec base; fetch hook with three tag classes (also on amd64 for translated processes); restart rule; `sv_setregs` wrapper (TBI off); guest shared page; native-table copy; `sv_ontdexit` XI teardown | 3.1–3.4 |
| `orbis_signal.c` | frame building and 417 parsing read guest state from the XI block when translated; arm64 `sv_sendsig` enters the upcall; shadow dispositions | 3.6 |
| new XI file(s) and one C header | control call, process and thread blocks, upcall frame, invalidation ring | 3.0 |
| `imgact_sce.c` | translator and image mapping, host stack, two auxv vectors; core dumps of translated processes write x86 notes from the context block, or are disabled (today `elf64_coredump` with `EM_X86_64`, READ `imgact_sce.c:73-83`) | 3.2, 3.15 |
| `sce_dynlib.c`, `sce_image.c`, `sce_dynlib_plt.c`, `sce_dynlib_bind.c`, `sce_mincore.c` | VA limit → W; lazy-bind RIP from the context block | 3.3, 3.5 |
| `sce_dmem.c`, `sce_vm.c`, `sce_vm_query.c` | placement and queries capped at W, upper half hidden, WB instead of WC on arm64, dmem release writes the ring | 3.3, 3.10, 3.14 |
| `sce_thread.c`, `sce_priv.c` | 455 through `THR_PREPARE`/`ADOPT`; 165 FSBASE translator-local | 3.8 |
| `sce_thread_suspend.c`, `sce_thread_context.h` | context from the block; suspend only at a tagged `svc` or safepoint | 3.7 |
| `sce_fork.c` and the 66 adapter | `FORK_PREPARE` for fork, rfork, vfork | 3.9 |
| 53 `sigaltstack` (today NOPROTO), 416 `sigaction` | adapter storing the guest altstack separately; shadow table for trap signals | 3.6 |
| `sce_sysctl.c` | Sony `machdep.tsc_freq` from the virtual TSC | 3.11 |
| `dce_exec.c` | TSC fields from the virtual TSC | 3.11 |
| `opgpu.c` | `sbinuptime()` instead of `rdtsc`/`tsc_freq` | 3.14 |

**Maintenance (MEASURED, `git log` at `8ddab5b6`; round 3).** The table's files are 21 with
`syscalls.master` and `sce_signal_context.h`. They were touched by:

- 108 of the 294 commits since the repository started on 2026-10-16;
- 76 of the 196 commits in the last 14 days;
- 23 of the 57 commits in the last 7 days.

With S32, each such change needs its XI path checked and both execution modes tested (rule 5, risk 5
in section 6). The repository is young, and the rate should fall as the personality settles
(ASSUMED). ADR-018 carries the estimate.

**Unchanged:** dynlib relocation and NID binding; the 16 KiB page contract; the 477 bits; equeue,
umtx, IPMI and the jail; authinfo and fork state (ADR-013); `systrace_orbis`; `contracts/`; the four
FreeBSD patches (all MI files).

**Tests and tools:**

- `tests/orbis/images`: 172 files, 148 `.c`, 49 `*_native*.c` twins. The Orbis images stay x86 and
  become translator conformance tests, first on amd64 (M1t).
- The native `.S` files need arm64 versions: `native_crt.S`, `pad_native_trace.S`, `fork_child.S`,
  `static_exec.S`, `exp_payload.S`. `sce_crt.S` is Orbis and stays x86.
- The test KLDs and the 38 host tests built on amd64 headers need arm64 builds.
- DTrace scripts: 3.15. Build, image and QEMU scripts: 3.16 and section 6.

## 6. Spike plan

### Bead and governance

- **Bead `op-xe1.26`** (spike, P3, open, parent `op-xe1`, `discovered-from: op-xe1.18`). Its
  description carries the CLAUDE.md fields:
  - **Question:** section 1.
  - **Foundations:** F1 differential experiments (`op-5ry.1`; `t1_mxcsr`, `s28_signal_frame` and
    `t2_thread_suspend` are the oracles, and the `kern.proc.ptc` experiment joins them in M2t); F3
    kernel laboratory (`op-5ry.3`: the Orbis test images become conformance tests); S17
    `systrace_orbis` (the differential harness compares its traces); the owner's measurements in
    `op-xe1.18`; x86jit's oracle CI; the `orbis-gaps` scan (private store).
  - **What is known:** sections 3–5.
  - **Hypothesis, method, time box, done-when, failure, feeds:** below.

  The bead differs from this note in more than METHOD and TIME BOX (MEASURED by the round-4 review,
  `bd show`): DONE WHEN says "accepted after M1" (here after M3t); HYPOTHESIS says "halves boot
  time" (here the owner sets the factor); it still says "~40 fps"; its milestone numbers are the
  old ones. The supervisor replaces the whole description with this revision's text.
- **One idea, one bead.** `op-xe1.18` is closed as superseded by `op-xe1.26` (supervisor step).
- **Risk map.** The risk-map row and the bead-identifier row `| S32 | op-xe1.26 |` go into
  `15-risks.md` now, while the spike is open (CLAUDE.md spike workflow step 5), not only at close
  (text at the end of this section; supervisor step).
- **Parent.** If T5 closes while S32 is open, S32 moves to `op-c1b`, as T3's and T4's open children
  did (CLAUDE.md, "Beads layout").
- **Scope.** Orbis (PS4 11.00) on Apple Silicon only. Prospero (T7) is out until M0.7 scans PS5 7.00;
  bare-metal arm64 is out (section 2).
- **Rule** (`op-xe1.18`): no project code before an ADR.
  - M0 is measurement only, with throwaway tools in the private store.
  - M1t–M3t need ADR-018 "proposed".
  - M4 onwards need it "accepted".

**Overall done-when.** M0's numbers are recorded in this note, and the owner's go or no-go is
recorded.

- **On no-go,** the note alone is not enough: a spike ends with a change in an architecture chapter
  or ADR (`15-risks.md:18-19`). Chapter 13 "What we do not do" gains a line ("We do not run an
  arm64 kernel with translated Sony userspace on the Mac", with S32's numbers and reopen trigger),
  the risk row is marked resolved, and the plan B bead of the failing branch is filed. Then the
  spike closes with a reason that names chapter 13.
- **On go,** ADR-018 is proposed. P2 and M1t–M3t then meet their done-when, including C1 and C2, and
  ADR-018 is accepted with the amendments below; the spike closes.

M4 onwards are new target-code beads with review. The prototype stays on `spike/s32-arm64-x86jit`.

### Hypothesis: a per-frame guest-CPU-time budget

Definitions, per frame on the Mac (M5 Pro), for two frames: the S24 UI frame at the setup page and a
Celeste gameplay frame.

- **B = 33.3 ms**, the frame budget at 30 fps. Guest and host work are assumed to overlap (ASSUMED;
  the owner's "TCG caps the Mac at roughly 45 fps" implies it), so the guest's budget is B itself.
- **G_tcg = U_tcg + K_tcg**, the guest time per frame under TCG **on the frame's critical
  path** (round 4). CPU time summed over 8 vCPUs is not frame time. M0.1 follows the
  frame-producing threads (main and render) from flip to flip with DTrace `sched:::on-cpu` and
  `sched:::off-cpu`, and splits their on-CPU time with `profile-997`: U_tcg in Sony userspace,
  libkernel included; K_tcg in the kernel. A wait on another guest thread is charged to that
  thread's U and K, so both are critical-path totals.
- **G_x = U_tcg · r_c + K_hvf + N_svc · t_svc + N_exit · t_exit**, the same path under S32:
  - r is x86jit's cost per user instruction relative to TCG's (M0.3, normalised);
  - **r_c = r × Π (1 + c_i)** adds the costs today's x86jit does not pay (round 4). Each c_i but
    the last is measured in M0.3(3) with an x86jit variant: a trap site on every guest access; flags
    kept live at faulting ops; the GPR strategy M0.9 picks (exact recovery, a GPR flush per access,
    a software permission check, or no regions); exit checks at back-edges and chain edges (G2);
    `mfence` as a full barrier; the FPCR switch at every JIT entry and exit; frame pointers, which
    stay on for `ustack()` (3.15). The last, `AcqRel` instead of `Fast` if EnTSO is unavailable,
    comes from M0.3(2);
  - K_hvf is the kernel's time running natively (ASSUMED ≪ K_tcg);
  - N_svc is the number of guest syscalls per frame (M0.1); t_svc is the gate's round trip,
    including the FP publish (M0.6);
  - N_exit is the number of HVF exits per frame on the path: doorbells and vhost kicks, the virtual
    timer and IPIs (counted in M0.1 from the guest kernel); t_exit is one exit's round trip to QEMU
    userspace (M0.6).

**Amdahl bound.** S32 only moves U from one translator to another, so G_x ≥ U_tcg · r_c. With
U_tcg = 0.8 · G_tcg and r_c = 1, G_x ≥ 0.8 · G_tcg. The deciding numbers are therefore the user share
on the critical path (M0.1) and r_c (M0.3), not the kernel's speed.

**H1, need and gain.** S32 is worth building only if (a) and (b) hold, or (c) alone is decisive for
the owner:

- **(a) Need.** G_tcg > B on a frame the owner cares about, measured with the host GPU cost removed
  (M0.1 with `opgpu vhost --no-draw`, READ `graphics/runtime/src/main.rs:162-165`). The other way to
  meet (a) is the owner raising the target above what TCG reaches.
  - The no-draw run is the "host is fast" case, so it replaces waiting for `op-xe1.18`'s host
    trigger.
  - Measure guest CPU per frame, not fps, because flips may be paced (ASSUMED).
- **(b) Gain.** G_x ≤ 0.5 · G_tcg and G_x ≤ B, with r_c and a correct ordering mode (hardware TSO,
  or `AcqRel` without it). The 0.5 is the owner's framing in `op-xe1.26`; the owner sets the final
  factor.
- **(c) Boot.** Time from VM start to a logged-in home screen, on the Mac with no-draw, falls by a
  factor the owner sets.
  - **Baseline:** a Mac TCG no-draw boot (M0.1). The 15-minute S24 title run with drawing and the
    94 s Legion KVM no-draw boot are not comparable (`13-environments-build.md:85-87`).
  - **Estimate, per process:** for code the AOT image does not cover, Σ (instructions in blocks
    below the tier-up threshold × interpreter cost + compiled blocks × compile cost), plus the
    image's bind cost.
  - TCG's per-block translation is far cheaper than x86jit's 0.131 ms, so without AOT, boot is
    x86jit's worst case.
- **Footprint, per configuration.** The translator's RSS, summed over every Sony process, stays within
  a share of guest memory that the owner sets. It is checked for `MEM=4G` (S24, `tools/qemu/run.sh:35`)
  and for 8 GiB (title runs, `05-memory.md:225`). The shared translation image counts once in RSS,
  and its file size counts against the cache disk (3.17).

On today's numbers (G_tcg ≈ 22 ms for the UI frame with drawing, OWNER), (a) fails for the UI frame.
The open cases are the title frame, the no-draw guest frame and boot.

**H2, feasibility.** The kernel side is XI plus the about 20 files in section 5, all in `sys/compat`
and `sys/dev`. The only change outside them is the QEMU EnTSO patch (ASSUMED). If the shadow
dispositions (3.6) prove leaky, H2 gains one MD hook in arm64 `call_trapsignal` (ADR-011).

### M0: measurement only, trigger-independent

No step waits for a trigger. They run one heavy job at a time; the owner schedules them. Every
number is recorded with its host, OS and the commits of x86jit, unemups4, OpenProspero and QEMU.
Throwaway tools live in the private store. **Order (round 4):** M0.1, M0.10 and M0.2 first; they
need no new toolchain and can stop the spike. Then P1 (below) builds what M0.3–M0.6 need. M0.0
precedes M0.7. M0.9 precedes M0.3(3), which prices the strategy M0.9 picks and its fallbacks.

| Step | What is measured | Done when |
|---|---|---|
| M0.0 | **Scanner safeguards** (3.16). The move to the private store is done (supervisor, 2026-11-04). Remaining: an allow-list of system paths, a `PPSA*` skip, an explicit refusal of kernel and secure images, and a flag for lift arms that emit no IR | done before M0.7 |
| M0.1 | **Guest-only baselines**, Mac, TCG, `opgpu vhost --no-draw`, for the S24 UI frame and a Celeste gameplay frame. The critical path per frame (round 4): on-CPU and off-CPU time of the frame-producing threads between flips (`sched:::on-cpu`/`off-cpu`), split U/K with `profile-997` (`arg0`/`arg1`, `execname`). Guest instructions and guest syscalls per frame, over a short window (a counting plugin; `syscall:orbis`). Events that become HVF exits (N_exit): doorbells and vhost kicks, timer interrupts and IPIs, counted in the guest kernel. Boot to a logged-in home screen, the H1(c) baseline. Number of Sony processes, and their RSS | recorded. **If (a) and (c) both fail, stop here** and close per "If the hypothesis fails" |
| M0.2 | **What executes.** (a) Legion KVM, with the CPUID the translator will serve (EPYC-Rome-v1 plus retail leaf 1, `13-environments-build.md:14`), so the CPUID-dispatched paths match. Attach at exec: `proc:::exec-success` + `stop()` + `dtrace -p`. The S20 mechanism attaches to a process already running (READ `run_s20.py:44-58`) and would miss init code. On that: `pid` probes on the 2,142 CFG-reached rejected sites in SysCore, ShellCore, ShellUI and the daemons; the RFMEM child's path between `rfork` and `execve` (3.9); the Mono code-manager probe across a run with a title launch (533/534 calls, `int 0x41`, RWX `mmap`; 3.10). (b) Mac TCG: a plugin that acts only at translation time and records each translated block's guest range together with its process. That is cheap, unlike a per-instruction plugin, and is ASSUMED not to trip the ShellUI hang check. It gives the executed code per module (AOT coverage and scope) and the unique blocks per process (boot estimate) | recorded: which rejected forms execute in which process; the RFMEM path; whether the Mono path fires; executed-code ranges per module |
| M0.3 | **A/B throughput, normalised (mandatory).** **Where (round 4):** unemups4 and unemulinux run only on Linux: both map guest memory with `MAP_FIXED_NOREPLACE` at a fixed low base (READ `unemups4/crates/cpu/src/hostmem.rs:27-55`, `GUEST_BASE` 0x10000 at `guest_vm.rs:165`; `unemulinux/unemulinux/src/hostmem.rs:57-109`), and macOS reserves the low 4 GiB. So every Mac-side x86jit leg except the x86jit-bench micro-kernels runs in the arm64 Linux VM under HVF (P1); the Legion legs run on the Legion's x86-64 Linux. That VM has no TSO before M0.5: multi-threaded runs use `AcqRel` or `FullTso` until then, and `Fast` runs come after M0.5. `FullTso` hides the fence bug in compiled code and `AcqRel` does not (3.13), so each run records its tier. **(1)** x86jit-bench micro-kernels (READ `x86jit-bench/src/workloads.rs:1-12`) on macOS, single-threaded (ASSUMED portable); a cold-code and a libc-heavy static program under unemulinux in the Linux VM; the same programs in the amd64 guest under TCG, under qemu-user (`qemu-x86_64` in the same VM, which separates TCG's soft-MMU and system cost), and on the Legion, natively and under x86jit. **(2)** Celeste in unemups4: a first aarch64 build, the owner's dump kept VM-local in the Linux VM, ns per guest instruction from `UNEMUPS4_PROFILE`. Headless unemups4 has no frames (READ `unemups4/backlog/docs/commands.md:271-272,293`), so the VM needs a software Vulkan driver (ASSUMED: Mesa lavapipe); if that fails, r comes from (1) alone and the gap is named. unemups4 runs libkernel and Gnm as HLE Rust (READ `architecture.md:32-34`), so G_x ≈ ns per instruction × guest instructions per frame on OpenProspero (M0.1) + the syscall and exit terms. **(3)** Correctness-cost variants on the local x86jit branch (3.16), after M0.9: regions off; a GPR flush before every guest access in regions; a software permission check per access; `X86JIT_NO_FLAG_ELISION` (an upper bound for live flags); trap sites on guest accesses; a back-edge exit check; `mfence` as a full barrier; `preserve_frame_pointers`; an FPCR switch per entry and exit. Each gives one c_i of r_c. The three GPR variants price the fallbacks of 3.6; if M0.9 finds an exact recovery, its prototype gives that strategy's c_i on the same runs. The `AcqRel` c_i comes from (2) | r, each c_i, r_c and the projected G_x recorded |
| M0.4 | **The real artifact** in a FreeBSD arm64 guest under HVF whose kernel is built from the pinned stable/15 tree (P1), not a release image. x86jit-bench as a static fixed-base arm64 ELF, with libcalls registered explicitly and icache maintenance (3.16); x86jit's own suite in the guest; `CNTFRQ_EL0` read; `membarrier` and the icache crate's FreeBSD path checked (G16). The pinned QEMU passes SME through to HVF guests (READ by the round-4 review, `target/arm/hvf/hvf.c:569-642,928`; not re-read here); whether that, the timers, GICv3 and IPA size suit FreeBSD is OPEN | boots with 8 vCPUs (SMP), working timers and virtio; the suite runs; or the blocker is named (G16) |
| M0.5 | **TSO.** The throwaway QEMU patch (built in P1) sets `HV_SYS_REG_ACTLR_EL1` EnTSO per vCPU. Measured: the litmus set of 3.13 (SB with `mfence` is expected to fail until the fence fix); the native cost of TSO; whether the guest can read ACTLR_EL1; whether FEAT_AFP is visible. Apple's current statements on the EnTSO API and on Rosetta are checked | each answer recorded |
| M0.6 | **Gate and exit round trips:** `svc` with the 768 B FP publish in the HVF guest, against `syscall` under TCG (t_svc); one HVF exit to QEMU userspace, for example a doorbell write (t_exit) | recorded |
| M0.7 | **PS5 7.00 scan**, after M0.0's safeguards | counts recorded, or ADR-018 scopes S32 to Orbis |
| M0.8 | **AOT cost (OWNER).** First, on a sample: arm64 code and metadata bytes per guest instruction, against the owner's size threshold (3.17). The sample is compiled with `is_pic=true`, the setting AOT needs; x86jit sets `is_pic=false` today (READ `x86jit-cranelift/src/lib.rs:2226`), so the sample also records the size difference against `is_pic=false`. Then static discovery over all 543 modules (FDE ranges, recursive descent, the Sony heuristics), every discovered block compiled with x86jit's current path and `is_pic=true` in a throwaway harness on the M5: CPU time, code bytes, metadata bytes. The same for the profile-guided subset from M0.2(b), with the fraction of executed system-library bytes that discovery covers, and whether the RFMEM child's path is covered | cost, size per scope and coverage recorded |
| M0.9 | **Fault state in region mode** (round 4; before ADR-018 and before M0.3(3)). Can Cranelift 0.115 locate all 16 guest GPRs and the flags at every trapping access inside a region (3.6)? A throwaway prototype on the local x86jit branch forces a fault at every access of compiled regions and compares the recovered state with the interpreter's. M0.3(3) then prices the fallbacks (flush per access, software permission check, no regions in system code) in either case, so the choice rests on measured costs | one strategy chosen with its c_i from M0.3(3), or G1 marked infeasible (plan B) |
| M0.10 | **TCG control** (round 4). The same no-draw frame under single-threaded TCG (`-accel tcg,thread=single`) against MTTCG, normalised per guest instruction. ASSUMED: single-threaded TCG drops the ordering barriers; the step first checks that in QEMU at the pin. It bounds what TSO alone could buy, and tests ADR-010 rule 1/5 alternatives (TCG tuning, KVM hosts) before a second execution backend | the barrier share recorded |

Then the numbers go into this note and the owner decides. On go, ADR-018 is written as **proposed**.

**Prerequisite milestones (round 4).** Each is boxed and reported on its own.

| | Milestone | Scope | Done when |
|---|---|---|---|
| P1 | **Toolchain** (during M0, before M0.3–M0.6) | a QEMU `aarch64-softmmu` HVF build with vhost-user, the kick patch and the throwaway EnTSO patch (today `x86_64-softmmu` only, READ `tools/qemu/build-qemu-macos.sh:103`); an arm64 Linux VM under HVF with Rust, qemu-user and a software Vulkan driver; an arm64 `buildworld`/`buildkernel` from the pinned tree, with `COMPAT_FREEBSD10`, and a UEFI disk image; the FreeBSD arm64 sysroot and the `aarch64-unknown-freebsd` Rust target, with a static-link smoke test | all four boot or build; the commits are recorded |
| P2 | **x86jit prerequisites** (after go, before M1t; local branch, 3.16) | the fence fix (a plain bug; may land upstream earlier); G1 in the strategy M0.9 chose (64-bit RIP metadata, trap codes, probe and copy routines, landing pad, flags live at faulting ops, lifter fetch from a copy); G14; G15; a cargo feature that compiles out the env-gated file paths, explicit libcall registration and the `preserve_frame_pointers` option | x86jit's suite passes on x86-64 and in the arm64 guest; the branch commit is recorded |

### Milestones

**Order (round 3).** Functional bring-up of Sony system code runs on the amd64 kernel first:

- the same image runs natively there as the oracle;
- the Legion boots it under KVM in 94 s;
- fasttrap, `uregs` and the full gate are available.

arm64 comes after, only for its deltas: ordering, FPCR, TBI, HVF devices and WC memory. The
milestone list this spike was given (M1 on arm64 first, then libkernel, a daemon, SysCore, ShellUI, a
title) maps onto the new order like this:

- M1 → M1t, then M7a;
- M2 → M2t;
- M3 → M3t;
- M4 → M5t, then M8a;
- M5 → M6t, then M8a;
- M6 → M9a.

**Spike prototype** (on `spike/s32-arm64-x86jit`, with ADR-018 proposed; x86jit from the local branch
of 3.16, after P2):

| | Milestone | Done when | Gaps |
|---|---|---|---|
| M1t | **Translator on the amd64 kernel, static fixtures.** XI on Orbis-amd64 for processes started translated (a test-only exec knob, justified in ADR-018 as the oracle). The runtime is built for `x86_64-unknown-freebsd` | The static `tests/orbis/images` fixtures (`sce.ld`, `-nostdlib`) match the native run in: COM2 output, the `systrace_orbis` trace, syscall return registers, signal dispositions at entry, the descriptor table, and the signals for trap vectors. `s28_signal_frame` passes translated; thread churn keeps RSS flat. Named checks: x86jit's first run under enforced page protections; a fault on every kind of access, with exact RIP, GPRs and RFLAGS; misaligned vector operands. The FP-publish cost and the `Mutex<Jit>` hold time are measured | G1, G14, G15 (from P2) |
| M2t | **Original libkernel and dynlib on amd64; checkpoint C1** | An orbsdk-built dynamic image with the original `libkernel.sprx` runs translated as it does natively: TLS, lazy binding through 601, 455 through `THR_PREPARE`/`ADOPT`, the virtual TSC (the `kern.proc.ptc` console experiment comes first), `rdtsc` conformance (3.11), MXCSR (`t1_mxcsr`, `strtod`) and the reference CPUID. **C1** uses r_c (section 6, hypothesis) and measures the translated-against-native slowdown on amd64, for a CPU-bound orbsdk image and for libkernel init, and the `svc` round trip with the FP publish against TCG. From these and M0.1/M0.3, G_x is projected for both frames and for boot. **Stop rule:** stop if the projected G_x > 0.5 · G_tcg on both frames and the boot projection misses (c), unless a named x86jit change with a measured effect closes the gap | G1, G3, G4, G5, G7, G9, G11, G13 |
| M3t | **A Sony daemon; signals and suspend, on amd64** | The thread-suspend tests pass translated, with a spinning thread stopped within the retail ~1 ms. `mini-syscore.elf` reaches its first `rfork`. Copying fork and vfork are tested. Exact-state tests pass: faults in the interpreter, a helper and JIT code, and a return with an edited context. The shadow-table corners of 3.6 point 10 pass. **C2** (round 4): G2's exit checks and G1's trap sites are now real, so their measured cost replaces the M0.3(3) estimates in r_c, and C1's stop rule is applied again | G1, G2, G4, G13, G18, G19 |

**Amendment 2026-11-05 (owner decision): M1t is split into M1t-a and M1t-b.** M1t-a is what slices
1 and 2 delivered and closes M1t (`op-xe1.26.4`): XI v2 on Orbis-amd64, the gate, exec and auxv, the
static translator for `x86_64-unknown-freebsd`, and about 30 of our own fixtures that match the
native run in output, `systrace_orbis` trace, return registers, signal dispositions at entry,
descriptor table and trap signals. M1t-a also covers translated threads with flat RSS over churn.
MEASURED 86 of 86 in the Mac VM at `357b68d1` (note 3.3, 2026-11-05, evening). M1t-b holds the rest
of M1t's done-when. It runs alongside M2t and M3t and does not gate M2t:

- `s28_signal_frame` translated moves to M3t. Slice 2 decided that a translated process runs no
  guest signal handler before M3t (containment, note 3.3).
- Faults on every kind of access with exact RIP, GPRs and RFLAGS need XI v3 and x86jit's FreeBSD
  host-fault recovery (in the pin since `69c0305`, not yet used by XI). They join M3t's exact-state
  tests.
- x86jit's first run under enforced page protections (its `Prot` is advisory; NX keeps its named
  divergence).
- The FP-publish cost and the `Mutex<Jit>` hold time on amd64. They join C1's measurements in M2t.

Misaligned vector operands are covered: x86jit `69c0305` raises #GP for them.

**Amendment 2026-11-05 (owner decision): M7a's build half is written in parallel with M2t–M6t.**
The audits note (`s32-arm64-audits.md`, section 2) lists 16 compile and link repair groups. The ones
that only separate amd64-only code from portable code (machine-dependent files, guest ABI constants
instead of host macros, `sbinuptime` instead of `rdtsc` in `opgpu`) do not depend on XI and start
now as target code. Their done-when: the kernel and `orbis.ko` build for arm64, the arm64 image boots
under HVF and loads `orbis.ko`, and the amd64 gate stays green with no behaviour change. The repair
groups that need the guest state in XI (signal delivery and sigreturn, the 634 snapshot, the lazy-bind
RIP check) wait for M4's target XI, and so does the rest of M7a's done-when (the M1t fixtures on
arm64, the arm64 gate stage). Validation stays serial: one VM or gate at a time.

**Amendment 2026-11-06 (owner decision): C1 becomes diagnostic and moves to M10.** ADR-018
decision 10 already set "go" and puts the stop rule at M9a; no later code depends on C1's numbers.
The full C1 protocol (frozen manifests, three sessions of ten repetitions, intervals) is stopped
after its correctness step: on arm64 under HVF all 48 `c1run` invocations of our own workloads
validated against the reference checksums. The tooling (`c1run`, `c1gate`, the C1 harness and
projection worksheet, on the spike branch) stays for M10's performance closure. What is known now
is enough to steer: on the amd64 oracle, eager JIT compilation is about 85% of translated libkernel
init (11.7 of 13.7 s against 1.05 s native), so AOT for system modules (G20) is the main lever.

After M3t the owner decides whether H2 holds. If it does, ADR-018 is accepted, the spike closes and
the beads below are created.

**Target code** (new beads with review, after ADR-018 is accepted):

| | Milestone | Done when | Gaps |
|---|---|---|---|
| M4 | **Rewrite as target code** (CLAUDE.md, "spike code stays on its branch"): XI, `orbis-xlate`, the Orbis-amd64 translated mode, and the gate's translated subset | reviewed; the gate is green with the subset | — |
| M5t | **SysCore boot on amd64** (Legion KVM) to ShellUI's launch, with the translation image | The RFMEM child runs per 3.9 and passes its no-allocation test. 8 vCPUs; the dmem ring; boot time and RSS measured against native | G8 (flush, ring), G10, G12, G20, G21 |
| M6t | **ShellUI and Mono on amd64** | ShellUI's event loop is alive. Mono's NRE works through a context edit. 632/633/634 work at safepoints. The `eboot.bin` forms lift. The Mono code-manager trigger is checked again | G1, G2, G12 |
| M7a | **arm64 build and fixtures** | `orbis.ko` and the kernel build for arm64, with `COMPAT_FREEBSD10` and the `char` and kernel-ordering audits done. The UEFI image boots under `-M virt -accel hvf` with 8 vCPUs, and the device list works. The M1t fixtures give the same results as on amd64. The arm64 gate stage exists | G15, G16 |
| M8a | **arm64 deltas; SysCore to ShellUI under HVF** | Ordering is verified: EnTSO, or `AcqRel`. FPCR, TBI off, write-back dmem, and vhost-user on `aarch64-softmmu` work. The litmus set passes. G_x for the UI frame and boot time are measured against M0.1 | G5 (FPCR), G6 |
| M9a | **Celeste on arm64** (the owner's own dump) | The frame loop is reached, and G_x per gameplay frame is measured against G_tcg. Title gaps show up as named errors. JIT runtimes are in only if the trigger fired | G6, G12 |
| M10 | **Performance closure** | AOT for titles at install, whole-function units and opt level, region tuning, and the syscall path. It runs until H1(b) and H1(c) hold or the owner stops it | G10, G20 |

### Gate and test strategy (defined before ADR-018 is accepted)

- **The amd64 native gate is unchanged.** `tools/check.sh all` runs before every code merge
  (`12-tests.md:41-49`).
- **From M4: a translated subset inside the amd64 gate.** The Orbis image fixtures run once natively
  and once translated on the same image, and any divergence fails the gate. It runs in the same VM,
  so it lengthens the gate without adding a VM; M4 measures the cost.
- **From M7a: an arm64 HVF gate stage.** It gates every change that touches XI, `orbis-xlate`, the
  arm64 sysvec or other arm64-specific code. It runs serially after the amd64 gate on the Mac (one
  heavy job), with the differential harness, the litmus set and one run with EnTSO off. Every gate
  run also cross-builds the kernel and `orbis.ko` for arm64.
- **At every x86jit pin bump:**
  - x86jit's own suite runs inside the FreeBSD arm64 guest, because its aarch64 CI is Linux only
    and runs on manual trigger only (`.github/workflows/ci.yml:1-21,36-37`);
  - the rule 6 audit list of approximate and no-op lifts (3.16) is checked against the new commit;
  - `orbis-xlate`'s Sony-module conformance tests run too (private, never upstream).
- **Device list for the arm64 runner** (M7a):
  - **COM2.** On `virt`, a second PL011 exists only with two `-serial` options, and it is created
    first, so it appears first in the DTB (READ `qemu-src/hw/arm/virt.c:3178-3196`). Ordering under
    ACPI is OPEN; virtio-console is the alternative.
  - **intel-hda with `snd_hda`.** It is MI (`optional snd_hda pci`, READ
    `fbsd/sys/conf/files:3171-3173`) and loaded by the runner (`tests/orbis/run.py:1563-1565`); the
    arm64 module build is ASSUMED.
  - **The 9p/p9fs dev loop** (`13-environments-build.md:70-76`), ASSUMED to work on `virt`.
  - **The vhost-user GPU.**
- **The Mac holds two setups.** ADR-003 (amendment 2026-10-21) has the Mac's TCG VM run the daily
  gate. With S32 the Mac keeps amd64/TCG for the gate and uses arm64/HVF for drawing, so the daily
  drawing setup differs from the gated one. ADR-018 must accept that, or move the daily gate to the
  Legion.
- **Observers based on fasttrap stay amd64-only** (3.15).

### Time box

Derived from the listed scope (round 4); working days, ASSUMED per item.

- **M0 before P1 (can stop the spike):** M0.1 1.5 + M0.10 0.5 + M0.2 2 = **4 days**.
- **P1, toolchain:** QEMU `aarch64-softmmu` with the patches 1.5 + arm64 Linux VM 1.5 + arm64
  world, kernel and image from the pinned tree 2 + sysroot and Rust target 0.5 = **5.5 days**.
- **M0.3:** (1) two static programs 1 + macOS bench 0.5 + unemulinux 0.5 + qemu-user 0.5 + amd64
  TCG 0.5 + Legion 0.5 = 3.5; (2) aarch64 unemups4 build 1 + dump set-up 0.5 + software Vulkan
  1.5 + `AcqRel`/`FullTso` runs 0.5 + `Fast` run after M0.5 0.5 = 4; (3) trap sites 0.5 +
  back-edge check 0.5 + `mfence` barrier 0.25 + frame-pointer flag and FPCR switch 0.25 + GPR
  flush per access 0.5 + software permission check per access 1 (regions off and live flags are
  switches today) + runs 1.5 = 4.5. Total 3.5 + 4 + 4.5 = **12 days** (round 3 had 2).
- **Rest of M0:** M0.0 0.5 + M0.4 1.5 + M0.5 1 + M0.6 1 + M0.7 0.5 + M0.8 1.5 (the `is_pic`
  comparison is one flag on the sample) + M0.9 2 = **8 days**.
- **M0 total:** 4 + 12 + 8 = **24 days**, plus P1 5.5 = **29.5 days**, about 6 weeks (round 3 had
  8.5 days). The bead says "about one week"; the owner decides.
- **P2, x86jit prerequisites:** fence fix 0.5 + G1 6 + G14 1 + G15 1.5 + feature, libcalls and
  frame pointers 1 = **10 days**.
- **M1t, kernel and runtime only:** XI kernel side on Orbis-amd64 (gate, CTL ops, layouts, spec) 4
  + exec mapping, two auxv vectors and the guest shared page 2 + `no_main` runtime, native-table
  copy and no-descriptor rule 3 + dispatcher, upcall, landing pad and probe integration 3 + shadow
  dispositions with the 416 and 53 adapters 2 + differential harness 2 + the M1t tests 2 =
  **18 days**, about 3.5 weeks (round 3 had 2 weeks, with the x86jit work inside).
- **M2t (with C1), M3t (with C2):** 2 weeks each, plus 2 days for the shadow-table tests in M3t
  (ASSUMED). Both are re-derived from M1t's measured pace before they start.
- **M4–M10:** not estimated here. ADR-018 carries an estimate built from M0 (rejected forms that
  execute, compile and AOT cost and size) and from the pace of M1t–M3t. G1, G2 and the suspend and
  signal protocol are the hardest parts.
- **Reporting:** to the owner after M0, after P1, P2 and each prototype milestone, at C1 and C2, and
  whenever a step runs past its box (CLAUDE.md spike workflow).

### If the hypothesis fails

In every branch the supervisor files the named plan B bead with `--deps discovered-from:op-xe1.26`
and updates the risk row in `15-risks.md` (CLAUDE.md spike workflow step 4). A branch that stops the
spike also adds the chapter 13 line of "Overall done-when" and closes the spike with a reason that
names the bead.

- **H1(a) and H1(c) fail** (the no-draw guest frame is within budget under TCG, and boot is
  acceptable). Reopen triggers: the no-draw guest frame goes over B; the owner raises the target;
  x86jit throughput improves enough to change M0.3. `op-xe1.18` stays closed as superseded.
  - Plan B bead: **"Mac guest frame and boot budget re-measured at each target demo (S32 reopen
    trigger)"**: re-run M0.1 at each T5/T6 demo and reopen S32 when a trigger fires.
- **H1(b) fails at M0.3, C1 or C2.** The levers stay inside today's architecture.
  - Plan B bead: **"Mac heavy runs: TCG tuning from the M0.10 control, KVM hosts by default"**:
    apply what M0.10 shows TCG can gain, route heavy S24 and title runs to KVM hosts, record the
    gain.
  - Optional, only if the owner still wants the path: a new spike **"FEXCore as the in-process
    translator on FreeBSD (evaluation)"** (section 2).
- **No hardware TSO under HVF, or Apple withdraws the EnTSO API** (3.13).
  - Plan B bead: **"x86jit: `AcqRel` lowered to LDAPR/STLR instead of a full barrier per access
    (upstream)"**: then M0.3 runs again with `AcqRel`; S32 continues only if H1(b) still holds.
- **AOT cannot be made correct or small enough** (the key, discovery or M0.8's size fails).
  - Plan B bead: **"S32 JIT-only: boot cost with background tier-up against H1(c)"**: re-judge
    H1(c) from M0.2(b) and M0.8 without an image, tuning the tier-up thresholds.
- **Exact fault state has no affordable strategy** (M0.9 and M0.3(3)) **or H2 fails** (signals or
  634 cannot be split between kernel and translator). The cost would move to option B, a userspace
  Orbis, which ADR-010 rejects. Stop.
  - Plan B bead: the H1(b) bead above ("Mac heavy runs …"). An ADR-010 re-evaluation of option B
    is a new spike only if the owner asks for it.

The fence bug (G6) is not a plan B: it is a plain x86jit bug that the owner files in x86jit's own
backlog, with SDM-only text, whatever S32's outcome.

### Risks (ranked)

1. **Exact guest state** for the Mono NRE and stop-the-world, including faults in x86jit's
   interpreter, helpers and lifter, recovered without `longjmp`, with a real trap site on every
   guest access (G1, G2, 3.6, 3.7). Wrong registers silently corrupt the GC heap, and no HLE
   emulator has ever exercised this. CRITICAL.
2. **Throughput under the Amdahl bound** (G10). Nothing shows a gain over TCG, and S32's own
   correctness costs raise r to r_c. M0.3, C1 and C2 decide, with a stop rule. CRITICAL for go/no-go.
3. **System modules on x86jit:** the original libkernel context and time code, the static daemons,
   ShellCore, ShellUI (G3, G4, G5, G9, G11). They have never run on x86jit, and Celeste exercised
   none of them. HIGH.
4. **XI complexity:** shadow dispositions, suspend, the RFMEM child (3.9), the native-table copy
   and the no-descriptor rule, the W window, across about 20 kernel files. HIGH.
5. **Strategic cost: a second execution backend for all Sony userspace**, against rule 5 "one
   backend per layer" (READ `README.md:26-27`). Every kernel change that touches registers, signals,
   threads, suspend, fork, mmap/W or time then needs an XI path and tests in both modes. MEASURED:
   108 of 294 commits touched the 21 files of section 5, 23 of 57 in the last 7 days. HIGH. ADR-018
   carries the maintenance estimate and a sunset clause.
6. **Memory ordering** (G6). x86jit lifts fences as no-ops on every host (a plain bug, CRITICAL
   until the upstream fix). Apple's EnTSO is an external dependency, and the Rosetta sunset after
   macOS 27 (ASSUMED) may put it at risk. Plan B is `AcqRel` (a full `dmb` per access today), plan
   B+ a real LDAPR/STLR lowering. There are also compiler reordering in regions and the kernel's own
   barriers. HIGH until M0.5.
7. **AOT correctness** (G20, G21). A wrong cache gives wrong results, not slow ones (x86jit
   `deferred.md:169-173`). The key, the bind-time hash and the AOT-against-JIT lockstep mode mitigate
   it. MEDIUM–HIGH.
8. **Cold-code cost, boot time, RSS and image size** (G10, G20). MEDIUM with AOT for system modules,
   HIGH without it; the image itself may reach several GB (3.17). M0.1, M0.2, M0.3 and M0.8 size it.
9. **Review of x86jit** (about 52,000 lines): an owner decision between a pinned dependency and a
   full review (3.16). Its oracle runs on demand only and cannot see no-ops or ordering.
   MEDIUM–HIGH.
10. **Schedule** (round 4). M0 is about 6 weeks with P1, M1t about 3.5 weeks after P2's 2 weeks,
    against the bead's "about one week". The cheap steps first (M0.1, M0.10, M0.2) limit the loss
    if the spike stops early. MEDIUM.
11. **Two architectures to maintain:** builds, image, the arm64 gate stage, devices on `virt`,
    observers lost on arm64, two Mac setups. MEDIUM.
12. **HVF device path:** vhost-user on `aarch64-softmmu`, interrupt latency, WC and DMA coherence,
    and FreeBSD on `virt` with the SME the pinned QEMU exposes (M0.4). MEDIUM.
13. **JIT runtimes** (G8). OPEN with a trigger (3.10). MEDIUM now, HIGH if the Mono code-manager
    path fires.
14. **Title-path ISA gaps** (G11, G12 on titles). LOW–MEDIUM: Celeste shows the find-and-lift loop
    works.
15. **Licence** of x86jit (ADR-007). LOW; the owner's call.

### What it feeds

- ADR-018, or a recorded rejection;
- amendments to:
  - chapters 02 and 13 (on no-go, chapter 13 "What we do not do" gains the S32 line);
  - ADR-003: machine roles, the daily gate, a second QEMU patch;
  - ADR-010: the inventory, and rule 5;
  - `15-risks.md`: XI as a fourth stable boundary;
- chapters:
  - 03: XI, signals, 53, 416, 455, fork and the RFMEM child;
  - 05: W as the x86 lower half;
  - 06: FPU and suspend;
  - 09: the HVF device path;
  - 10: lost observers, their replacements and profiling;
  - 12: the translated subset and the arm64 stage;
- the x86jit backlog: the upstream parts of G1–G22, with SDM/APM-only task text; the fence fix
  first, as a plain bug;
- `orbis-xlate`, once ADR-018 is accepted.

### ADRs touched

- **ADR-010.** New parts:
  - the runtime: own code inside every Sony process, not a process, so the amendment says so beside
    `opsupervisor` and `opgpu`;
  - XI;
  - the arm64 image;
  - the translation image, a new data format;
  - `orbis-xlate`.

  The justification is Mac CPU time or boot time, if M0 shows it is needed. XI is one protocol
  (rule 3), and its layouts have one source, the kernel header (rule 4). Rule 5 gets an explicit,
  justified exception: two execution backends for Sony userspace.
- **ADR-017:** the precedent for own code inside Sony processes (`runtime/vmlib/libSceNpTrophy`).
- **ADR-009:** XI is not a Sony fact and does not go into `contracts/`.
- **ADR-002:** Orbis stays a separate sysentvec, with an arm64 variant and a translated mode on amd64.
- **ADR-003 and chapter 13:**
  - the arm64 image is for Apple Silicon only;
  - the second QEMU patch (EnTSO);
  - the two Mac setups;
  - TSO correctness does not silently depend on QEMU.
- **ADR-004:** dynlib stays in the kernel, which is why binmisc is not used.
- **ADR-011:** the QEMU EnTSO patch; the arm64 `call_trapsignal` hook only if the shadow dispositions
  fail.
- **ADR-013:** fork semantics are unchanged, entered through `FORK_PREPARE`.
- **ADR-012 and ADR-015:**
  - where the translator binary lives (system image, outside the jail and the retail-named
    partitions);
  - where the translation image lives: a separate writable VM-local cache disk, outside the
    firmware manifest, because the firmware trees are read-only UFS images (amendment 2026-10-26);
  - the image is built after the archive intake (op-mol.1, not built yet), which amends ADR-012
    decision 1 ("no separate import tool") explicitly (3.2, 3.17).
- **ADR-000 and ADR-016:** the translation image is derived Sony content. It stays private and
  VM-local and is never committed or distributed (3.17).
- **ADR-007 and ADR-008:**
  - x86jit's licence and the review choice;
  - unemups4 and unemulinux stay reference only.

### Proposed ADR-018 (outline; written only on go)

"ADR-018 — arm64 Mac kernel with in-process x86-64 translation of Sony userspace". Status: proposed
after M0, accepted after M3t.

1. **Scope.** The Mac (Apple Silicon, HVF) only. amd64 stays the reference, the gate and the only path
   on x86 hosts.
2. **Model.** A translator runtime inside each Sony process (Rosetta model) and one versioned
   interface, XI. Sony layouts stay in the kernel.
3. **AOT hybrid** (3.17):
   - system modules are translated ahead of time per firmware into one translation image; titles at
     run time; the JIT is the fallback;
   - the cache key and the bind-time verification;
   - the image is built after the firmware intake (op-mol.1) onto a writable VM-local cache disk,
     outside the manifest; private, never committed or distributed; ADR-012 decision 1 is amended;
   - AOT covers the executed system code within a size threshold (3.17).
4. **Code ownership** (3.16):
   - x86jit stays upstream, with a pin, a mirror and cargo features, and no hard fork;
   - `orbis-xlate` is private in orbkit-dev, at a location the ADR chooses;
   - Sony-derived data never goes upstream; the `orbis-gaps` scanner stays in the private store;
   - before acceptance, x86jit changes live on a local, never pushed branch; plain bugs such as the
     fence lift go upstream at any time;
   - the review choice is (A) or (B), with (A)'s extra conditions (3.16).
5. **Gate:** the translated subset in the amd64 gate; the arm64 stage for XI and arm64 changes;
   x86jit's suite in the arm64 guest at every pin bump.
6. **TSO:**
   - the EnTSO QEMU patch, with amendments to ADR-003 and ADR-011;
   - the kernel publishes the TSO state;
   - the `AcqRel` fallback, and the plan for the case where Apple withdraws the API;
   - `mfence` as a full barrier in every tier is a precondition (G6).
7. **Address space:** W = `[0, 2^47)` on arm64, the stack top unchanged, and the x86jit span change.
   The alternative is the retail stack top; the ADR compares the two.
8. **Inventory (ADR-010):** the runtime, XI, the arm64 image, the translation image and
   `orbis-xlate`. Rule 5 gets a justified exception.
9. **Maintenance and sunset.**
   - The estimate comes from the measured commit rate (section 5).
   - Sunset: if the arm64 setup is not used for drawing runs for N weeks, or its gate stage stays red
     for more than M days, the translated mode is removed and ADR-018 returns to proposed. The owner
     sets N and M.
   - Reopen trigger: as in "If the hypothesis fails".

Risk-map row for `15-risks.md`, added while the spike is open (supervisor step):

| Decision (chapter) | Spike | If the hypothesis fails | Plan B | Scope |
|---|---|---|---|---|
| Mac guest CPU and boot time through an arm64 kernel with in-process x86-64 translation of Sony userspace, system modules AOT-translated per firmware (02, 13) | S32 (`op-xe1.26`, from `op-xe1.18`) | the no-draw guest frame and boot are within budget under TCG; or translation does not halve critical-path guest time per frame (Amdahl: user share × r_c, the x86jit/TCG ratio with S32's correctness costs; stop rule at C1 and C2); or exact guest state for Mono (region GPRs, RFLAGS, signals, 634) cannot be provided; or hardware TSO under HVF is unavailable and `AcqRel` is too slow; or the AOT image cannot be made correct or small enough | Mac stays on TCG with the M0.10 tuning; heavy runs on KVM hosts; GPU-side optimisation (bead "Mac heavy runs: TCG tuning from the M0.10 control, KVM hosts by default"). For TSO: `AcqRel` lowered to LDAPR/STLR. For AOT: JIT-only with tier-up. A re-measure bead holds the reopen trigger | large |

Bead identifiers row: `| S32 | op-xe1.26 |`.

## Sources

- **OpenProspero:**
  - chapters `docs/architecture/02`, `03`, `05`, `06`, `09`, `10`, `11`, `12`, `13`, `15`,
    `README.md`;
  - ADRs `ADR-000`, `-002`, `-003`, `-004`, `-007`, `-008`, `-009`, `-010`, `-011`, `-012`, `-013`,
    `-015`, `-016`, `-017`;
  - research notes `s19-sse4a-tcg.md`, `s27-virtual-pad.md`, `s28-shellui-title-launch.md`,
    `m2-self-entry.md`, `t2-diag-r61.md`, `t2-preload-param.md`, `t5-perf-wait.md`;
  - kernel `kernel/sys/compat/{orbis,sce}`, `kernel/sys/dev/virtio/opgpu/opgpu.c`;
  - `graphics/protocol/SPEC.md`, `graphics/runtime/src/main.rs`, `tools/contracts/contracts.py`,
    `tools/pins`, `tools/qemu/{run.sh,build-qemu-macos.sh}`, `tests/orbis/{run.py,run_s20.py}`;
  - `git log` over the 21 files of section 5 at `8ddab5b6`;
  - beads `op-xe1.18`, `op-xe1.26`.
- **Private store** `/Volumes/Dane/orbkit-dev/private/`: `s32-owner-decisions.md` (owner decisions
  2026-11-04), `s32-critique1.md`, `s32-critique2.md`, `s32-critique3.md`; the round-4 critique (24
  items, held by the supervisor); the scanner source `s32-orbis-gaps/tool-src/`.
- **x86jit** `96fd5c6`:
  - `README.md`, `Cargo.toml`, `Cargo.lock`, `.github/workflows/ci.yml`;
    `backlog/docs/design/spec.md`; `x86jit-core/src/ir.rs`;
  - `x86jit-core/src/{lift/mod.rs,lift/vector.rs,features.rs,memory.rs,codemap.rs,vm.rs,exit.rs,interp/mod.rs,x87.rs,lockstep.rs}`;
  - `x86jit-cranelift/src/{lib.rs,perfmap.rs,codegen/mod.rs,codegen/memory.rs,codegen/vector.rs,codegen/control.rs}`;
  - `x86jit-bench/src/workloads.rs`; `x86jit-tests/tests/tso.rs`;
  - `backlog/docs/design/aot-plan.md` (doc-17), `backlog/docs/deferred.md`;
    `backlog/tasks/task-330…353`.
- **unemups4** `6774735` (reference only, ADR-008):
  - `Cargo.toml:36-41`; `crates/cpu/src/{guest_vm.rs,exec.rs,hostmem.rs}`;
    `backlog/tasks/task-219`; `backlog/docs/commands.md`;
    `crates/libs/src/libkernel/{mod.rs,mman.rs}`;
  - `backlog/tasks/task-29`, `task-178`, `task-227`; `backlog/docs/{architecture.md,status.md}`.
- **unemulinux** `fbf275e` (reference only): `README.md`, `unemulinux/src/{sigsegv.rs,hostmem.rs}`.
- **Scan:** private store `/Volumes/Dane/orbkit-dev/private/s32-orbis-gaps/` (`summary.md`,
  `README-results.md`, `modules.csv`, `mnemonics.csv`, `unsupported_forms.csv`, `categories.csv`,
  `features.csv`). The scanner source is in `s32-orbis-gaps/tool-src/` there. State of the x86jit
  worktree it builds against (`~/src/unemu-org/x86jit-orbis-gaps`, branch `spike/orbis-sony-gaps`,
  never pushed, clean): 3.16.
- **Store manifest:** `~/ps4-abi-store/MANIFEST.tsv` (header only: `path`, `sha256`, `bytes`, `from`).
- **Host:** `sw_vers` (macOS 27.0.1), `sysctl hw.tbfrequency` (24000000), M5 Pro.
- **Firmware (userspace, READ):** `system/common/lib/libkernel.sprx` disassembly at
  +0x1a690–0x1a71e and the strings at +0x37679 and +0x3768a.
- **FreeBSD** stable/15 `03d26200a59`:
  - `sys/arm64/include/{vmparam.h,param.h,vm.h}`; `sys/arm64/arm64/{trap.c,vm_machdep.c,exec_machdep.c}`
    (`trap.c:401-402`: `pcb_onfault`);
    `sys/arm64/apple/`; `sys/arm64/conf/std.arm64`;
  - `sys/amd64/amd64/{trap.c,vm_machdep.c,exception.S}`;
  - `sys/kern/{kern_sig.c,kern_umtx.c}`, `sys/vm/vm_mmap.c`, `sys/sys/sysent.h`,
    `sys/modules/dtrace/Makefile`, `sys/conf/files`;
  - `lib/libthr/thread/{thr_sig.c,thr_fork.c}`.
- **QEMU** v11.1.2 `4fc49f4` (pinned): `target/arm/hvf/hvf.c`, `accel/tcg/tcg-all.c`,
  `hw/intc/arm_gicv3_hvf.c`, `hw/arm/virt.c`.
- **macOS SDK:** `Hypervisor.framework/Headers/hv_vcpu_types.h:344-350`.
- **Rust std** (rustup stable, 1.98.1): `library/std/src/sys/pal/unix/{mod.rs,stack_overflow.rs,futex.rs}`.
- **Other translators** (sub-investigation; durable references are these URLs and commits, since the
  downloaded copies in `/tmp/s32-research` do not survive a reboot): FEX `75df0f81`
  (`SignalDelegator.cpp`, `SyscallsSMCTracking.cpp`, `Allocator.cpp`) and
  <https://fex-emu.com/FEX-2404/>; box64 `27a2d1f8` `docs/USAGE.md`; QEMU `f29ccc28`
  (`tcg/tcg-op-ldst.c`); ProjectChampollion `docs_src/src/part1.md`;
  <https://dougallj.wordpress.com/2022/11/09/why-is-rosetta-2-fast/>.

## Appendix: review dispositions

Critiques 1–3 are in the private store (`s32-critique1.md`, `s32-critique2.md`,
`s32-critique3.md`); the supervisor holds the round-4 critique. Each point was fixed in place, or
rejected or narrowed with evidence.

The round 1 and round 2 rows record what was done at the time. Round 3 replaced some of it, for
example the `sigsetjmp` recovery point, the stack-top bead and the milestone order; round 4 replaced
the M0 box and the scanner's location. The move of the scanner and the deletion of `scratch/` were
done on 2026-11-04 (round 4, item 7). The scanner safeguards of round 3 rows 4 and 21 (allow-list,
`PPSA*` skip, refusal of kernel and secure images) and the no-IR flag remain as M0.0.

### Round 1

| # | Point | Disposition |
|---|---|---|
| 1 | Motivation ignores `op-xe1.18`'s frame split | **Fixed.** `op-xe1.18` cited; H1 restated as guest ms per frame; M0.1 is the owner's trigger; "TCG does not block 30 fps today" stated; dropped baselines named |
| 2 | Spike workflow | **Fixed in the note** (bead spec, risk row with the bead). Not created: this round could write only to the worktree |
| 3 | TSO probe tests the wrong thing | **Fixed.** Host-side `HV_SYS_REG_ACTLR_EL1`; QEMU re-checked at the pin; K8 dropped. *Round 2:* the litmus set corrected (SB is allowed under TSO) and the patch made throwaway (3.13) |
| 4 | Correctness silently depends on QEMU | **Fixed.** TSO state published by the kernel; fallback or named error; litmus tests in the arm64 subset (3.13) |
| 5 | No `pid` provider on arm64 | **Fixed.** fasttrap, its users, ptrace and core dumps listed. *Round 2:* "guest-PC probes not planned" replaced by `REPORT` SDT probes, module+offset logs, lockstep and M1t (3.15) |
| 6 | Shared page and auxv | **Fixed.** Guest shared page with x86 sigcode inside W; two auxv vectors; the TSC loop reads `kern.proc.ptc` (3.2, 3.11) |
| 7 | Translator allocations land in W | **Fixed.** Native-table copy with placement and refusal; invariant and collision test (3.3) |
| 8 | H2 understated | **Fixed.** About 20 files listed (5); H2 ASSUMED |
| 9 | Suspend, signals and fork ignore translator state | **Fixed.** Suspend only at a tagged `svc` or safepoint; signals deferred in critical sections; fork quiesce; vfork own host stack. *Round 2:* fork now goes through libthr (`FORK_PREPARE`), 455 through `THR_PREPARE`/`ADOPT` (3.8, 3.9) |
| 10 | Footprint and cold-code cost | **Fixed.** G10, M0.2–M0.4. *Round 2:* throughput added and M0.3 made a mandatory A/B |
| 11 | No dynamic measurement | **Fixed.** M0.2. *Round 2:* method changed to DTrace `pid` on KVM plus a windowed plugin |
| 12 | Gate strategy | **Fixed.** amd64 reference gate, arm64 subset, `.S` files. *Round 2:* arm64 cross-build in the gate, device list, two Mac setups |
| 13 | Stack top differs per arch | **Fixed.** Separate bead, both architectures, before M1t (3.3) |
| 14 | Chapter 13 contradiction | **Fixed.** Stated as direct contradictions |
| 15 | K-list breaks rule 3 | **Fixed.** One versioned interface XI. *Round 2:* not generated from `contracts/`; own spec and one C header (3.0) |
| 16 | K4 couples x86jit internals, cost | **Fixed.** Own layout. *Round 2:* FP published eagerly; Sony layouts stay kernel-only (3.0, 3.5) |
| 17 | Signal stacks, TBI, bounds check | **Fixed.** Registered host signal stack; guest altstack separate; TBI off; bounds check kept |
| 18 | Fetch permissions | **Fixed.** `QUERY_PROT` plus cache; *round 2:* fetch through a fault-safe copy (3.6, 3.10) |
| 19 | MXCSR mapping overstated | **Fixed** (3.12) |
| 20 | Lifted-but-wrong forms | **Fixed.** Table; task-349/353/336/347 added; task-342 ruled out |
| 21 | CPUID a third source of truth | **Fixed.** Serve the amd64 reference CPUID (G7) |
| 22 | Build and toolchain | **Fixed** (3.16) |
| 23 | Where the runtime lives | **Fixed** (3.16). *Round 2:* review cost sized, owner decision |
| 24 | Sony scan output next to a GitHub remote | **Done in steps outside the rounds.** Round 1 found the tool and a README with Sony module names staged on `spike/orbis-sony-gaps` (origin GitHub) and raw-byte copies in `/private/tmp/s32-isa`. The outputs and copies moved to the private store; the tool moved there on 2026-11-04 and `scratch/` was deleted (round 4, item 7) |
| 25 | Schedule not derived | **Fixed.** M0 per step; M1 split (round 2: M1t/M1a/M1b boxed separately) |
| 26 | Prospero not covered | **Fixed by scoping**; M0.7 scans PS5 7.00 |
| 27 | Headline statistic misleads | **Fixed.** Per-module figure leads |
| 28 | Missing or fragile citations | **Fixed** |
| 29 | Option B mixes two things | **Fixed** (2) |
| 30 | K1 details | **Fixed.** *Round 2:* restart redefined as a guest-level restart (3.1) |

### Round 2

| # | Point | Disposition |
|---|---|---|
| 1 | H1(b) ignores x86jit's throughput | **Fixed.** README:94-98 cited for the JIT; task-227's 130–150 MIPS and 19.8–22.7 ms per frame with host and commit; "a 2× gain is not supported a priori" stated; M0.3 is a mandatory A/B with Celeste in unemups4 on the M5 under `AcqRel` (Summary, 1, 6, G10) |
| 2 | Signal design contradicts the runtime | **Fixed.** READ: Rust rt init (SIGPIPE ignore, SEGV/BUS handlers) and libthr's SIGCANCEL handler. New 3.4: `#![no_main]`, libthr kept without fastblock, native signal calls virtualised, internal threads masked and hidden, a dispositions-at-entry differential test |
| 3 | "Every trap to the upcall" cannot be built in `sv_sendsig`; no RAISE_TRAP | **Fixed differently than proposed.** READ `kern_sig.c:2151-2175,3507` and the missing arm64 `sv_trap`. Shadow dispositions for the five trap signals keep the real entry "caught", so `trapsignal` reaches `sv_sendsig` without an MD hook; the hook stays the fallback (ADR-011). `RAISE_TRAP` and `SIG_DELIVER` added; the kernel builds the Sony frame (3.0, 3.6) |
| 4 | Fault recovery vs x86jit's memory paths | **Fixed.** READ `memory.rs:1283-1306`, `x87.rs:38-44`: one region over W, so all guest faults are host faults; recovery table for JIT, interpreter, helpers and lifter fetch (fault-safe copy before `Mutex<Jit>`, which also closes the `QUERY_PROT` race); eager-JIT fallback; G1 widened. The unemulinux guarded run is cited and used as the upcall's recovery point, not as a native handler |
| 5 | Bring up on the amd64 kernel first | **Accepted.** XI gate made architecture-neutral; M1t before M1a/M1b, differential against native (3.0, 6) |
| 6 | Wrong litmus test; compiler reordering | **Fixed.** SB is allowed under TSO; the set is MP, LB, 2+2W, SB+mfence, SB+lock, plain SB as a sanity check and a spin-wait in a region, per tier, with and without EnTSO; "Fast becomes correct" qualified (PLAUSIBLE region load merging); `tso.rs` cited as seed (3.13) |
| 7 | Invalidation ring trigger undefined for JIT memory | **Fixed.** The ring keeps only the kernel-initiated dmem case, which has a trigger. JIT runtimes are scoped out of M5/M6; the in-process alias and cross-process producer designs are sketched, the latter as a new mechanism needing ADR-010 justification (3.10) |
| 8 | Observability on arm64 | **Fixed.** `REPORT` → SDT probes with guest RIP and module+offset; logs through `kern.sce.dynlib_maps`; interpreter-against-JIT lockstep (G19); M1t; USDT and gdbstub limits stated (3.15) |
| 9 | x86jit review cost not sized | **Fixed.** MEASURED 38,517 + 13,545 lines (tests 22,365; this count differs slightly from the critique's, method stated); dependencies READ; owner decision (A) pinned dependency or (B) full review (3.16) |
| 10 | Boot and dev-loop time missing | **Fixed.** H1(c) and an RSS budget against `MEM=4G`; measured in M0.1, M0.3 and M4 |
| 11 | No teardown | **Fixed.** Thread exit through `pthread_exit` and `sv_ontdexit` (precedent READ `sce_thread_suspend.c:196-215`); exit/exec hooks; thread-churn test (3.4) |
| 12 | Suspend, context and restart rules | **Fixed.** (a) FP published eagerly (3.5); (b) 632 waits until the target parks, as it does today (READ `sce_thread_suspend.c:446-470`) (3.7); (c) guest-level restart, RIP rules for SA_RESTART and EINTR, SIGRETURN resumes at the dispatcher, nested faults on a free host signal stack (3.1, 3.6) |
| 13 | Copying fork loses internal threads | **Fixed.** Quiesce includes draining the compile worker; fork through libc so libthr/jemalloc handlers run; worker reset in the child; G18 (3.9) |
| 14 | "Generated from `contracts/`" describes no tool | **Fixed.** READ `contracts.py:5-12` and `sce_signal_context.h:1-4`. XI is an own protocol: spec plus one C header, Rust mirrored with a layout test, no generator; not in `contracts/`; fourth stable boundary; the translator never sees a Sony layout (3.0) |
| 15 | Gate and device gaps | **Fixed.** (a) arm64 cross-build in the gate after M1a; (b) COM2 on `virt` (READ `virt.c:3178-3196`), `snd_hda` (READ `files:3171-3173`, `run.py:1563-1565`), p9fs; (c) M1b depends on COM2; (d) two Mac setups stated (6) |
| 16 | No audit of kernel memory ordering | **Accepted, with corrected numbers.** MEASURED here: 0 plain `atomic_load_*`/`atomic_store_*`, 55 acquire/release operations, 19 unordered RMWs, 2 acquire fences, no release fence, 7 `volatile` (the critique's "21 plain, 0 acquire/release" does not reproduce). Audit in M1a and one EnTSO-off run (3.13) |
| 17 | Non-layout amd64 assumptions | **Fixed.** `char` (audit preferred over `-fsigned-char`), unaligned atomics, `struct reg`/ptrace, ordering (5) |
| 18 | Celeste evidence over-read | **Fixed.** status.md:13 (58/24–26 fps) and task-227 (34.6–39 fps) cited with host (Zen 4, Linux) and x86jit commit (`8a67575`; unemups4 now pins `03b7326`); "about 40 fps" removed |
| 19 | Bound for W wrong | **Fixed.** `Reserved` documented to 1 TiB, bitset VA sizes stated; W derived from Sony's VA needs, measured in M0.1/M0.2, expected ≤ 1 TiB (3.3) |
| 20 | Bare-metal arm64 not answered | **Fixed.** Out of scope; READ `sys/arm64/apple/` holds only early SoC drivers; non-Apple arm64 has no TSO (2) |
| 21 | Spike workflow gaps | **Fixed.** (a) ADR proposed after M0, accepted after M1; (b) M2–M6 are new target beads; (c) close with the note and a resolved risk row with a reopen trigger; (d) Foundations and an overall done-when added; (e) bead-identifier row; (f) parent kept at `op-xe1` as instructed and where the owner put `op-xe1.18`, with the move to `op-c1b` if T5 closes first; (g) the M0.5 QEMU patch is a throwaway spike-branch patch (6, 3.13) |
| 22 | Time box too small | **Fixed.** M1t 2 weeks, M1a 2 weeks, M1b 1 week, boxed and reported separately |
| 23 | M0.2 method under-specified | **Fixed.** DTrace `pid` offset probes on Legion KVM for executed rejected sites; plugin only for windowed block counts, with the ShellUI hang check named |
| 24 | Clean-room hygiene of the scan output | **Fixed:** outputs are in the private store and cited only there; the tool followed on 2026-11-04 (round 4, item 7). The `kern.proc.ptc` fact gets a console experiment in M2 before K7 depends on it (3.11) |
| 25 | Missing references | **Fixed.** unemulinux (README, `sigsegv.rs`), `tso.rs`, and a paragraph on x86jit against FEXCore (2) |
| 26 | macOS-native rejection | **Fixed.** Option F: it needs a userspace Orbis kernel, which rule 2 rejects; the 4 GiB rule is secondary (2) |
| 27 | ADR framing | **Fixed.** ADR-017 precedent; ADR-010:7 amendment wording (own code in every Sony process); ADR-009 and ADR-017 added to "ADRs touched" |

### Round 3

| # | Point | Disposition |
|---|---|---|
| 1 | The go/no-go has no Amdahl bound; M0.1 need not wait for the trigger | **Fixed.** H1 is restated as a per-frame guest-CPU budget, with G = U + K and the bound G_x ≥ U·r (Summary, 6). M0.1 adds the `profile-997` user/kernel split per process and guest instructions and syscalls per frame. M0.3 adds qemu-user, run as linux-user in an arm64 Linux VM under HVF because qemu-user has no macOS host. `--no-draw` is READ (`main.rs:162-165`), so M0 is trigger-independent, and M0.1 answers H1(a) itself |
| 2 | M0.3(2) compares two different workloads | **Fixed.** READ `architecture.md:32-34` (libkernel and Gnm are HLE) and `workloads.rs:1-12` (micro-kernels). The comparison is normalised: ns per guest instruction × guest instructions per frame on OpenProspero, plus syscalls × t_svc. System-shaped workloads are added. The deciding figure is `Fast` × (1 + the EnTSO cost) |
| 3 | Fault recovery longjmps across Rust frames | **Fixed.** READ `sigsegv.rs:1-18`. No `sigsetjmp`/`longjmp` anywhere. JIT and AOT faults use a landing-pad PC rewrite. Rust paths use probe and copy routines with a fixup table (FreeBSD `pcb_onfault`, `trap.c:401-402`). This is an explicit x86jit API requirement under G1 (3.6) |
| 4 | Clean-room hygiene still open | **Partly fixed outside this round; the rest is assigned.** MEASURED now: `scratch/` is untracked, no longer staged; the README is sanitised; the results README and all six `/private/tmp/s32-isa` copies are in the private store; `/private/tmp/s32-isa` is gone. Remaining: the tool source names Sony modules in 4 lines and skips only `CUSA*`, and `scratch/` is not excluded. These are supervisor steps plus M0.0 (3.16, 6). *Round 4:* the move is done; M0.0 keeps the safeguards |
| 5 | The translator shares the descriptor table | **Accepted; evidence narrowed.** READ: x86jit opens files only behind `X86JIT_PERF_MAP` or `X86JIT_LOCKSTEP`, or in a Linux-only test (`perfmap.rs:62-67`, `lockstep.rs:360-366`, `memory.rs:2138-2143`), not on its normal path. The rule: no translator descriptors after `REGISTER_PROCESS`. The kernel maps both files, the native-table copy refuses descriptor-creating calls, and M1t adds a descriptor-table differential test (3.4) |
| 6 | The RFMEM child is hand-waved | **Fixed.** READ `03-personality.md:186-190`: the child calls `rdup`, then `execve`. Chosen: (a) an AOT-only child, with state the parent pre-allocates and lock-free tables. Fallback: (b) a parent-driven child with a syscall mailbox. Parent pre-translation alone is rejected. M0.2 measures the path, M0.8 checks its coverage, and M5t has a no-allocation test. It blocks M5t (3.9) |
| 7 | The milestone order throws away the amd64 advantage | **Accepted.** The new order is M1t → M2t → M3t (spike) → M4 rewrite → M5t → M6t on amd64 → M7a → M8a → M9a on arm64. Section 6 maps the given milestone list onto it |
| 8 | The gate strategy covers only the spike | **Fixed.** Defined before ADR acceptance: a translated subset in the amd64 gate from M4; a gating arm64 HVF stage from M7a for XI and arm64 changes, run serially; x86jit's suite in the FreeBSD arm64 guest at every pin bump (6) |
| 9 | `MemFlags::trusted()` on every guest access | **Accepted (PLAUSIBLE).** MEASURED 42 uses (36 + 4 + 2); READ `codegen/mod.rs:2548,2566` and `lib.rs:2245-2266`. One failure mode is added: an unused load can be dropped, so a Mono-style null check with dead flags would not fault. G1 now requires a trap code on every guest access and `aligned` only where proven. M1t tests faults on every kind of access and misaligned vector operands (3.6, G1) |
| 10 | The strategic cost is understated | **Fixed.** Rule 5 is cited for the second execution backend (`README.md:26-27`). MEASURED commit rate on the 21 files: 108 of 294, and 23 of 57 in the last 7 days. Risk 5 is raised to HIGH. The ADR-018 outline carries the maintenance estimate and a sunset clause (Contradictions, 5, 6) |
| 11 | The owner's fact and the note disagree on Mono JIT/AOT | **Fixed.** MEASURED: unemups4 has no 533/534 handler. READ `mman.rs:72` and `guest_vm.rs:320-324`: one RWX arena, `mprotect` a no-op. 3.10 reconciles the two terms: they agree on what matters, which is that neither dual-mapped JIT memory nor enforced protections were exercised. M1t gets a named check, "first run under enforced protections" |
| 12 | "JIT runtimes out of scope" rests on an unchecked premise | **Accepted.** It is OPEN with a trigger: the M0.2 probe across a title launch. G8 becomes M6t-blocking if the probe fires or 533–537 are implemented (3.10) |
| 13 | H1(c) is mis-baselined and mis-estimated | **Fixed.** READ `13-environments-build.md:85-87`. The baseline is a Mac TCG no-draw boot (M0.1). The estimate, per process: sub-threshold instructions × interpreter cost + compiled blocks × compile cost, for code the AOT image does not cover (6) |
| 14 | M0.2 misses boot-time execution | **Fixed.** READ `run_s20.py:44-58`. Attach at exec (`proc:::exec-success` + `stop()` + attach) on Legion KVM with the translator's CPUID, plus a translation-time-only plugin on the Mac (6) |
| 15 | Moving the stack top first is backwards | **Accepted.** On arm64, W = `[0, 2^47)` and the stack top stays. The x86jit span change is G15: a seqlock'd or 128-bit watermark (READ `memory.rs:325-337`). Moving the stack top is the ADR's alternative, and only after acceptance (3.3) |
| 16 | Three milestones are missing | **Fixed.** (a) M4, the rewrite as target code; (b) M10, performance closure; (c) checkpoint C1 with a stop rule at M2t (6) |
| 17 | No profiler for translated code | **Fixed.** AOT offset tables are resolved offline. JIT ranges go through `REPORT` SDT probes instead of x86jit's `/tmp` perf map. Frame pointers are kept. hwpmc under HVF is ASSUMED unavailable (3.15) |
| 18 | Apple's TSO is an external dependency with no plan B | **Fixed.** 3.13 and the risk row name plan B (`AcqRel`) and plan B+ (LDAPR/STLR). The Rosetta sunset after macOS 27 is recalled (ASSUMED) and checked in M0.5. MEASURED: the host runs macOS 27.0.1 |
| 19 | The time base has coarse resolution | **Fixed.** MEASURED host timebase 24 MHz (41.7 ns). M0.4 reads the guest's `CNTFRQ_EL0`. A per-vCPU strictly-increasing rule is proposed, with conformance tests in M2t (3.11) |
| 20 | M0.4 tests the wrong artifact | **Fixed.** READ `lib.rs:2271` (`default_libcall_names`). M0.4 builds the static fixed-base variant with explicit libcalls and icache maintenance; AOT object emission avoids `dlsym` (3.16, G16) |
| 21 | M0.7 needs a clean-room safeguard | **Accepted.** READ `main.rs:1315-1316`: only `CUSA*` is skipped. M0.0 adds an allow-list of system paths, a `PPSA*` skip and a refusal of kernel and secure images, before M0.7 |
| 22 | Spike workflow and ADR list | **Mostly done.** The bead exists: `op-xe1.26`, a spike under `op-xe1`, `discovered-from: op-xe1.18` (READ `bd show`). Remaining supervisor steps: close `op-xe1.18` as superseded; update the bead's METHOD; add the risk row and `\| S32 \| op-xe1.26 \|` in the commit with this note (text in 6). ADR-012 and ADR-015 are added to "ADRs touched", and ADR-000 and ADR-016 for the AOT image |
| 23 | The footprint budget is set against `MEM=4G` only | **Fixed.** The budget is per configuration: `MEM=4G` for S24 (`run.sh:35`; the earlier citation `:14` was wrong) and 8 GiB for title runs (`05-memory.md:225`). The shared image counts once (6) |

The critique's confirmations (the `svc` immediate, fasttrap, `MAXDSIZ`, the EnTSO header, the
`AcqRel` codegen, the rustup targets, unemups4's `GUEST_BASE`, the scan output, libkernel offsets,
Sony FIFO priorities) needed no change.

### Owner decisions (2026-11-04)

| Decision | Where it is integrated |
|---|---|
| **AOT hybrid.** System modules translated ahead of time per firmware, titles at run time, JIT fallback | **Design:** 3.17 (needs, key, discovery, image, build location and status); also 3.2, 3.6, 3.9, 3.10 and 3.15. **Gaps and plan:** G10, G20, G21; M0.2(b) and M0.8 (the owner's two M0 measurements: executed system code covered by static discovery, and the one-time cost and size for all 543 modules); M5t, M10; risk 7; ADR-018 point 3. **Refinements:** (1) The "native resolver stubs" item is not needed for speed. The kernel's stubs run only on the unbound-import path (READ `sce_dynlib_plt.c:103-106`), and intrinsics stay optional (3.10). (2) For "never distributed", the owner cited ADR-016. Its 2026-11-03 amendment (owner content processed only inside the VM) is used together with ADR-000 and ADR-012 decisions 4–5, since ADR-016 itself is about saves and packages |
| **Code ownership and repository structure.** No hard fork: x86jit upstream, private `orbis-xlate`, Forgejo mirror, pin, cargo features | **Design:** the 3.16 table, and the location proposal (`runtime/orbis-xlate/` in the OpenProspero repository against a separate repository; the owner decides in ADR-018). **Order:** the ADR and M0 first, nothing created before acceptance. **Elsewhere:** the "Where" column of the gap list; the pin-bump gate step; ADR-018 point 4 |

### Round 4 (2026-11-04, with the supervisor's decisions)

Every READ claim of the critique was opened at its `file:line` before use. Exceptions: QEMU (items
17, 23) and FreeBSD (items 12, 16) were outside this round's sources, so the note cites them as the
review's and marks them ASSUMED or "not re-checked". Line numbers that drifted by one or two were
corrected in place. Supervisor decisions are marked **(S)**.

| # | Point | Decision | Where it landed |
|---|---|---|---|
| 1 | `mfence`/`lfence`/`sfence` lifted as no-ops (CRITICAL) | **Accepted (S): a plain upstream bug, fixed before ADR-018, wrong on x86 hosts too.** Verified: READ `lift/mod.rs:1146-1147`, `spec.md:850`, `ir.rs:13-16`; scan counts re-checked (1,552 in 55; 1,635 in 61). The linear-sweep counts are the review's, not re-run (this round may not scan Sony modules). Revision 4 never said "x86-TSO preserved", so nothing was dropped; a "Not ready" line was added | Summary; 3.13 and the litmus set; G6 (now rank 4, CRITICAL); "Lifted but wrong"; "What is ready"; scanner no-IR flag (3.16, M0.0); P2; risk 6; ADR-018 point 6 |
| 2 | Region-mode GPR flush map has no mechanism | **Accepted, with a correction.** The codegen lines hold. "Regions are what make Celeste fast" is overstated: regions gave 5–8 % of guest execution (READ `unemups4/backlog/tasks/task-219`:62-65), and single-block mode writes GPRs through (`codegen/mod.rs:2784-2788`), so "no regions in system code" is a cheap fallback | 3.6 ("Two holes"); G1; M0.9; M0.3(3); P2 |
| 3 | r ignores S32's correctness costs | **Accepted.** r_c = r × Π(1 + c_i), each c_i from an x86jit variant; `X86JIT_NO_FLAG_ELISION` already bounds the flags cost (READ `lift/mod.rs:859-865`). C2 at M3t re-applies the stop rule | Summary; hypothesis; M0.3(3); M2t; M3t; risk 2 |
| 4 | CPU time is not frame latency; no VM exits | **Accepted.** Critical path of the frame-producing threads (`sched:::on-cpu`/`off-cpu`); new term N_exit · t_exit | Summary; hypothesis; M0.1; M0.6 |
| 5 | AOT image size unbounded | **Accepted.** READ one fault block per access (`codegen/mod.rs:2462-2497`) and README:126-128 (8 KiB per re-translation, a data point only). 3.5–9 GB ASSUMED; bytes per instruction first; profile-guided scope; image in the footprint | Summary; 3.17; G20; M0.8; risk 8; ADR-018 point 3 |
| 6 | M0.3 cannot run on macOS | **Accepted (S).** READ `MAP_FIXED_NOREPLACE` at a fixed low base in unemups4 and unemulinux. All x86jit legs but the bench micro-kernels run in the arm64 Linux VM; `AcqRel`/`FullTso` until M0.5. New finding: headless unemups4 has no frames (READ `commands.md:271-272,293`), so a software Vulkan driver is needed, with a named fallback. Re-estimated at 10 days, then 12 in the check pass below | M0.3; P1; time box |
| 7 | Scanner still exposed | **Done by the supervisor (S) on 2026-11-04.** MEASURED: tool in `s32-orbis-gaps/tool-src/`, `scratch/` gone, worktree clean. Recorded that the scanner never lives in a repository with a public remote; it is no longer planned inside `orbis-xlate`. M0.0 keeps only the safeguards | Inputs; 3.16 (table, hygiene); M0.0; Sources; ADR-018 point 4; appendix rows |
| 8 | Time boxes not derived from scope | **Accepted (S).** P1 (toolchain, 5.5 days) and P2 (x86jit, 10 days) are own milestones. M0 24 days plus P1 (22 before the check pass below added the GPR variants to M0.3(3)); M1t 18 days; arithmetic shown | M0 order; prerequisite table; time box; risk 10 |
| 9 | RFLAGS stale at faults | **Accepted.** READ `lift/mod.rs:778-784,867-897`. Elision runs in `lift_block` (`:300`), which the JIT uses directly and through `lift_region` (`vm.rs:1592`; `lift/mod.rs:704,714`), and in `lift_one` (`:334,349,363`), which the interpreter's `step_one` uses (`interp/mod.rs:57`). So both tiers run IR with elided flags | 3.6; G1; "What is ready"; M1t check |
| 10 | Option (A) overstates the oracle | **Accepted.** READ `ci.yml:1-21` (manual only), `:10-13` (no native leg on aarch64), README:57-60 (MXCSR flags, x87 tag word not compared) | 3.16 (A); gate strategy; risk 9 |
| 11 | Modified x86jit before ADR-018 | **Applied (S):** local branch `spike/orbis-sony-gaps` in `x86jit-orbis-gaps`, never pushed, referenced by path, commit recorded per milestone; upstreaming at acceptance, plain bugs any time | Summary; 3.16; milestones header; ADR-018 point 4 |
| 12 | Shadow-disposition holes | **Accepted** (ASSUMED from FreeBSD semantics; `kern_sig.c` not re-read this round) | 3.6 point 10; M3t |
| 13 | Image placement vs ADR-012/015 | **Applied (S).** READ `ADR-012:19,21-23,69-73`. Separate writable VM-local cache disk, outside the manifest; decision 1 amended explicitly; depends on op-mol.1 | Contradictions; 3.2; 3.16; 3.17; ADRs touched; ADR-018 point 3 |
| 14 | Spike workflow incomplete | **Applied (S).** A plan B bead per failure branch; the bead differences listed; risk row while open; no-go changes chapter 13. The rule cited as `15-risks.md:15-16` is at `:18-19`. The supervisor files the bead text and the row | Header; governance; done-when; "If the hypothesis fails" |
| 15 | MXCSR/FPCR not defined per tier | **Accepted** (design ASSUMED): guest mode in every tier; host FPCR only for translator code; folding off outside the default mode | 3.12; G5 |
| 16 | Cross-thread code publication | **Accepted.** READ `wasmtime-jit-icache-coherence` 28.0.1 in `Cargo.lock:745-746`; `membarrier(2)` on FreeBSD stays ASSUMED; M0.4 checks the crate's path | 3.16 "Unproven"; G16; M0.4 |
| 17 | FreeBSD arm64 under HVF assumed | **Accepted.** M0.4 boots a pinned-tree kernel with 8-vCPU SMP, timers and virtio. The SME lines are the review's, not re-read | M0.4; P1; risk 12 |
| 18 | Frame-pointer claim false | **Accepted.** MEASURED no `preserve_frame_pointers`; READ `is_pic=false` (`lib.rs:2226`). Both become upstream options with measured cost: frame pointers as a run-time c_i in M0.3(3) and r_c; `is_pic` as a size difference in M0.8 | 3.15; 3.16 table; G16; G20; hypothesis (r_c); M0.3(3); M0.8; P2 |
| 19 | Internal threads and `Mutex<Jit>` | **Accepted.** READ `lib.rs:2359-2369`, `guest_vm.rs:88-89`, `06-processes-threads.md:104-109` | 3.4; M1t |
| 20 | GPU fidelity details | **Accepted** as OPEN items for M8a | 3.14; risk 12 |
| 21 | Scan headline includes gated and debug code | **Accepted, with a correction.** MEASURED: removing them takes 65 instructions and 1 module (`libSceRazorCpu`): 2,234 in 101 modules, so the headline is not inflated. New gap G22 | Summary; G22 |
| 22 | Core dumps on arm64 | **Accepted.** READ `imgact_sce.c:73-83` | 3.15; section 5 table |
| 23 | edk2-aarch64 is not a new pin | **Accepted.** The file is the review's MEASURED finding, not re-checked | 3.16 build list |
| 24 | No cheap control experiment | **Accepted.** M0.10 runs single-threaded TCG; that it drops the barriers is ASSUMED and checked first | M0.10; H1(b) plan B bead |

### Check pass on revision 5 (2026-11-04)

Two checkers re-read revision 5 against its sources. Every finding was re-checked at its
`file:line` and fixed in place:

| Item | Finding | Fix |
|---|---|---|
| 1 | "Every tier" was wrong: on arm64 `FullTso` puts a barrier after every guest store, so it hides the fence bug in compiled code (READ `codegen/mod.rs:2560-2570`; `vm.rs:227-228`: x86 tiers are identical). "1,635 in 61" comes from `categories.csv` | Summary; 3.13 (fences, litmus set per tier); M0.3 records the tier |
| 2, 3 | 3.6, M0.9 and r_c said M0.3(3) prices the GPR fallbacks, but M0.3(3) had no variant or time for them. `ret()` is not the only flush: `flush_gprs` also runs before helper calls (READ `codegen/mod.rs:2791-2805`) | 3.6; M0.3(3) gains two variants; M0.9 runs first; r_c takes `AcqRel` from M0.3(2); M0 box 4 + 12 + 8 = 24 days |
| 6 | The M0.3 "Where" sentence left out the Legion legs | M0.3 |
| 7 | The appendix intro called all clean-room steps done; the Sources bullet named the old tool location | Appendix intro; Sources |
| 9 | Line spans off by one; `:334,349,363` are in `lift_one`, not `lift_block` (READ `lift/mod.rs:237,316,778,867`) | 3.6; G1; round 4 row 9 |
| 18 | `is_pic` had no measuring step; frame pointers were missing from r_c | M0.8; r_c |
| 21 | `movntsd` is SSE4A, which the reference profile advertises, and is already in G12's 161 (MEASURED: scan `mnemonics.csv`, `features.csv`) | G22 split into three classes; G12 |
