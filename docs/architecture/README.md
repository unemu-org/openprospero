# OpenProspero architecture

This directory describes the target shape of the system, chapter by chapter. The technical plan
(milestones, ADRs, backlog) lives in the document "OpenProspero — technical plan v3"; here is
**what we are aiming for** and **why**. Every unknown that could change the shape of a chapter has its
own spike in beads under the target epic it serves (T1–T7, H1/H2, quality; see CLAUDE.md "Beads
layout"; the old spike epic `op-5ry` is closed), and the risk map is in [15-risks.md](15-risks.md).
Status 2026-10-26: T1 and T2 are reached (the original SysCore, ShellCore, services and ShellUI run
in the VM, chapter 08); T5 graphics runs in parallel with T3/T4 (chapter 09).

## Guiding principle: as few moving parts as possible (ADR-010)

A moving part is anything that can break independently of the rest: a separate process, a separate
protocol, a separate data format, a separate build, a separate copy of the same knowledge. Each one
needs tests, versioning and diagnostics. Therefore:

1. **Use the mechanism FreeBSD already has first.** Jail, nullfs, devfs, `procctl(PROC_REAP_ACQUIRE)`,
   DTrace, `sysentvec`, `imgact`, `make buildkernel`. We write our own code only when the
   FreeBSD mechanism does not cover the Sony contract.
2. **Recreate the contract where Sony put it.** If libkernel expects a syscall, the kernel does it.
   We do not add an intermediary process that has to be kept in sync with the kernel.
3. **One protocol per boundary.** Graphics has one protocol between the kernel and the GPU runtime,
   independent of the transport (virtio in QEMU, a local channel on bare metal).
4. **One source for each fact.** Facts about the ABI are in orbdata (OrbAtlas), and the implementation
   status is in `contracts/` in this repository. Nothing is rewritten by hand in two places.
5. **One backend per layer.** One renderer (Vulkan), one GPU runtime, one kernel configuration, one VM
   image.
6. **Missing is an error, not a success.** Every unsupported call, device or service produces a
   diagnostic entry and an error that the original system would return. There are no silent stubs.

## Inventory of moving parts (target)

| Part | Kind | Why it must exist |
|---|---|---|
| Kernel OPENPROSPERO (fork of FreeBSD stable/15) | binary | Foundation; the personality lives in `sys/compat/*` |
| `sys/compat/orbis`, `sys/compat/prospero` | kernel code | Sony ABI contracts |
| Supervisor (`opsupervisor`) | process (not built) | Planned for on-demand Sony sessions (op-mol.2). Today prison0 scripts prepare the jail and partitions and the original `mini-syscore.elf` starts the Sony stack (ADR-010 amendment, ADR-015) |
| GPU runtime (`opgpu`, `graphics/runtime`) | process | Translation of PM4/GCN to Vulkan and scanout presentation; outside the kernel because of its complexity |
| GPU device protocol | specification | The only boundary between the kernel and the GPU runtime |
| `contracts/` | data in the repo | `implemented` status of the contracts (ADR-009) |
| VM image (QCOW2) | artifact | One environment for the Mac; the same kernel boots bare-metal on the BC-250 for CI |

Everything outside this table needs a justification in a chapter or in an ADR. Open services (M6) come
in as processes that replace the original ones, not as a new layer.

## Code quality in the repository

Code is produced in two ways: as a prototype in a spike (to answer a question), or as target code (a
port with review, or the implementation of a milestone). A prototype that stays is **hardened in
place**, not rewritten from scratch: it goes through a line-by-line review with a findings log in
`docs/research/`, the same way as code ported from unemups4. **Prototype code does not count towards
the Definition of Done of any milestone** until it has passed review.

Since S02 (owner decision 2026-10-17), spike code is **not merged** into `main`: it stays on the branch
`spike/<key>`, and only the research note, the architecture change and the console experiments go to
`main`. The table below describes code merged earlier. The one exception is the S32 arm64 prototype,
merged on 2026-11-16 by owner decision and hardened in place under M4 (ADR-018 amendment
2026-11-16).

| Directory | State | Hardening |
|---|---|---|
| `graphics/{tiling,pm4,drawstate,surface,gcn}` | target (port of ADR-008, two reviews, oracles AddrLib/Mesa/LLVM) | — |
| `graphics/gcn-spirv` | target (ports 8a–8e with review; 8f LDS open) | — |
| `graphics/vulkan` | target (op-xe1.6; the only unsafe Vulkan code; two independent review rounds, `docs/research/t5-draws.md`) | — |
| `graphics/runtime` (`opgpu` binary) | target (op-xe1.1–.3 no-draw executor, op-xe1.5 scanout presenter, op-xe1.6 first draws, op-xe1.25 title draw coverage, reviewed) | frame cost (op-xe1.28) in progress |
| `kernel/sys/compat/{orbis,sce}`: sysvec, syscalls, `imgact_sce`, 601, `sce_vm`, `sce_event` | target (hardened `op-5xv.6`, log `docs/research/harden-personality.md`; arm64 build isolation `op-xe1.26.10.1`) | arm64: since the S32 merge (2026-11-16) Sony processes reach these paths through XI; the arm64 placeholders (`grep -rn SCE_HOST_AMD64 kernel/sys`, `docs/research/s32-arm64-audits.md` section 8) are part of the M4 hardening (S32 rows below) |
| `kernel/sys/compat/orbis/orbis_signal.c` | target on amd64 (op-gf6.22); since the S32 merge also built on arm64, where guest signal delivery and 417 go through XI | arm64 part: M4 hardening (S32 rows below) |
| `kernel/sys/compat/sce/sce_dynlib*` | target (hardened `op-s98.7`, two reviews, log `docs/research/harden-dynlib.md`) | second-round tests of `op-s98.8` before the M2 DoD; M2 functions in `op-s98.1`, `op-s98.2`, `op-s98.6`. arm64 lazy-bind admission refuses with EINVAL before M4; unreachable without a sysentvec |
| `kernel/sys/compat/prospero` (PS5 sysvec skeleton, built into `orbis.ko`) and the per-image PS5 format branch in `sce_format.h`, `sce_image.c`, `sce_dynlib.c` | target (op-3p0.1, review by Sol, gate; chapter 14 amendment 2026-12-04) | amd64 only; syscall table admits only 4 and 20 until S13 console evidence |
| `kernel/sys/compat/sce/sce_dbg.c` | target (hardened `op-5xv.6`) | — |
| other `kernel/sys/compat/sce/*` and `kernel/sys/compat/orbis/dev/{gc,dce,uvd,vce,ajm}` (T2 services, IPMI, evf/sema, devices, thread suspend) | target (milestone tasks with review and gate; research notes per task) | arm64: since the S32 merge (2026-11-16) Sony processes reach these paths through XI; the arm64 placeholders (`grep -rn SCE_HOST_AMD64 kernel/sys`, `docs/research/s32-arm64-audits.md` section 8) are part of the M4 hardening (S32 rows below) |
| `kernel/sys/compat/sce/sce_xi*` and the XI hooks in other `sce_*`/`orbis_*` files (S32: translated Sony userspace on arm64, ADR-018) | spike prototype (S32, merged 2026-11-16 by owner decision) | hardening in place under M4 `op-xe1.26.7`: line-by-line review per area with a findings log in `docs/research/` |
| `runtime/orbis-xlate` (`xlate`, `xi-abi`, `c1run`, `c1gate`, `profiles`; embeds x86jit at `X86JIT_COMMIT`) | spike prototype (S32, merged 2026-11-16 by owner decision) | hardening in place under M4 `op-xe1.26.7` |
| `tools/s32`, the translated and arm64 groups in `tests/orbis` | infrastructure (S32 prototype) | first-change review |
| `kernel/sys/modules/{orbis,opgpu,systrace_orbis}` | target (build glue) | — |
| `kernel/sys/dev/virtio/opgpu`, `graphics/transport/vhost` | target (hardened `op-bmr.25`, two reviews, log `docs/research/harden-opgpu.md`; opgpu builds on arm64 since `op-xe1.26.10.1`, C16 `get_cyclecount()`) | O01–O10 ordering/coherence work stays outside M7a-1; arm64 load/unload proves no transport or GPU behaviour |
| `graphics/protocol/SPEC.md` | version 1 (`op-bmr.25`) | `HELLO` and the GPU exception in M5 |
| `graphics/tools/replay`, `graphics/third_party`, `graphics/tools/link-unemups4.sh` | to be removed (S11; depends on the unemups4 checkout) | remove after the executor and backend ports are complete |
| `kernel/conf`, `config/` (devfs rules, Sony tree mtree), `tools/`, `tests/` (runners incl. `tests/orbis`, `tests/vhost`, `tests/cpu`, experiments, diagnostics) | infrastructure | first-change review of `kernel/conf`, `tools/build/{build,mkimage}.sh` and `tools/qemu/{run,build-qemu-macos}.sh` in `op-xe1.26.10.1`; other infrastructure reviewed at its first change |
| `runtime/vmlib/libSceNpTrophy` | target (op-q8o.17, ADR-017; native contract and built-module host tests) | — |
| `runtime/policies` | data in the repo (`op-gf6.5`, review by Sol, code by Claude Opus) | authinfo policy compiled into the kernel by `tools/contracts`; `fixture:`/`assumed:` entries |
| `contracts/`, `tools/contracts` | target (`op-5xv.1`, three review rounds, log `docs/research/m1-contracts.md`) | — |
| `tests/experiments/host` | test infrastructure (`op-5ry.55`, review by Claude, code by GPT-6.1-Sol) | a PS4 application (TMPS10054) that runs the experiments as an ordinary game process; built by the owner's set outside the repository |

## Chapters

Milestones M0–M8 are the old plan's numbering; work is now organised by target epics (CLAUDE.md).

| # | Chapter | Milestone |
|---|---|---|
| 01 | [System and layers](01-system.md) | whole |
| 02 | [Base kernel](02-kernel.md) | M0 |
| 03 | [Personality ABI](03-personality.md) | M1, M4 |
| 04 | [Loader and dynlib](04-loader-dynlib.md) | M2 |
| 05 | [Memory](05-memory.md) | M3, M5 |
| 06 | [Processes, threads, signals, events](06-processes-threads.md) | M3 |
| 07 | [Files and devices](07-files-devices.md) | M3 |
| 08 | [Init, services and IPC](08-services-ipc.md) | M4, M6 |
| 09 | [Graphics](09-graphics.md) | M5, M7, M8 |
| 10 | [Diagnostics and tracing](10-diagnostics.md) | M3+ |
| 11 | [Contracts and data sources](11-contracts.md) | M1+ |
| 12 | [Tests](12-tests.md) | whole |
| 13 | [Environments, build and repository](13-environments-build.md) | M0, M8 |
| 14 | [Prospero](14-prospero.md) | M4, M7 |
| 15 | [Risks and spikes](15-risks.md) | whole |

## Conventions

- Every chapter has the sections: **Goal**, **Decisions**, **Elements**, **Interfaces**, **What we do
  not do**, **Unknowns** (with spike identifiers in beads), **Sources**.
- A "fact" in these documents has a source (repository, file, measurement). Without a source it is a
  hypothesis and is named as one.
- Reference firmware: PS4 11.00, PS5 7.00 (ADR-000).
