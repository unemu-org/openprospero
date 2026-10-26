---
layout: bead.njk
permalink: "beads/op-5ry-5.html"
id: "op-5ry.5"
title: "S01: GPU device and VideoOut on PS4 11.00"
status: "Closed"
type: "Spike"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Which devices do libSceGnmDriver and libSceVideoOut open, which ioctls do they send on submit, on flip and while waiting for completion, and what does the Sony kernel add to the command stream?

## Why it blocks

The `gc` driver in the personality is the interception point for all graphics (chapter 09). Without knowing the ioctls it is impossible to design the GPU device protocol or the submit validation.

## Foundations

F1, F2, F4

## What we know

- mesa-ps4 calls `sceGnmSubmitCommandBuffers(n_dcb, dcb, dcb_bytes, NULL, NULL)` without a CCB, flattens `IT_INDIRECT_BUFFER` chains, and builds `EVENT_WRITE_EOP` itself (two, as gfx7 requires) with a label in ONION memory, which the CPU polls (`ac_orbis_drm.c`).
- Before additional submits it calls `sceGnmFlushGarlic()`; it gates submits through `sceGnmSubmitDone` and `sceGnmAreSubmitsAllowed` (`wsi_orbis.c`).
- VideoOut: `Open`, `SetBufferAttribute`, `RegisterBuffers`, `SubmitFlip`, `GetFlipStatus` (polled).
- ATL-88: 31 ioctl commands on PS4 11.00, in groups `'E'`, `'f'`, `'t'`, 0x80, 0x81, 0x8e, 0xa5.
- No compute queues in mesa-ps4; `sceGnmMapComputeQueue` and `sceGnmDingDong` are postponed.

## Hypothesis

Submit is an ioctl with a list of addresses and sizes of DCBs on the GPU device (one of the groups 0x80/0x81); the Sony kernel appends its own packets (flip, context switch) to the ring, not to the user buffer.

## Method

1. Run ATL-88 K-pieces for libSceGnmDriver and libSceVideoOut: `open` paths, ioctl commands, argument sizes.
2. On the console: a `ps4-abi-console-run` payload that performs a minimal submit (one DCB with EOP) and a flip, logging the ioctl arguments before and after the call.
3. Compare with the traffic from mesa-ps4 and with `ps4-gnm-scrape` dumps (unemups4).

## Time box

5 days.

## Result

A table: device, ioctl command, direction, size, argument layout (measured field offsets), observed semantics. A design of the "submit" and "flip" messages of the GPU protocol.

## Done when

A minimal submit and flip from mesa-ps4 can be described using only the commands in the table.

## If the hypothesis fails

Scope: large. The Sony kernel processes the command stream or appends many of its own packets to it. Then the `gc` driver emulates that part, and the GPU protocol carries ready-made packets instead of lists of user buffers. Chapter 09 and the protocol change; the runtime and the rest of the system do not.

## Feeds

Chapter 09 (protocol, `gc` driver), chapter 07 (device list), M5.
