---
layout: bead.njk
permalink: "beads/op-5ry-13.html"
id: "op-5ry.13"
title: "S09: vhost-user in QEMU on macOS"
status: "Closed"
type: "Spike"
priority: "Low"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Does the current QEMU on macOS run an x86-64 guest in TCG with memory shared with an external backend process through vhost-user, at acceptable overhead?

## Why it blocks

The Mac is the GPU runtime host in M5 (chapter 09). Without vhost-user on the Mac, the backend would have to run inside QEMU (a fork we do not want), or the M5 main loop would move to the Legion without a window.

## Foundations

none

## What we already know

- vhost-user requires the guest memory to be shared with the backend (a memory file descriptor).
- On Linux this is done with `memfd`. Support for macOS and BSD must be confirmed in the current QEMU version (shared memory backend outside Linux).

## Hypothesis

Current QEMU supports vhost-user on macOS with a memory backend based on POSIX shm.

## Method

1. Build or install current QEMU on macOS; run the guest with a shared memory backend and a sample vhost-user device (e.g. `vhost-user-blk` with `libvhost-user`).
2. Measure the latency of an empty message through the virtqueue and the read throughput of guest memory.

## Time box

2 days.

## Result

A working configuration, or a documented failure with the QEMU version and the error.

## Done when

A sample vhost-user backend works with the guest in TCG on the Mac, or it is known that it will not work.

## If the hypothesis fails

Scope: small. vhost-user does not work on macOS. Then the M5 main loop runs on the Legion without a window, and the Mac views results as files. Architecture unchanged.

## Feeds

Chapter 09, chapter 13, M5.3. On failure: M5 main loop on the Legion.
