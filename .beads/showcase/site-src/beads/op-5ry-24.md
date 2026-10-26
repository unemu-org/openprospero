---
layout: bead.njk
permalink: "beads/op-5ry-24.html"
id: "op-5ry.24"
title: "S19: SSE4a correctness and missing XSAVEC in TCG for Sony code"
status: "Closed"
type: "Spike"
priority: "Low"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Does TCG execute SSE4a instructions correctly (`extrq`, `insertq`, `movntss`, `movntsd`) that code compiled for Jaguar/Zen 2 may use, and does the lack of `xsavec`, `misalignsse` and `clzero` in TCG affect Sony code or the context save in the kernel?

## Why it blocks

ABI tests and M3 run in TCG on the Mac. Incorrect instruction emulation would give errors visible only in TCG or only on KVM (chapter 13, metric "CPU instruction gap").

## Foundations

F3 (`op-5ry.3`), F2 (list of instructions in modules, if available).

## What we already know

- S08: the guest in TCG sees the SSE4A bit; TCG removes `xsavec`, `xsaves`, `misalignsse`, `clzero` and 7 other features.
- The feature bit does not prove correct execution.

## Hypothesis

TCG executes SSE4a correctly; Sony code does not use `xsavec` or `clzero` directly, and the FreeBSD kernel chooses the context save path based on CPUID.

## Method

1. Unit tests of SSE4a instructions in the guest: the TCG result compared with KVM (Legion) and with the AMD documentation.
2. Static: occurrences of these instructions in the 11.00 and 7.00 dump modules.

## Time box

2 days.

## Done when

It is known whether any instruction used by Sony code behaves differently in TCG than on hardware.

## If the hypothesis fails

Scope: small. Tests that depend on these instructions run only on KVM; we add this to chapter 12.

## Feeds

Chapter 12, chapter 13.
