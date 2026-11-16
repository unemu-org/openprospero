# 15 — Risks and spikes

The goal of the spikes is that the architecture does not change during the build in a way that
forces rework of half the system. Every decision in this directory that may turn out to be wrong
has a spike that checks it **before** code depends on it.

## How spikes protect the architecture

1. **Every risky decision has a spike that can overturn it.** The table below maps a decision to a
   spike, the consequence of failure and plan B. A decision without a spike is one whose risk we
   rated as low.
2. **Spikes with the largest reach go first.** A spike whose failure changes the boundary between
   large parts of the system (kernel ↔ userspace, GPU protocol) goes before a spike whose failure
   changes one file.
3. **We close changes behind stable boundaries.** Three boundaries are treated as contracts from day
   one: the personality syscall table, the GPU device protocol and the `contracts/` format. If a
   spike overturns a decision on one side of a boundary, the other side does not change.
4. **A spike ends with a document change.** The result goes into an architecture chapter or into an
   ADR. Only then can code depend on the decision.

## Foundations

Spikes share four tools (foundations, also in beads). We build them once, before the spikes, and they
stay in the project as test infrastructure.

| # | Foundation | Used by | Stays as |
|---|---|---|---|
| F1 | Differential experiments (`op-5ry.1`) | S01–S07, S13, S15 | Reference tests |
| F2 | Kernel interface map (ATL-88) (`op-5ry.2`) | S01–S03, S05, S06, S13, S15, S18 | Source of `contracts/` |
| F3 | Kernel laboratory (`op-5ry.3`) (includes S08 and S17) | S04, S05, S07, S18 | Seed of M1 |
| F4 | PM4 dump replayer (`op-5ry.4`) | S01, S10, S11 | `opgpu` regression tests |

## Risk map

Scope: **large** — changes the boundary between parts of the system or adds a moving part;
**medium** — changes one chapter; **small** — changes data or the environment.

