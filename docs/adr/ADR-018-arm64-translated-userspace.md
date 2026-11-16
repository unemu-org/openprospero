# ADR-018 — Sony userspace translated in-process on an arm64 kernel on the Mac

Status: accepted (owner decision 2026-11-04; accepted before the M0 numbers and before the
prototype, see decision 1)

## Context

- **The goal.** The final goal of the emulator is 60 fps on the Mac (Apple Silicon, MoltenVK).
  Celeste (CUSA11302) is the first reference title. The Mac is the reference host for performance;
  x86 hosts are not the target (`docs/architecture/01-system.md:27-32`, commit `8a9d5551`). At
  60 fps a frame has 16.7 ms.
- **On the Mac, the guest CPU under TCG is the larger limit.** With drawing off
  (`--opgpu-no-draw`), Celeste at the title flips about 1.0 times per second on the Mac under MTTCG
  with 8 vCPUs (MEASURED, run s33ndmac1: flips 150–269 in 116 s, 1.0/s over the last 80 s). The
  same workload under KVM on the Legion flips 41.7 times per second (MEASURED, run s33nd1, last
  3,000 flips). Reading: without any host draw cost, the guest alone is about 60 times short of the
  goal on the Mac. The two hosts differ, so the ratio of about 42 is not TCG's cost alone. Both
  sides of a frame count (`01-system.md:30-32`): the host draw path is a separate gap, and the S33
  Mac replay of a Celeste title frame takes 149–213 ms (MEASURED, S33 `op-1y2.1`).
- **The two cheap TCG controls cannot run on this workload.**
  - The harness refuses 6 vCPUs (to match the 6 performance cores): Sony guests need 8 CPUs, and
    there is no logical-core remapping (MEASURED, `op-xe1.26` notes).
  - Single-threaded TCG (`-accel tcg,thread=single`) boots too slowly to pass the pad login
    (MEASURED, run s33ndmac3). So the note's M0.10 control cannot run on this workload.
  - On an arm64 host, QEMU's HVF accelerates only `aarch64-softmmu` (READ QEMU v11.1.2
    `meson.build:304-309`). An x86-64 guest on the Mac has TCG only.
- **Where TCG spends time.** It translates every guest instruction, the kernel and drivers
  included. Every memory access goes through the soft MMU. On an arm64 host it adds barriers for
  x86 ordering. It pays for system emulation (note section 1). An arm64 kernel under HVF removes
  the kernel's translation, the soft MMU and the system emulation. Sony userspace is still
  translated, so the gain has an Amdahl bound: guest time per frame is at least G_tcg × U × r_c.
  G_tcg is the guest time per frame under TCG, U the userspace share of it on the frame's critical
  path, and r_c x86jit's corrected cost ratio to TCG (note, Summary and section 6). Neither U nor
  r_c is measured.
- **x86jit on this title.** Celeste ran in unemups4 on x86jit with 19.8–22.7 ms of guest execution
  per frame, at 34.6–39 fps, on a Zen 4 Linux host (OWNER, unemups4 `task-227`, cited in the note
  Summary). That was a best case: libkernel and Gnm as HLE Rust, the `Fast` ordering tier, a
  constant `rdtsc` and no-op fences. x86jit expects to be "roughly an order of magnitude slower than
  native for hot code" (READ x86jit `README.md:105-109` at `f1af458`). No measurement shows x86jit
  beating TCG on the Mac.
- **x86jit's state.** About two thirds of the embedder work S32 needs is done upstream: 15 of 24
  plan items finished and 3 in progress at `ceca592` (OWNER, `op-xe1.26.3` notes). The fences are
  still lifted as no-ops, `Mfence | Lfence | Sfence => Ok(false)` (READ x86jit `f1af458`,
  `x86jit-core/src/lift/mod.rs:1500`; unchanged at x86jit `main` `fb45035` of 2026-11-04 21:10,
  `:1558`; upstream item `xj-0w3.1`). `fb45035` adds an embedder `CpuSource` for `rdtsc` (G3)
  (READ).
- **The design exists.** The S32 research note (revision 5, on `main` at `faa735ec`) describes a
  Rosetta-style design: an arm64 kernel under HVF, x86jit inside every Sony process, one versioned
  kernel–translator interface (XI), an AOT image per firmware, and code ownership without a hard
  fork. Its plan: M0 (about 6 weeks with the toolchain), then ADR-018 proposed, accepted after the
  prototype milestones M1t–M3t (note section 6).
- **The owner's choice (2026-11-04).** Go now, without the remaining M0 comparisons. The owner
  answered "path (a), consent to the rest" to the supervisor's proposals of the same message
  (OWNER, `op-xe1.26` notes). The answer covered:
  - ADR-018 written now as the owner's go;
  - M0.3 via unemups4 and M0.10 dropped;
  - measurement on our own prototype;
  - `orbis-xlate` in this repository at `runtime/orbis-xlate/`;
  - x86jit pinned, with a Forgejo mirror and general fixes upstream;
  - a stop rule if the arm64 prototype does not clearly beat TCG on the Mac.

  unemups4 has never run on macOS and is abandoned in favour of OpenProspero (OWNER). S32 moved
  under T8 (`op-1y2`). Points the answer did not state in so many words are marked below as
  supervisor proposals accepted with the rest.
