---
layout: bead.njk
permalink: "beads/op-5ry-8.html"
id: "op-5ry.8"
title: "S04: dynlib contract: split between kernel and libkernel"
status: "Closed"
type: "Spike"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

What exactly does the Sony kernel do during `exec` and in the `dynlib_*` syscalls, and what does libkernel do in userspace (relocations, NID, TLS, `DT_INIT`, `module_start`)? What does it cost in the FreeBSD kernel?

## Why it blocks

Chapter 04 assumes dynlib in the kernel (fewer moving parts). The spike confirms that relocations and symbol resolution in the kernel have a reasonable size, and sets the boundary with libkernel. It closes ADR-004.

## Foundations

F1, F3

## What we know

- Numbers: `dlsym` 591 (takes a name, handle 0 = the executable, libkernel had handle 8193), `load_prx` 594, `get_proc_param` 598, `get_obj_member` 649, `get_info_for_libdbg` 656, `get_list2` 659, `get_info2` 660, `get_list_for_libdbg` 672. The convention also gives 592 for the module list, but the measurement showed 659 (ps4-abi `modlist.c`).
- The loader calls `DT_INIT`/`DT_FINI` of the executable and does not call `module_start`; it does not go through `.init_array` (orbsdk).
- unemups4 implements full loading in userspace (relocations, TLS, leaf-first order, cycles) in about 5 thousand lines of Rust.

## Hypothesis

The kernel loads the executable and libkernel and performs the relocations of all modules; `module_start` is called by libkernel. Relocations in C in the kernel are of the order of 1–2 thousand lines.

## Method

1. On the console: a payload that loads a module through 594, prints `get_info2` before and after `sceKernelStartModule`, and checks whether the relocations are already applied before `module_start`.
2. Prototype in the `stable/15` kernel: `exec` of our own ELF `0xFE10` with one import by NID and TLS.
3. Comparison with unemups4 on the same module (differential oracle).

## Time box

7 days.

## Result

A responsibility table for kernel/libkernel; the prototype; code size; ADR-004 decision.

## Done when

Our own module with an import by NID, TLS and `DT_INIT` works in the prototype, and the split is confirmed on the console.

## If the hypothesis fails

Scope: large. Relocations and symbol resolution in the kernel turn out to be too complex. Then dynlib moves to a helper in userspace behind the same syscall contract 591–672. libkernel and Sony processes see no difference; one moving part is added (the helper).

## Feeds

Chapter 04, ADR-004, M2.
