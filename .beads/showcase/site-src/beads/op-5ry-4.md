---
layout: bead.njk
permalink: "beads/op-5ry-4.html"
id: "op-5ry.4"
title: "F4: PM4 dump replayer"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "5m ago"
---

## Goal

A tool that takes a GNM submit dump (PM4 buffers, the memory they address, mappings) and renders
it with the GPU runtime to a PNG file, without the emulator and without the kernel. It is the first client of the `opgpu` library and
a future set of graphics regression tests.

## What already exists

- PM4 dumps from a real console: a GoldHEN plugin hooking `sceGnmSubmit*` and a decoder on the host side
  (unemups4 `tools/ps4-gnm-scrape`, data `data/celeste-real-dcb/*.bin`).
- The `gpu-snapshots/` directory in unemups4 (contents to be checked: whether it includes the memory that
  PM4 addresses).
- PM4 decoder, shadow registers, tiling, GCN → SPIR-V and the Vulkan backend in unemups4.

## Design

1. **Dump format = GPU protocol messages** (chapter 09) plus an image of memory pages. The replayer feeds the runtime
   with the same messages that the kernel will later send. The dump format and the protocol are
   one specification, not two.
2. A converter from `ps4-gnm-scrape` dumps to this format.
3. `opgpu-replay <dump> --out frame.png` on Mac (MoltenVK) and on Linux without a screen.
4. The same dumps are regression tests: a reference image and a comparison tolerance.

## Done when

A frame from the Celeste dump renders on Mac and on Legion, and the images match within the tolerance.

## Scope

The OpenProspero repository (`graphics/tools/replay`); it is built in [S11](S11-runtime-z-unemups4.md).