- **What it contradicts** (note, "Contradictions with the architecture", plus chapter 01):
  - chapter 01: one kernel, with nothing above it depending on what runs below it
    (`01-system.md:5-8`); "There is no CPU emulator" (`:38-39`); "Two own processes in userspace,
    no more" (`:40`), while the translator is our own code inside every Sony process; and "only
    personality syscalls and Sony device ioctls" between a Sony process and the kernel (`:56`),
    while the XI control calls are a new interface;
  - one kernel build and one VM image (`13-environments-build.md:5,64`; `02-kernel.md:59`);
  - rule 5, one backend per layer (`docs/architecture/README.md:26-27`);
  - ADR-010's list of own parts (`ADR-010:7`);
  - three stable boundaries (`15-risks.md:15-17`);
  - ADR-003: the machine roles and the Mac's daily gate (`ADR-003:20`); "no change beyond this
    patch" for our QEMU build (`:13`); "No component may depend on QEMU" (`:9`), which binds the
    TSO design;
  - "There is no separate import tool" (`ADR-012:19`);
  - ADR-015's storage layout, which gains the translator binary and the cache disk beside the
    retail-named partitions;
  - chapter 06 (FPU state seeding, signal delivery and thread suspend change hands), chapter 10
    (no DTrace `pid` on arm64) and chapter 12 (a translated subset and an arm64 gate stage).

  This ADR accepts them. The texts are fixed by the follow-up amendments (Consequences).

## Decision

1. **Go, accepted now.** S32 goes ahead by owner decision of 2026-11-04. This replaces the note's
   sequence (proposed after M0, accepted after M3t) and the description of `op-xe1.26.1`. The spike
   `op-xe1.26` stays open for its prototype milestones; decision 10 is its stop rule.
   - **Rejected: TCG only** (the status quo, note option E). It gives about 1.0 flip per second
     with drawing off (s33ndmac1), and neither cheap control runs (Context). TCG stays the gate's
     platform and plan B. Reading: on today's numbers plan B does not reach 60 fps on the Mac; the
     owner decides the next step.
   - **Rejected: QEMU accelerator work.** On Apple Silicon, HVF runs only arm64 guests (READ QEMU
     `meson.build:304-309`), so the x86-64 guest has no hardware accelerator on the Mac. A faster
     TCG for an x86 system guest (a new or deeply changed accelerator) would be a maintained QEMU
     fork, against `ADR-003:13`. It would still translate the kernel and use a soft MMU. TCG tuning
     with stock options stays in plan B.
2. **No more M0 comparisons as preconditions.**
   - M0.3's unemups4 legs (Celeste in unemups4 on the Mac or in an arm64 Linux VM) are not run.
     unemups4 is not stood up on the Mac.
   - M0.10 is dropped: it cannot run this workload (Context).
   - Throughput is measured on our own prototype (decision 10). The prototype answers the other M0
     questions (TSO, the fault-state strategy, AOT size, gate and exit round trips) at the milestone
     that needs them.
3. **Scope.**
   - The Mac (Apple Silicon, HVF) only. Bare-metal arm64 is out of scope.
   - Orbis (PS4 11.00) only. Prospero runs translated only after the PS5 7.00 scan (note M0.7,
     after the scanner safeguards of M0.0).
   - amd64 stays the correctness reference (the native oracle), the gate and the only path on x86
     hosts (the Legion under KVM, the BC-250 on bare metal).
