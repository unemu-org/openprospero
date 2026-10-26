---
layout: bead.njk
permalink: "beads/op-5ry-11.html"
id: "op-5ry.11"
title: "S07: 16 KiB page on FreeBSD amd64"
status: "Closed"
type: "Spike"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

How to give personality processes the semantics of a 16 KiB page (alignment of addresses and lengths for `mmap`, `munmap`,
`mprotect`, `getpagesize`, `hw.pagesize`) without changing the kernel's `PAGE_SIZE` and without hooks in `vm` outside
`sys/compat`?

## Why it blocks

Sony code assumes 16 KiB pages (orbsdk asserts this on 11.00). A solution inside `sys/compat` alone means zero moving parts in `vm`; a solution in `vm` is a hook that has to be carried through every rebase.

## Foundations

F1, F3

## What we know

- Page and direct memory granularity on the console: 16 KiB (orbsdk `abi/orbis_abi.h`).
- unemups4 aligns to 16 KiB in its memory backend (`memory/src/vm_backend.rs`).
- FreeBSD has `sv_pagesize` in `sysentvec` and `pagesizes[]` with superpages; amd64 uses 4 KiB and 2 MiB.

## Hypothesis

Alignment in the personality adapters is enough (hint address, length, result) plus `sv_pagesize`
and auxv `AT_PAGESZ` equal to 16384. Underlying mappings stay at 4 KiB.

## Method

1. Read the uses of `sv_pagesize` in `stable/15` (`kern_exec.c`, `imgact_elf.c`, `vm_mmap.c`).
2. Prototype: personality with `sv_pagesize = 16384`; an `mmap` test without `MAP_FIXED` must return an address
   aligned to 16 KiB, `munmap` in the middle of a 16 KiB page must return an error matching the console.
3. The same tests on the console through the harness.

## Time box

3 days.

## Result

Decision: only `sys/compat`, or a named hook in `vm` with an ADR; prototype and tests.

## Done when

The alignment tests pass in the prototype and give the same results as the console.

## If the hypothesis fails

Scope: medium. A 16 KiB page requires changes in `vm`. Then we introduce a named hook in `vm` with an ADR and a test. Chapter 05 and the cost of rebases change.

## Feeds

Chapter 02, chapter 05, M1, M3.
