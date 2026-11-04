# 01 — System and layers

## Goal

One FreeBSD kernel, on which three kinds of processes run side by side: native FreeBSD processes,
original Orbis processes (PS4 11.00) and original Prospero processes (PS5 7.00). Each process has its
ABI selected at `exec` and does not know about the others. Below the kernel there is QEMU or a physical
AMD PC, and nothing above the kernel depends on that choice.

Target system image after M8:

```
┌──────────────────────────────────────────────────────────────────────┐
│ Sony processes (binary unchanged)        │ FreeBSD processes          │
│  games, shell, system services           │  sh, tools, opsupervisor    │
│  libkernel, libc, Sony libraries         │  opgpu (runtime GPU)        │
├──────────────────────────────────────────┼────────────────────────────┤
│ Personality Orbis / Prospero              │ Native FreeBSD ABI         │
│  sysentvec, adapters, dynlib, devices     │                            │
├──────────────────────────────────────────┴────────────────────────────┤
│ Kernel OPENPROSPERO = FreeBSD stable/15 + sys/compat/{orbis,prospero} │
├──────────────────────────────────────────────────────────────────────┤
│ QEMU (TCG on Mac)            or     AMD PC (bare metal, M8)          │
└──────────────────────────────────────────────────────────────────────┘
```

**Performance goal (owner decision 2026-11-04).** The final goal of the emulator is 60 fps on the
Mac (Apple Silicon, MoltenVK) for commercial titles, with Celeste (CUSA11302) as the first reference
title. The Mac is the reference host for performance; x86 hosts (the Legion under KVM, the BC-250
on bare metal) are expected to be faster and are not the target. Both sides of a frame count: the
guest CPU (today QEMU TCG on the Mac, the subject of spike S32) and the host GPU path (opgpu,
chapter 09; spike S33 measured its costs).

## Decisions

- **Sony processes are guests in a jail.** All Sony userspace starts in one jail with its own file
  tree (chapter 07). Native FreeBSD processes run outside it and can diagnose it.
- **There is no CPU emulator.** Sony code runs natively on x86-64. In QEMU TCG it runs under TCG, but
  it is still the same kernel and the same paths as on bare metal (BC-250).
- **Two own processes in userspace, no more:** the supervisor and the GPU runtime. Dynlib, memory,
  devices and tracing are in the kernel (chapters 04, 05, 07, 10).
- **Sony services are original** until M6 replaces a specific service with an open implementation.

## Elements

| Element | Where | Responsibility |
|---|---|---|
| Personality | `kernel/sys/compat/{orbis,prospero}` | Syscall tables, adapters, Sony ELF brand, Sony devices |
| Shared personality code | `kernel/sys/compat/sce` | What the two personalities have in identical form (after measurement) |
| `opsupervisor` | `runtime/supervisor` | Jail, start of Sony init, reaper, restart, state dump |
| `opgpu` | `graphics/` | GPU runtime (chapter 09) |
| `contracts/` | repo | Status of contract implementation |

## Interfaces

- Sony process ↔ kernel: only personality syscalls and Sony device ioctls.
- Kernel ↔ `opgpu`: GPU device protocol (chapter 09).
- Kernel ↔ `opsupervisor`: ordinary FreeBSD ABI (jail, procctl, kqueue).
- System ↔ OrbAtlas: trace export (chapter 10) and fact import (chapter 11), both offline.

## What we do not do

- We do not take over PID 1 for Sony init until the startup sequence is stable (M4.4).
- We do not add a proxy daemon to dynlib, memory or devices.
- We do not introduce our own message bus between services. Sony services use their own transports
  (chapter 08).

## Unknowns

- ~~Whether Sony init can run without PID 1: S15 (`op-5ry.19`).~~ Closed: the original
  `mini-syscore.elf` runs in the jail and starts SysCore (ADR-015; amendment below).

## Amendments

- **2026-10-26 (T2 reached, ADR-010 and ADR-015 amendments).** `opsupervisor` (`runtime/supervisor`)
  has not been built. The Sony stack starts as on the console: prison0 prepares the jail
  (`tools/build/jail.conf`, `orbis-jail.sh`) and the retail-named partitions
  (`retail-storage-guest.sh`), then the original `mini-syscore.elf` mounts them and starts SysCore,
  ShellCore, the services and ShellUI (chapter 08). The supervisor in the diagram and the tables above
  is the planned holder of on-demand sessions (op-mol.2), not part of today's boot. The GPU runtime is
  `graphics/runtime` (binary `opgpu`, chapter 09).

## Sources

- Technical plan v3, sections "Architectural goal", ADR-002, ADR-003.