4. **Model: a translator inside each Sony process** (note section 2, option A; design ASSUMED, the
   prototype settles it).
   - **Exec.** `imgact_sce` keeps everything it does today. It also maps the translator (a static
     ELF at a fixed base) and the translation image (decision 7) above the translator floor, and
     starts the thread at the translator's entry. `p_sysent` stays an Orbis sysvec: Orbis-arm64 on
     the Mac, Orbis-amd64 in a translated mode for the oracle (decision 5). Dynlib stays in the
     kernel (ADR-004); `imgact_binmisc` is not used.
   - **Address space** (note 3.3; a supervisor proposal accepted with the rest, 2026-11-04).
     Guest VA equals host VA. On arm64, Sony mappings live in W = `[0, 2^47)`, amd64's user range;
     the translator lives in `[2^47, 2^48)`. The Sony stack top stays 0x7fffffffc000. Only Orbis
     calls create, remove or re-protect mappings in W. This needs an x86jit span above 16 TiB (G15,
     upstream). Rejected: the retail stack top 0x7eeffc000 to keep W at 16 TiB or less. It would move a stack top that was kept on purpose
     (`docs/research/m2-self-entry.md:292-296`), for no S32 need (note 3.3).
   - **XI, one versioned interface** between the kernel and the translator (note 3.0). It has four
     parts: the syscall gate (a tag in the number register; guest calls go to the Orbis table,
     control calls to XI, untagged calls to a native-table copy), the control calls, the shared
     layouts and the kernel behaviour. The guest can never produce a control tag.
   - **XI is our protocol, not a Sony fact.** One specification document. The kernel's C header is
     the single source of its layouts; the Rust side mirrors it, and a test compares every size and
     offset. It does not go into `contracts/` (ADR-009). The XI layouts hold x86 architectural
     state, not x86jit internals.
   - **Sony layouts stay in the kernel.** The kernel keeps building the measured Sony signal frame
     and the 634 context. It reads the guest registers from the XI context block instead of the
     amd64 trapframe.
   - **Rejected: full-system x86jit** (x86jit in place of TCG under the whole amd64 guest). x86jit
     is a user-mode engine: OS emulation, devices and loaders are the embedder's job (READ x86jit
     `README.md:20`); page protections are advisory (`:129`); protected-mode segmentation has no
     descriptor model (`:125`). A system mode means writing an MMU, privileged state, interrupts
     and devices, which is QEMU's system mode again. It would also keep the kernel translation and
     the soft MMU that S32 removes.
   - **Rejected for now: FEX** (FEXCore as the in-process translator on FreeBSD). FEX is mature
     (production use, LRCPC and hardware TSO support, signal deferral), but its frontend is a
     Linux-syscall emulator. x86jit fits better (note section 2):
     - its core is guest-agnostic with a return-based `Exit` API, the shape XI needs;
     - it runs on x86-64 hosts too, which makes the amd64 oracle of decision 5 possible;
     - it is pure Rust with a differential oracle, and it already runs a Sony title;
     - it is the owner's.

     FEX was not evaluated in depth. If the stop rule fires on x86jit's throughput, a spike
     "FEXCore as the in-process translator on FreeBSD (evaluation)" is the optional next step,
     only if the owner still wants the path.
   - **Rejected: other placements of the translator** (note section 2).
     - An `imgact_binmisc` interpreter (option B) gives up `imgact_sce`, against ADR-004.
     - A separate translator process per Sony process (C) sends every syscall, fault and signal
       across processes.
     - A translator in the kernel (D) makes the JIT, its code cache and fault recovery kernel code;
       x86jit is `std` Rust with `mmap`/`mprotect`.
     - Translating on macOS itself (F) has no FreeBSD kernel, so the Orbis personality would be
       rewritten in userspace, against rule 2.
5. **Build order (a).**
   - **First, the embedder prototype on the amd64 kernel:** M1t (`op-xe1.26.4`), M2t
     (`op-xe1.26.5`), M3t (`op-xe1.26.6`). A test-only exec knob starts a process translated on
     Orbis-amd64. The knob is justified as the oracle: the same image also runs natively, and DTrace
     `pid`, the full gate and Legion KVM are available. On amd64 the translator sits in a hole of
     the 47-bit space, so a wild guest pointer there hits the translator instead of faulting. That
     is accepted for the oracle mode only.
   - **In parallel:** the arm64 toolchain P1 (`op-xe1.26.2`) and an arm64 boot of our kernel under
     HVF on the Mac, M0.4 (`op-xe1.26.14`).
   - **Then the target code on amd64** (note section 6): M4 (`op-xe1.26.7`), the prototype
     rewritten as reviewed code; M5t (`op-xe1.26.8`), SysCore boot to ShellUI's launch; M6t
     (`op-xe1.26.9`), ShellUI and Mono.
   - **Then the arm64 port,** for the arm64 deltas only: M7a–M9a (`op-xe1.26.10`–`op-xe1.26.12`).
   - Heavy runs stay one at a time (note section 6).
6. **Code ownership: no hard fork.**
   - **x86jit stays upstream** (`unemu-org/x86jit`, `MIT OR Apache-2.0`, READ `Cargo.toml:14`).
     OpenProspero uses one exact commit, pinned in `tools/pins`. The build refuses any other
     commit, as it does for FreeBSD and QEMU (`tools/pins:3-6`). A mirror on the orbkit-dev Forgejo
     holds short-lived branches that are merged upstream. Use-case optimisations are cargo features
     of the same core, for example compiling out lift paths that the Jaguar lacks. A fork needs a
     new ADR.
   - **General fixes go to x86jit,** with SDM/APM-only task text, under x86jit's differential
     oracle. The fence fix comes first; it is a plain bug for every embedder.
   - **Orbis-specific code goes to the `orbis-xlate` embedder, at `runtime/orbis-xlate/` in this
     repository** (supervisor proposal, accepted by the owner 2026-11-04). It is one half of the XI
     contract with `sys/compat/orbis`. So the C header and its Rust mirror change in one commit,
     under one gate run, and no pin is needed between two private repositories. It holds the XI
     client, the CPUID reference profile as data, the virtual TSC, the AOT cache policy and its
     builder, Sony-specific static discovery and the Sony-module conformance tests. Its code is BSD
     (ADR-007).
   - **Sony-derived data never goes upstream or into this repository.** x86jit gets only
     SDM/APM-level changes. This repository may get a public mirror (CLAUDE.md, "Git"; note 3.16),
     so `runtime/orbis-xlate/` holds no Sony bytes, addresses or disassembly, including in its
     conformance tests and discovery heuristics. Private data stays in the private store. The
     `orbis-gaps` scanner names Sony modules. It stays in the private store and never lives in a
     repository with a public remote.
   - **Review.** x86jit is a pinned external dependency (note 3.16, option A). Note 3.16 left the
     choice to the owner in this ADR; option A is a supervisor proposal accepted with the rest,
     2026-11-04. OpenProspero reviews `orbis-xlate` and the kernel side. x86jit's oracle runs on
     manual trigger only, has no real-CPU leg on aarch64, and cannot see no-ops or ordering (note
     3.16). So every pin bump also runs: x86jit's suite in the FreeBSD arm64 guest; the audit list
     of approximate and no-op lifts (prefetch, `ldmxcsr`, `stmxcsr`'s constant, the fences, `emms`,
     the constant `rdtsc`); and `orbis-xlate`'s conformance tests.
   - **From now on** upstreaming starts, and the mirror and the pin may be created. The crate is
     created by the M4 beads, after the prototype. Prototype x86jit changes that are not upstream
     yet stay on the local branch `spike/orbis-sony-gaps`.
