---
layout: bead.njk
permalink: "beads/op-5ry-6.html"
id: "op-5ry.6"
title: "S02: Direct memory and flexible memory"
status: "Closed"
type: "Spike"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

What mechanism does libkernel use to allocate, map, release and query direct memory and flexible memory,
and what are its observable limits (sizes, alignments, errors)?

## Why it blocks

The memory model (chapter 05) and the export of mappings to the GPU runtime (chapter 09) depend on whether direct
memory is syscalls, device ioctls, or both.

## Foundations

F1, F2

## What we know

- The `sceKernel*DirectMemory` family on the measured path reaches only `getpid` (20); its own syscall is not visible (ps4-abi `measured/libkernel.json`).
- `sceKernelGetDirectMemorySize` = 0x120000000; granularity 16 KiB; 2 MiB alignment is an SDK convention (orbsdk).
- Flexible memory: about 417 MiB (orbsdk) versus 448 MiB (unemups4).
- `sceKernelMmap` 477, `MemoryPool*` 654/655/657/673, `EnableDmemAliasing` 643, `VirtualQuery` 572.
- mesa-ps4 maps an arena with protection 0x33 and type WB_ONION.

## Hypothesis

Direct memory is an ioctl on a device (probably `/dev/dmem*`), and mapping goes through `mmap`
(477) with that device's descriptor and an offset in the pool.

## Method

1. ATL-88: `open` and ioctl paths reached through `sceKernelAllocateDirectMemory`, `MapDirectMemory`,
   `ReleaseDirectMemory`, `QueryMemoryProtection`.
2. On the console: a payload that allocates, maps and releases memory with different types and alignments,
   logging descriptors, commands and errors.
3. Measure the flexible memory limit on 11.00 for a process started like homebrew.

## Time box

4 days.

## Result

Specification of the direct and flexible memory contract: calls, arguments, errors, limits; a proposal
for the `vm` object in `sce_dmem.c`.

## Done when

The mesa-ps4 arena and the allocations from orbsdk can be described by the specification without gaps.

## If the hypothesis fails

Scope: medium. The semantics of direct memory require changes in `vm` outside `sys/compat`. Then we introduce a named hook in `vm` with an ADR and a test. Chapter 05 and the cost of rebases change.

## Feeds

Chapter 05, chapter 09, M3.1, M5.1.
