---
layout: bead.njk
permalink: "beads/op-5ry-14.html"
id: "op-5ry.14"
title: "S10: CPU/GPU memory coherence in the runtime"
status: "Open"
type: "Spike"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

## Question

How should `opgpu` keep consistent the data that the Sony process writes on the CPU and the GPU reads (and vice versa), with guest memory shared via vhost-user or a local channel?

## Why it blocks

This is the hardest part of the GPU runtime and the main source of bugs and performance cost (chapter 09).

## Foundations

F4

## What we know

- On PS4 the CPU and GPU share addresses; data is not copied.
- unemups4 solves this for HLE (change detection, write-back at fence); we need to check how.
- `VK_EXT_external_memory_host` allows importing host memory into Vulkan without a copy; RADV has it, MoltenVK support to be checked.

## Hypothesis

Enough: a hash of ranges at submit for buffers read-only for the GPU, import of host memory where the backend supports it, and write-back of render targets and buffers written by the GPU at fence.

## Method

1. Read the unemups4 strategy (`crates/gnm`, `crates/gpu`) and describe it.
2. Check `VK_EXT_external_memory_host` in MoltenVK on M5 Pro.
3. Measure the cost of hashing a typical submit from the mesa-ps4 corpus (CTS).

## Time box

4 days.

## Result

Coherence strategy with a variant for Mac and for RADV; cost figures.

## Done when

The strategy covers the cases from the CTS corpus without known coherence errors.

## If the hypothesis fails

Scope: medium. The cost of hashing and copying is too high. Then the kernel exports information about CPU writes (write protection of GPU-visible pages) as a new protocol message. Chapter 09 and the protocol change, in a backward-compatible way.

## Feeds

Chapter 05, chapter 09, M5.