| Decision (chapter) | Spike | If the hypothesis fails | Plan B | Scope |
|---|---|---|---|---|
| Sony state across fork (03, ADR-013) | op-s98.9 | A spawned child needs Sony handle tables from the parent, or Sony accounts direct memory differently after a copying fork | Copy the handle tables selected by a console measurement; replace the `EBUSY` rule by the measured accounting | medium |
| Kernel does not interpret PM4; one GPU protocol (09) | S01 | **Confirmed with a refinement:** the kernel decodes only IB packets from the ioctl and masks their garbage bits; a `dce` driver and a doorbell side for compute are added | The `gc` driver emulates this part; the protocol carries ready packets | large |
| Dynlib in the kernel (04) | S04 | **Confirmed:** libkernel has no relocation code; the Sony kernel does it in 599; prototype ~1.2 thousand lines | Helper in userspace behind the same syscall contract | large |
| Sony IPMI on FreeBSD mechanisms; services for the title (08) | S22 (`op-5ry.57`) | **Resolved (T2, 2026-10-26):** IPMI steps 1–8 run in `sys/compat/sce` with retail-measured semantics, and the whole original SysCore/ShellCore chain starts (chapter 08 "T2 reached"). Original question: IPMI requires kernel behavior outside `sys/compat`, or the title needs the whole SysCore/ShellCore chain | Hook in the kernel (ADR-011) or a full start of Sony services | large |
| Sony init without PID 1, under the supervisor (08) | S15 | **Resolved (ADR-015, 2026-10-26):** the original `mini-syscore.elf` runs in the jail without being PID 1 and starts SysCore; no supervisor needed for the boot. Original question: init requires PID 1 or features the jail does not give | Init as PID 1 in a separate instance (VM or jail with Sony `init`) | large |
| GPU runtime from unemups4 (09) | S11 | **Confirmed with a refactor** (2–3 thousand lines in unemups4); the triangle renders outside the emulator on MoltenVK | New input layer; decoder and recompiler from unemups4 stay | medium |
| Direct memory on `vm` objects (05) | S02 | Semantics require changes in `vm` | Named hook in `vm` with an ADR | medium |
| 16 KiB page in `sys/compat` (05) | S07 | **Confirmed:** adapters 477, 73, 74, 202 and auxv, without changes in `vm` | Named hook in `vm` with an ADR | medium |
| Equeue = kqueue (06) | S03 | **Confirmed:** kqueue + namedobj; Sony filters in the free slot −12 without changes in the tree (to be confirmed in M3) | Own event object in `sys/compat/sce`, or a hook in `kern_event.c` (ADR-011) | medium |
| File tree = jail + nullfs (07) | S18 | **Closed (ADR-015):** the Sony tree is retail-named partition images mounted by mini-syscore; nullfs remains for the jail root. Original question: Sony code depends on behavior that nullfs does not give | Path layer in the personality (pattern `kern_alternate_path`) | medium |
| Memory coherence at runtime (09) | S10 | The cost of hashing and copying is too high | Write protection of pages exported by the kernel | medium |
| PS5 loader as a branch of `imgact_sce` (14) | S12 | **Confirmed:** 12 differences, all in the parser of one image; format per image | Separate `imgact_prospero` | medium |
| DTrace as the only tracing (10) | S17 | **Confirmed** with the `SYSTRACE_ABI_HEADER` hook (ADR-011) | SDT probes added by hand in the adapters | small |
| Mac as M5 host (13) | S09 | **Confirmed with a caveat:** own QEMU build with vhost-user and a small patch (ADR-011, `tools/qemu/patches/`) | M5 main loop on another host without a window | small |
| Build via `make.py` on the host (13) | S08 | **Confirmed on macOS** (one host patch); bare-metal boot on the BC-250: S08b | FreeBSD build VM | small |
| Same CPUID in TCG and on the BC-250 (13) | S08b | The pinned `-cpu` string does not align CPUID | Extended list of disabled features | small |
| GCN instruction semantics in the interpreter and the recompiler (09, 12) | F1 compute on PS4 | The interpreter and the recompiler agree with each other, but not with the hardware | Console cases as the only source of truth; until then, results from the ISA guide are marked as unconfirmed | medium |
| 64-wave on the host GPU (09) | port 8 (MoltenVK measurement) | **Confirmed limitation:** M5 has subgroups of 32, 64 cannot be forced; corpora almost never use wave-wide operations | Emulation in compute (two subgroups + group memory, ×2.6); outside compute, a named error or the interpreter | medium |
| Floating-point behavior and the host GPU compiler (09) | S21 | **Confirmed:** the host flushes f32 denormals, there is no f64, and the AGX compiler breaks above ~135 live values (games up to 216) | Ladder: native → registers in an array (×3.3–6.0) → named error; f32 denormals through soft float; f64 a named error; full speed on a host with another GPU (e.g. the BC-250, GPU role open) | medium |
| Rasterisation and colour conversion match GCN bit-exactly (09) | op-xe1.6 review | **Accepted deviation (2026-10-26):** Vulkan leaves subpixel precision and UNORM rounding to the implementation; GCN uses 16.8 round-to-even and add-half-then-truncate. Admitted values are the ones the compositor uses; others are named refusals (`docs/research/t5-draws.md`) | Differential frame tests against console captures; a visible mismatch gets its own bead (e.g. shader-side conversion) | small |
| Guest shader looping or hostile, hangs the host GPU (09) | port 8c (adversarial review) | **Confirmed:** translation is faithful, so an endless loop in GCN is an endless loop on the host; the per-line model v1 itself created such loops (removed in v2) | Dispatch watchdog in the executor (op-3yj.4): a time limit or iteration counter, a named error instead of a hang | medium |
| Wave lines without a race on the same bytes (09) | port 8d (R-M5, R-M6) | **Accepted (ASSUMED):** on the host, wave calls have no order between each other; in hardware each line reads before any write; a shader with such a race would give a different result | Strict version of the rule (write-after-write and write-after-read of another line is a named error); cost today: 0 programs; question to the console (F1) | medium |
| Compute work group is one wave (09) | port 8d (R-M7) | **Executor contract:** a barrier over the wave requires a work group of exactly 64 calls; a game with a larger group does not fit | A scalar read in a program with a write in a larger group is a named error; relaxing R-M7: op-3yj.6 | small |
| A Sony process writes any sysctl through 202 (03) | op-5xv.8 (review), op-gf6.24 | **Closed by the jail (2026-10-21):** a Sony image runs only in a jail (exec in prison0 refused), where a write needs `CTLFLAG_PRISON` or `CTLFLAG_ANYBODY`; probes `sysctl-write`/`sysctl-hostname` give `EPERM` (`docs/research/m3-sony-jail.md`) | — | medium |
| Jail shares host file contents; host devices must be hidden (07) | op-gf6.24, op-gf6.27 | **Device exposure addressed by step 1b:** distinct nullfs root `/jails/sony`, separate devfs, ruleset 100 (base jail ruleset 4 plus only `dmem[0-2]`). Probes require `ENOENT` for read-only opens of `mem`, `kmem`, `io`, `vtbd0` and `gpt/rootfs` in Sony, successful native opens, and absence of every VM disk. Securelevel alone cannot block reads. **Still accepted:** host file contents of the jail root remain shared and writable (`PRIV_VFS_*`); since ADR-015 the firmware partitions are always mounted read-only | op-gf6.20 (now under op-c1b): a test that a title cannot create or replace a policy path; op-gf6.25: title uid. Step 1b gate evidence: `docs/research/m3-sony-jail.md` | medium |
| Sony libraries need a privilege the jail denies (03, 07) | op-gf6.24, op-gf6.21 | A live call fails `EPERM` where the console succeeds (candidates: settime in libSceRtc). **mlock settled 2026-10-30:** Music Core needs it; `allow.mlock` with RLIMIT_MEMLOCK/vm.max_user_wired as the bound (chapter 07 amendment) | One `allow.*` parameter in `tools/build/jail.conf` with the measurement as reason | small |
| ABI tests in TCG are reliable (12, 13) | S19 | **Confirmed** except in MXCSR.MM mode (real hardware only) | These tests on the BC-250 only | small |
| Classes of syscall numbers (03) | S06, S13 | More numbers have Sony semantics | More adapters; the boundary does not change | small |
| Initialization list (03, 04) | S05 | **Confirmed in VM:** the real libkernel 11.00 reaches `main` (30 steps, 43 numbers); open import policy without export | More work in M3; architecture unchanged | small |
| Policies from authinfo (08) | S16 | **Partly:** only authid on disk; full authinfo requires a change to the dump tool (syscall 607). **2026-10-22 (op-mol.33):** authid, caps, attrs and ptype of SysCore, ShellCore and the system services measured on a retail console (587/610); 612 flags still assumed | Policies from explicit assumptions in `runtime/policies/authinfo.toml` | small |
| Absolute relocations to functions load their provider at exec (04) | S25 (`op-mol.62`) | **Failed (2026-10-25, MEASURED TMPS10059):** retail leaves an `R_X86_64_64` function provider and its DT_NEEDED unloaded at `main`; the VM's eager load ran libSceNpUtility's initializer too early in ShellUI | Plan B `op-mol.63`: such relocations wait for their provider and bind on arrival | small |
| PS5 harness (12) | S14 | No payload loader on 7.00 | PS5 reference tests static only | small |
| Original SysCore starts with our kernel (08) | S23 (`op-5ry.59`), S24 (`op-mol.3`) | **Resolved (T2):** each blocker was found by S24 runs and fixed as a task; the stack runs with ShellUI's event loop alive (chapter 08 "T2 reached") | — | large |
| Boot without a GPU executor (09) | S26 (`op-mol.67`) | **Resolved:** inert gc/dce were enough to boot; the compositor then needed EOP, done by the no-draw executor (op-xe1.1) | — | medium |
| `exfatfs` as a UFS alias (07, ADR-015) | op-mol.71/72 | A program checks the filesystem type of `/system` and sees UFS | Report exFAT in `statfs` for those mounts | small |
| No PFS filesystem; SaveData through the original ShellCore (07) | S29 (`op-hdt.34`) | **Resolved (ADR-016, 2026-11-01):** the kernel formats save images itself and userspace reads only two header fields, so a save image is a UFS alias with VM-local save keys; keystone verification succeeds in the VM; homebrew package images are read without Sony keys | Retail-format PFS save images (proper-path bead) | large |
| Mac guest CPU and boot time through an arm64 kernel with in-process x86-64 translation of Sony userspace, system modules AOT-translated per firmware (02, 13) | S32 (`op-xe1.26`, from `op-xe1.18`); MEASURED M7a-1 (`op-xe1.26.10.1`): arm64 build and HVF preload/unload pass; no Orbis sysentvec before M4. The static native arm64 sysvec mechanism stays open for M4. Results: `docs/research/s32-arm64-audits.md`, section 8 | ADR-018 stop rule: arm64 does not clearly beat amd64 TCG at the title without drawing by M9a, as judged by the owner; or exact guest state for Mono cannot be provided; or hardware TSO under HVF is unavailable and `AcqRel` is too slow; or the AOT image cannot be made correct or small enough | Mac TCG remains the gate and plan B; heavy runs on KVM hosts. M0.3 via unemups4 and M0.10 are dropped. For TSO: `AcqRel` lowered to LDAPR/STLR. For AOT: JIT-only with tier-up (ADR-018, owner go 2026-11-04) | large |
| Translated thread suspension and process lifecycle under x86jit (S32 M3t-2/M3t-3; ADR-011, ADR-018) | S32 M3t (`op-xe1.26.6`); owner decision 2026-11-08 "Simplify": M3t closes on core evidence (native, interpreter, block), MEASURED V13 125/125 and the M3t-2 run on the cycle 8 kernel | A real title hits a case the accepted gaps hide: a suspend request admitted at the completion CTL8 checkpoint (`op-xe1.26.6.3.2`), compiled-tier suspension of long instruction runs lost to DTrace drops (`op-xe1.26.6.3.1`), compile-region or compile-deferral overlap, one of the 19 controlled race scenarios (`op-c1b.36`), or the fork matrix beyond the narrowed core (`op-xe1.26.6.4`, M3t-3b) | Pick up the parked bead for the failing case; the prototypes stay on `spike/s32-m3t2-driver` and `spike/s32-m3t2-u6` (737b8e77) | medium |
| Translated guest signals with exact fault state under x86jit (S32 M3t-1; ADR-011, ADR-018) | S32 M3t-1 (`op-xe1.26.6.1`); owner decision 2026-11-08 "Simplify", extended to M3t-1 on 2026-11-16 at the promotion to `main`: a check closes on its PASS cells when no cell fails, MEASURED full Mac gate 20261116-182737 (25/25 M3t-1 checks, 109 NOT EXERCISED rows) | A real title hits a case the accepted gaps hide: a nonfaulting signal cell on a compiled tier (`op-c1b.44`), a `_public` image on a compiled tier (`op-c1b.45`), or an asynchronous signal whose state no translated tier compares (`op-c1b.46`) | Pick up the bead for the failing case; build its execution witness or calibration then, not before | small |
| Translator memory per translated process on arm64 (ADR-018 amendment 2026-11-10) | S32 M8a (`op-xe1.26.28`); MEASURED: ShellUI 17.8 GiB eager, 5.1 GiB interpreter-first on x86jit `56dc9c2` (172k translator map entries), ShellCore 0.7 GiB; split by `XI_REPORT_MEM` on `bfc6930` with Celeste at its title (M9a): ShellUI 4.2 GiB code-map metadata and 1.2 GiB code for 1.18M live units, Celeste 2.4 GiB and 0.8 GiB | The x86jit code-memory provider (decision-17, `xj-2jb`), the code-map fix (`xj-2jb.7`) and the end of recompilation after victim-free invalidations (`xj-2jb.8`) leave ShellUI and a title together above the guest size a Mac can give | Raise the interpreter-first threshold; reclaim retired units and interpreted IR; give the guest more memory on the Mac | medium |
| Draw path publishes every draw result to guest memory through the CPU at each sync point and mirrors guest memory per draw (09) | S33 (`op-1y2.1`) | **Resolved (2026-11-04, owner verdict; MEASURED on a replayed Celeste title window):** publication is not the floor. With no publication except the flip and the batch continued at GPU-internal sync points (C-async), the ctx 3 frame is 459 ms on the Legion (main 806) and 149 ms on the Mac (main 213), and its CPU part alone is 316 and 78 ms. So a design that publishes only where the guest can observe is ASSUMED unable to halve the current one or to reach 33 ms. The caveat: C-async as built lacks A2, the exact host-read extent, which such a design includes, and A2's saving was not measured. The floors are per-draw CPU preparation, the per-draw byte compare of mirror and texture pages, serial fence waits, one translated full-screen draw (37-47 ms of GPU), the compositor's per-label sync points and the flip's vsync wait on the single worker (`docs/research/s33-gpu-resident.md`, Results). Original question: can the current design reach 30 fps for title plus compositor, or does it need GPU-resident targets published only where something other than the GPU observes them? | Publication rules unchanged (chapter 09 amendment 2026-11-04); op-xe1.28 continues. Plan-B beads on the floors: `op-1y2.4` (preparation cache), `op-1y2.3` (S34, write tracking), `op-1y2.5` (flips off the worker, queued submits), `op-1y2.2` (the draw's translation), `op-xe1.28.11` (compositor). A retained-target table comes back only with a measured design that beats these floors | large |
| Mirror and native-texture freshness through a per-draw byte compare of untracked live RAM (09) | S34 (`op-1y2.3`) | A guest-kernel page-table walk over the exported ranges (accessed and dirty bits, one invalidation per export, reported as `DIRTY` 0x23) costs as much per Celeste frame as the compare it replaces. The compare takes 137 ms per frame on the Legion and 9 ms on the Mac (MEASURED). The walk is ASSUMED at 2-6 ms per frame on KVM: 1-3 ms per scan, one scan per submit, and about two ctx 3 submits per frame (64 submits over 31 frames; S33, section 3.5). Under Mac TCG its cost is not measured. Or it misses writers that set no bit in the submitting process's page tables: device DMA, kernel writes through the direct map, other processes' aliases. The FreeBSD per-page pmap API is no fallback: it cannot see direct memory (S33, section 3.5) | Keep the compare and shrink what each draw compares (op-xe1.28 steps 2 and 4); the KVM dirty log through a QEMU hook (ADR-011, KVM only) | large |