7. **AOT hybrid** (note 3.17).
   - **What.** Sony system libraries and executables are translated ahead of time, once per
     firmware version and host target, into one translation image. Titles are translated at run
     time. The JIT is the fallback for code that discovery misses, for code generated at run time,
     and for the resolver and PLT stubs the kernel writes.
   - **Key.** The module file's SHA-256 (the one the ADR-012 manifest records), the x86jit pin, the
     codegen flags (host target, ordering tier, guest CPU profile) and the XI version. At bind time
     the translator also checks a hash of the loaded RX bytes. A mismatch means JIT, never a wrong
     translation. A test mode runs AOT and JIT in lockstep.
   - **Scope.** The system code seen executing, plus what static discovery reaches from it, within a
     size threshold the owner sets. The size for all 543 modules has no bound today (ASSUMED
     3.5–9 GB, note 3.17).
   - **Placement.** An `orbis-xlate` tool builds the image inside the VM, from the owner's own
     firmware, after the archive intake and manifest check (ADR-012; `op-mol.1`, not built yet). The
     image lives on a separate writable VM-local cache disk, outside the firmware manifest and
     outside the system image; the firmware trees are read-only (ADR-012 amendment 2026-10-26).
     `imgact_sce` maps it read-only and executable, and processes share it through the page cache.
     It is never committed, never part of the system image and never distributed (ADR-000; ADR-012
     decisions 4 and 5; ADR-016 amendment 2026-11-03 (later), `ADR-016:132`). Deleting the disk
     costs only a rebuild.
   - **The translator binary** is our own code. It ships in the system image, outside the Sony jail
     tree and the retail-named partitions; `imgact_sce` opens it by a fixed path in prison0's
     namespace (ASSUMED, settled in M1t; note 3.2).
   - **Titles.** Translating a title's static code at install time is performance work for M10
     (`op-xe1.26.13`). Our tools never inspect title code; the translator only translates it.
   - OPEN: how the prototype gets an image before the intake exists (M5t, `op-xe1.26.8`).
8. **Memory ordering.**
   - `mfence`, `lfence` and `sfence` as a full barrier in every tier is a precondition for any
     translated run of Sony code.
   - On the Mac, hardware TSO comes from Apple's EnTSO, set per vCPU by a QEMU patch (ASSUMED,
     verified in M8a). The kernel publishes the TSO state to the translator at registration;
     without TSO the translator uses the `AcqRel` tier. TSO correctness never depends silently on
     QEMU.
9. **Gate and code states.**
   - The amd64 native gate (`tools/check.sh all`) is unchanged and stays the daily gate. The Mac
     keeps its amd64 TCG VM for it; the arm64 HVF VM is for drawing and performance runs. The note
     left this choice, or moving the daily gate to the Legion, to this ADR; this is a supervisor
     proposal accepted with the rest, 2026-11-04.
   - From M4: a translated subset inside the amd64 gate. The Orbis image fixtures run natively and
     translated on the same image, and a divergence fails the gate.
   - From M7a: an arm64 HVF gate stage for every change to XI, `orbis-xlate`, the arm64 sysvec or
     other arm64 code. It runs after the amd64 gate (one heavy job). Every gate run cross-builds
     the kernel and `orbis.ko` for arm64.
   - Spike code stays on `spike/s32-arm64-x86jit` (CLAUDE.md). Target code is written through the
     M4 beads (`op-xe1.26.7` and its children) with review. Prototype code never counts towards a
     Definition of Done.
