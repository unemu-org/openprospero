---
layout: bead.njk
permalink: "beads/op-5ry-15.html"
id: "op-5ry.15"
title: "S11: GPU runtime from unemups4"
status: "Closed"
type: "Spike"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Can the unemups4 GPU crates (`gnm`, `gcn`, `gpu`, `core/tiling`) be split into a library that
accepts messages of the GPU device protocol instead of HLE `sceGnmSubmit*` calls, with no dependency on the
rest of the emulator?

## Why it blocks

ADR-008 assumes that `opgpu` is built from these crates. If they are tangled with HLE (emulator memory,
threads, timeline), the cost of splitting them may exceed the cost of writing the layer from scratch.

## Foundations

F4 (created here)

## What we know

- `crates/gnm` about 48k lines, `crates/gcn` about 56k, `crates/gpu` about 19k.
- Entry point: `libs/src/libscegnmdriver/submit.rs` intercepts DCB/CCB from HLE.
- `core` defines the traits `KernelInterface` and `GpuBackend`.
- The code has one author and will move to BSD (ADR-007).

## Hypothesis

The emulator dependency comes down to access to guest memory and fence events; once they are replaced
by a "process memory + mappings" trait, the runtime works on its own.

## Method

1. `cargo tree` and the dependency graph of the GPU crates; a list of uses of emulator memory.
2. Prototype: a binary that reads a PM4 dump from `ps4-gnm-scrape` and a memory file, and renders a frame
   without the rest of the emulator.

## Time box

4 days.

## Result

Interface of the runtime library, list of changes in unemups4, render prototype from a dump.

## Done when

A frame from the Celeste dump renders outside the emulator.

## If the hypothesis fails

Scope: medium. The GPU crates are tangled with the emulator. Then we write a new input layer, and take the
PM4 decoder, tiling and GCN recompiler as libraries. The cost of M5 changes, the architecture does not.

## Feeds

Chapter 09, ADR-008, M5.