## Waves

| Wave | What | Entry condition |
|---|---|---|
| 0 | F2 (in orbatlas), F1 console part, F3 (S08 + S17) | — |
| 1 | **S01, S04, S15** (large reach) | F1, F2, F3 |
| 2 | S11, S02, S07, S03, S18, S12 (medium reach); F4 is built in S11 | Wave 1 for the area |
| 3 | S10, S06, S05, S13, S16, S14, S09 | F4 for S10; S14 for S13 |

S15 needs the PS5 harness only in the dynamic part; the static part (from F2) goes in wave 1.

## Rules

- State, dependencies and spike notes are in beads (spikes S01–S23 in the closed epic `op-5ry`, later
  spikes under the target epics); `bd ready` shows which spikes can start. The waves above are an overview.
- Closing a spike: a change in an architecture chapter or ADR, then `bd close <id> --reason "<what changed>"`.
- Hypothesis failed: plan B as a new bead with `--deps discovered-from:<id>` and an update of the
  table in this chapter.

- **Spike code does not go into `main` (owner decision 2026-10-17, from S02).** Only these go into
  `main`: a note in `docs/research/`, a change in an architecture chapter or ADR, and console
  experiments in `tests/experiments/`. The prototype stays on the branch `spike/<key>` as material for
  reference, and the implementation is written by a separate milestone task, from the start as target
  code with review.