10. **Stop rule.**
    - **Measure** (the metric and the deadline are a supervisor proposal accepted with the rest,
      2026-11-04). Celeste flips per second at the title without drawing (`--opgpu-no-draw`),
      measured on the Mac: translated on arm64 under HVF, against TCG on the same workload and
      harness (today about 1.0/s, s33ndmac1). The measurement is due at M9a (`op-xe1.26.12`) at the
      latest.
    - **Flip counter.** s33ndmac1 and s33nd1 counted flips with the cadence lines (`phase=flip`
      with timestamps). They exist only on `spike/s33-gpu-resident` (READ
      `graphics/runtime/src/vhost.rs:80` at `35b53321`; absent at `8a9d5551`). They move to main as
      target code before the measurement (`op-1y2.6`). M9a's done-when, which measured G_x per
      gameplay frame against TCG, is updated to this metric by the supervisor (Consequences, bead
      steps).
    - **Rule.** If the arm64 prototype does not clearly beat TCG, the owner revisits this decision.
      The owner judges "clearly"; no factor is fixed here (part of the same supervisor proposal).
    - **Plan B.** TCG tuning plus KVM hosts for heavy runs (the note's plan B bead "Mac heavy runs",
      without the M0.10 control).
    - This replaces the note's fixed factor in H1(b) and its projected stop rule at C1 and C2 as the
      decision point. C1 (M2t) and C2 (M3t) still report their projections, and the owner may apply
      the rule early on them.

## Consequences

- **What changes on the Mac.** The kernel, drivers and page tables run natively; there is no soft
  MMU; hardware TSO is possible; the GPU path stays as it is (ASSUMED gains, note section 1). Sony
  userspace still runs translated, so the gain is bounded by its share of the frame. The one x86jit
  data point on Celeste (19.8–22.7 ms of guest execution per frame on Zen 4, a best case) is above
  the 16.7 ms of a 60 fps frame, so the goal also needs M10's performance work (`op-xe1.26.13`).
- **Costs accepted.**
  - A second kernel build and VM image (arm64, for the Mac), and a second execution backend for all
    Sony userspace. Every kernel change that touches registers, signals, threads, suspend, fork,
    mmap/W or time needs an XI path and tests in both modes. MEASURED (note section 5, at
    `8ddab5b6`): 108 of the 294 commits since 2026-10-16 touched the 21 files that change, and 23 of
    the 57 commits in the last 7 days did.
  - New parts under ADR-010: the translator runtime (own code inside every Sony process, not a
    process), XI (a fourth stable boundary), the arm64 image, the translation image (a new data
    format) and `orbis-xlate`. Rule 5 gets an explicit exception: two execution backends for Sony
    userspace and two kernel configurations. The justification is the measured Mac gap (Context).
  - Observers based on fasttrap (DTrace `pid`) stay amd64-only; the arm64 setup needs replacements
    (note 3.15).
  - The Mac holds two setups: the gated amd64 TCG VM and the arm64 HVF VM for drawing.
  - The gate grows: the translated subset from M4, the arm64 stage from M7a, and the pin-bump steps.
  - x86jit's about 52,000 lines are not reviewed line by line; the conditions of decision 6 stand in
    for that review.
  - OPEN: the M4–M10 estimate and the maintenance estimate that the note gives this ADR to carry
    (note section 6, Time box and risk 5). They are derived from M1t's pace and added here by
    amendment.
- **Follow-up amendments** (not done in this ADR; each is its own change):
  - **Chapter 01:** the goal's one kernel with nothing above it depending on what runs below it
    (`01-system.md:5-8`); "There is no CPU emulator" and the layer diagram (`:23,38-39`); "Two own
    processes in userspace, no more" (`:40`), beside the translator as own code inside every Sony
    process; the Sony process ↔ kernel interface (`:56`), which gains the XI control calls. On the
    Mac, Sony code runs translated inside its process. Not in the note's list: the note
    (`faa735ec`) predates the 60 fps goal (`8a9d5551`).
  - **Chapter 02** (`:59`): one tree, two architectures; `COMPAT_FREEBSD10` in the arm64
    configuration.
  - **Chapter 03:** XI, signals, 53, 416, 455, fork and the RFMEM child.
  - **Chapter 05:** W as the x86 lower half on arm64.
  - **Chapter 06:** FPU state seeding, signal delivery and thread suspend change hands.
  - **Chapter 09:** the HVF device path (vhost-user on `aarch64-softmmu`).
  - **Chapter 10:** the observers lost on arm64, their replacements, profiling of translated code.
  - **Chapter 12:** the translated subset, the arm64 stage, the pin-bump steps.
  - **Chapter 13** (`:5`, `:64`): the arm64 build, image and toolchain; the x86jit pin; the
    translation image after the intake; the two Mac setups.
  - **`15-risks.md`:** XI as a fourth stable boundary (`:15-17`); the S32 row (`:76`) records go,
    the dropped M0 steps, the stop rule and plan B.
  - **`docs/architecture/README.md`:** the rule 5 exception (`:26-27`) and the inventory of moving
    parts.
  - **ADR-002:** Orbis stays a separate sysentvec, with an Orbis-arm64 variant and a translated mode
    on Orbis-amd64.
  - **ADR-003:** machine roles (the Mac: arm64/HVF for drawing and performance, amd64/TCG for the
    gate; the Legion and the BC-250 stay amd64); the `aarch64-softmmu` build; a further QEMU patch
    (EnTSO), beside `vhost-user-kick-pipe` and the optional `vhost-user-base-reconnect`
    (`tools/pins:22-23`).
  - **ADR-004:** dynlib stays in the kernel; why `imgact_binmisc` is not used.
  - **ADR-007:** x86jit (`MIT OR Apache-2.0`) as a pinned dependency; `orbis-xlate` under BSD.
  - **ADR-008:** unemups4 and unemulinux are reference only for S32; the owner's statement of
    2026-11-04 that unemups4 is abandoned in favour of OpenProspero.
  - **ADR-009:** XI is not a Sony fact and stays out of `contracts/`.
  - **ADR-010:** the inventory and the rule 5 exception above.
  - **ADR-011:** the EnTSO QEMU patch in the register; the arm64 `call_trapsignal` hook only if the
    shadow dispositions fail; the internal-interface checklist gains the arm64 and XI uses.
  - **ADR-012:** decision 1 amended (an image builder runs after the intake); the cache disk outside
    the manifest; the dependency on `op-mol.1`.
  - **ADR-013:** fork semantics unchanged, entered through `FORK_PREPARE`.
  - **ADR-015:** where the translator binary and the cache disk sit beside the retail-named
    partitions.
  - **ADR-000 and ADR-016:** the translation image is derived Sony content, private and VM-local.
  - **ADR-017** needs no change; it is the precedent for own code inside a Sony process.
- **Bead steps** (supervisor):
  - `op-xe1.26.1` closes naming this ADR;
  - `op-xe1.26`'s hypothesis, method, done-when and time box follow decisions 1, 2 and 10;
  - M4 (`op-xe1.26.7`) depends on M3t (`op-xe1.26.6`), so closing `op-xe1.26.1` makes no target
    code ready before the prototype exists (decision 5; CLAUDE.md, "Spike code stays on its
    branch"). The M4 children `op-xe1.26.7.1`–`.17` are blocked only by `op-xe1.26.1` (MEASURED,
    `bd blocked`), so each also gets a dependency on M3t;
  - M9a's (`op-xe1.26.12`) done-when names the decision 10 metric;
  - `op-1y2.6` brings the cadence lines to main as target code before the measurement.

## Amendments

- **2026-11-05, decision 5: the guest view on the amd64 oracle reaches the Sony stack (owner
  decision, M2t).** The original libkernel reads argc, argv and auxv on the Sony stack at
  0x7fffffffc000, so the translator's identity window rises from 2^40 to `vm_map_max` (x86jit
  `69c0305` allows spans to 2^47). The window then contains the translator band
  `[0x7e0000000000, 0x7f0000000000)` as well as the hole. Both are left out of x86jit's region
  table: instruction fetch, interpreter accesses, atomics and the translator's own copies there
  fault as native code would (SIGSEGV), through a kernel rule in `RAISE_TRAP`. Compiled inline and
  helper data accesses are bounded only by the span, so a wild Sony pointer into the hole or the
  band reaches translator memory without a fault. That is accepted for the oracle mode, at no
  per-access cost, until x86jit honours excluded ranges in every tier (an x86jit ask with a measured
  cost). The design is in the private M2t slice-1 note; the named gap goes into `XI.md`.
- **2026-11-05, decision 5: M7a's build half runs in parallel (owner decision).** The arm64
  compile and link repairs that do not need guest state in XI start now as target code, beside
  M2t–M6t. The XI-dependent repairs and the rest of M7a wait for M4. Validation stays serial (note
  section 6, amendment 2026-11-05).
- **2026-11-05, decision 8: Sony code under the fence-fixed pin (owner decision).** x86jit
  `69c0305` contains the fence fix `xj-0w3.1`. The interpreter still ignores the ordering tier
  (`xj-0w3.6`) and helper accesses have no barriers (`xj-0w3.7`). On the amd64 oracle the host is
  TSO, so both M2t images may run translated now: the single-threaded libkernel-init image and the
  two-thread `scePthreadCreate` image. On arm64 without EnTSO, decision 8's `AcqRel` rule still
  needs `xj-0w3.6` and `xj-0w3.7`.
- **2026-11-05, decision 5: M7a-1 isolates host amd64 code.** `SCE_HOST_AMD64` means
  host amd64, where native trapframes, mcontexts and FPU areas hold x86 user state. Test it with
  `defined()`. arm64 branches refuse until XI exists. M4 adds `sce_xi_translated()` branches
  inside the amd64 paths for the translated oracle and replaces the arm64 placeholders;
  `grep -rn SCE_HOST_AMD64 kernel/sys` is the work list. `MACHINE_CPUARCH` selects
  `orbis_signal.c` only on amd64. arm64 publishes no Orbis sysentvec before M4, so `imgact_sce`
  returns `ENOEXEC`; constructing it from the static native arm64 sysvec stays open for M4.
  The loader preloads `orbis.ko` on both architectures. Late `kldload` stays refused to preserve
  activator order. Per-architecture directories wait for M4; no `kernel/sys/<arch>/` directory
  may mirror a FreeBSD include path. C16 uses `get_cyclecount()` with a host frequency.
  Ordering gaps O01–O10 are outside M7a-1. Results: `docs/research/s32-arm64-audits.md`, section 8.