- Prototypes merged before this decision (S08, S17, F3, S04, S07, S03, S09, opgpu, S20) stay and go
  through hardening (the "Code quality" table in the README).
- Foundations F1–F4 and the test infrastructure stay in the repository.
- A spike has a time limit. When it is exceeded, we write down what we know and decide: extend it,
  take plan B, or accept the risk explicitly in an ADR.

## Bead identifiers

| Spike | Bead |
|---|---|
| F1 | `op-5ry.1` |
| F2 | `op-5ry.2` |
| F3 | `op-5ry.3` |
| F4 | `op-5ry.4` |
| S01 | `op-5ry.5` |
| S02 | `op-5ry.6` |
| S03 | `op-5ry.7` |
| S04 | `op-5ry.8` |
| S05 | `op-5ry.9` |
| S06 | `op-5ry.10` |
| S07 | `op-5ry.11` |
| S08 | `op-5ry.12` (closed) |
| S08b | `op-5ry.23` |
| S19 | `op-5ry.24` |
| S09 | `op-5ry.13` |
| S10 | `op-5ry.14` |
| S11 | `op-5ry.15` |
| S12 | `op-5ry.16` |
| S13 | `op-5ry.17` |
| S14 | `op-5ry.18` |
| S15 | `op-5ry.19` |
| S16 | `op-5ry.20` |
| S17 | `op-5ry.21` |
| S18 | `op-5ry.22` (closed) |
| S20 | `op-5ry.25` (closed) |
| S21 | `op-5ry.53` (closed) |
| S22 | `op-5ry.57` (closed) |
| S23 | `op-5ry.59` (closed) |
| S24 | `op-mol.3` (closed) |
| S25 | `op-mol.62` (closed) |
| S26 | `op-mol.67` (closed) |
| S29 | `op-hdt.34` (closed) |
| S32 | `op-xe1.26` |
| S33 | `op-1y2.1` (closed) |
| S34 | `op-1y2.3` |