- **2026-11-09, milestone order: arm64 first (owner decision).** The amd64-first order built and
  verified translation on a host that does not need it, under TCG emulation, while the target
  host ran no Sony process. The order changes:
  1. M3t closes on the evidence it has: the narrowed M3t-3 core passes 125/125 (V13, x86jit
     `e0be30d`), the full Mac gate passes apart from named NOT EXERCISED gaps, and the remaining
     gaps go to the risk map. No further amd64-only verification work.
  2. **A1, arm64 personality on the prototype.** An Orbis sysentvec on arm64, built from the static
     native arm64 sysvec, and the XI kernel parts that are amd64-only today: signal delivery and
     sigreturn, the 634 snapshot, the lazy-bind RIP check, 417 and the 165 FS base. Work list:
     `grep -rn SCE_HOST_AMD64 kernel/sys`. This happens on the spike branch; the M4 target-code
     rewrite and review follow once the arm64 path runs, and spike code still does not reach
     `main` without that review.
  3. **A2, translated tests on arm64.** The existing translated fixtures run on the Mac under HVF at
     native speed. The Legion KVM host runs the native oracle (native Sony runs with the reference
     CPU profile) and bisects mismatches between the translator and arm64 deltas (decision 8:
     `xj-0w3.6` and `xj-0w3.7` move onto the critical path).
  4. SysCore and ShellUI come up translated directly on arm64 (M8a). M5t and M6t on amd64 are
     dropped as separate milestones. M3t-4 (the rfork(RFMEM) child on the x86jit restricted
     interpreter, x86jit decision-15) serves both architectures.
  5. The amd64 TCG full gate becomes a rare reference run. Development runs go to Legion KVM and
     to the Mac under HVF.

- **2026-11-10, M8a on the prototype: SysCore to the ShellUI home menu on arm64 (supervisor
  decisions under the arm64-first order, spike branch `spike/s32-arm64`).** Original 11.00
  mini-syscore, SceSysAvControl, SceSysCore, ShellCore, ShellUI and their daemons run translated
  under HVF; ShellUI renders through the Mac GPU backend and a scripted pad logs in to the home
  menu (`docs/research/s32-m8a-syscore-arm64.md`). The decisions that made it run:
  1. **System boot translates every Sony image.** `debug.sce_xlate.exec_translate_all` (default
     0) selects translation for Sony images without an exec manifest row; rows keep their
     decision. Authored test chains stay strict. A default for production boots comes with M4.
  2. **Translated execution is interpreter-first.** Eager foreground compilation was compile-bound
     (x86jit measures about 50x slower than its interpreter on run-once code) and made ShellUI
     miss ShellCore's heartbeat. `XI_START_TIER_BG` with a log2 threshold (N = 32 today) interprets
     blocks first and tiers up in the background, without regions. It is selected through the
     start flags until it becomes the default.
  3. **The process clock on arm64 uses the counter translated RDTSC returns.** `kern.proc.ptc`,
     `machdep.tsc_freq` and clock 15 use CNTVCT_EL0 at CNTFRQ_EL0 (24 MHz under HVF). Sony code
     divides by this frequency; zero killed SceSysAvControl. An x86-like TSC frequency stays open.
  4. **x86 protection semantics for translated mappings.** x86 cannot express write-only or
     execute-only pages, so 477, 74 and 379 add native PROT_READ when write or execute is
     requested; Sony metadata keeps the requested protection. `mlockall`/`munlockall` succeed
     without wiring, because the vmspace also holds the translator's mappings. Guest placement on
     arm64 stays above `XI_GUEST_MINUSER` (0x10000), the runtime identity view's floor.
  5. **GPU on arm64 reuses the amd64 vhost-user path unchanged.** Type-3 dmem gets write-back host
     backing on arm64, where write-combining is device-like memory.
  6. **x86jit pin `56dc9c2`**, the code-memory stopgap. Translated system processes still hold
     several GiB of translator memory (ShellUI about 5 GiB); the Cranelift upgrade with an x86jit
     code-memory provider (x86jit decision-17) is the fix. Runs use 32 GiB guests until then.
  The prototype code stays on the spike branch; M4 rewrites and reviews it as target code.
- **2026-11-10, M9a on the prototype: Celeste to its title screen on arm64 (supervisor decisions
  under the arm64-first order, spike branch `spike/s32-arm64`).** The owner's Celeste dump runs
  translated under HVF through the S24 development session and draws its animated title on the Mac
  (`docs/research/s32-m9a-celeste-arm64.md`). Measured at the title: about 1.8 flips per second,
  each frame about 240 ms of Mac GPU backend work and about 325 ms of guest time.
  1. **The S24 development session runs on arm64.** `dev up/deploy/pad/logs/down` reuse the arm64
     run path; the app tree is a read-only virtio-9p export and the original LNC launches it.
     The prison0 command shell has its own virtio serial port (`/dev/ttyV0.2`) because QEMU drops
     virtio serial output while no client is connected to the port's socket; results stay on the
     file-backed port 1. Kernel reload and module overlays stay refused on arm64.
  2. **Translator memory is reported per process.** x86jit `bfc6930` adds `Vm::memory_stats()`;
     translated processes send it as `XI_REPORT_MEM` (kind 59, one record per field, a lifetime
     token and sequence in `c`) at most every 10 s and at exit. The first numbers point at two
     x86jit faults: the fault-metadata code map (xj-2jb.7) and recompilation after victim-free
     invalidations (xj-2jb.8). The tier-up threshold stays at N = 32 until both are pinned.
  3. **Code coherence is range-based (2026-11-10 evening).** The translator no longer drops a
     process's whole code cache after mapping-class syscalls. It derives ranges from syscall
     arguments, follows direct-memory aliases through a per-process provenance map, and reads a
     kernel loader completion record after dynlib loads and unloads (XI CTL 17, sequence in
     `xc_aux[0]`). Batch map, truncation, `setrlimit(RLIMIT_STACK)`, unidentified shared
     backing and anything uncertain still flush fully. `XI_REPORT_MEM` grows to field ids
     1-59 (`docs/research/s32-translator-memory.md`).
  4. **Guest RAM for the GPU path lives in POSIX shm on macOS** (`memory-backend-shm`, as chapter
     09 specifies). A shared file on the private USB volume panicked the Mac. Arm64 runs use
     16 GiB guests; the target is the native 8 GiB.

- **2026-11-16: the S32 prototype is promoted to `main` (owner decision).** Owner: "Dziwne, gałąź
  arm to powinna już być na main moim zdaniem", then the choice of promotion with hardening in
  place. Every Celeste measurement since 2026-11-09 ran on the S32 integration branch
  (`spike/s32-arm64` and its successors), while `main` kept only the amd64 path that runs at about
  one flip per second on the Mac. The integration branch (XI in the kernel, `runtime/orbis-xlate`,
  `tools/s32`, the translated test groups and the S32 research notes) is merged into `main` as
  spike prototype code, an exception to the S02 rule in CLAUDE.md. M4 (`op-xe1.26.7`) no longer
  rewrites the embedder: it hardens the prototype in place, area by area, with a findings log in
  `docs/research/`, as for the prototypes merged before S02. Prototype code still counts towards no
  Definition of Done until that review passes. x86jit stays an external checkout at the pin in
  `runtime/orbis-xlate/X86JIT_COMMIT`.

## Re-evaluation

- The stop rule of decision 10.
- Sunset: if the arm64 setup is not used for drawing runs for N weeks, or its gate stage stays red
  for more than M days, the translated mode is removed and this ADR returns to proposed. The owner
  sets N and M (OPEN).
- No hardware TSO under HVF, or Apple withdraws the EnTSO API: `AcqRel` lowered to LDAPR/STLR
  upstream, then measure again.
- The AOT image cannot be made correct or small enough: JIT only, with background tier-up, judged
  on boot time.
- Exact guest state at faults has no affordable strategy, or signals and 634 cannot be split between
  the kernel and the translator: stop; plan B of decision 10.
- An x86jit optimisation that truly conflicts with the core's generality: a fork only through a new
  ADR.
- Prospero: the PS5 7.00 scan comes before Prospero runs translated.

## Sources

- `docs/research/s32-arm64-x86jit.md` (revision 5, `faa735ec`): Summary; "Contradictions with the
  architecture"; sections 1, 2, 3.0, 3.2, 3.3, 3.15, 3.16, 3.17, 5; section 6 (milestones, gate
  strategy, time box, risks, "If the hypothesis fails", "ADRs touched", "Proposed ADR-018").
- `docs/architecture/01-system.md:5-8,23,27-32,38-40,56`; `02-kernel.md:59`;
  `13-environments-build.md:5,64`; `15-risks.md:15-17,76`; `README.md:26-27`;
  `docs/research/m2-self-entry.md:292-296`; `tools/pins:3-6,22-23`.
- `graphics/runtime/src/vhost.rs:80` on `spike/s33-gpu-resident` (`35b53321`), the cadence lines.
- ADR-000, ADR-002, ADR-003 (`:9,13,20`), ADR-004, ADR-007, ADR-008, ADR-009, ADR-010, ADR-011,
  ADR-012, ADR-013, ADR-015, ADR-016 (`:132`), ADR-017.
- Beads: `op-xe1.26` (notes of 2026-11-04: runs s33ndmac1 and s33ndmac3, the 6-vCPU refusal, the
  owner decisions and the owner's answer), `op-xe1.26.1`, `op-xe1.26.3` (x86jit state at
  `ceca592`), `op-xe1.26.6`, `op-xe1.26.7`, `op-xe1.26.12`, `op-xe1.26.14`, `op-1y2`, `op-1y2.1`
  (runs s33nd1 and s33ndmac1), `op-1y2.6`, `op-xe1.18`.
- x86jit `f1af458` (2026-11-04, read-only): `README.md:20,105-109,125,129`; `Cargo.toml:14`;
  `x86jit-core/src/lift/mod.rs:1499-1500`. x86jit `main` `fb45035` (2026-11-04 21:10, read-only):
  `x86jit-core/src/lift/mod.rs:1558`; the `CpuSource` commit itself.
- QEMU v11.1.2 `4fc49f4` (pinned): `meson.build:304-317` (HVF targets per host CPU).

---
