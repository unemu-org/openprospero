---
layout: bead.njk
permalink: "beads/op-5ry-9.html"
id: "op-5ry.9"
title: "S05: libkernel and libc initialization"
status: "Closed"
type: "Spike"
priority: "Low"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Which syscalls, sysctls, files and devices do libkernel and libc initialization use, in what order, and what do they expect from the start stack and auxv?

## Why it blocks

The M3 DoD is passing the initialization of the original libkernel and libc. The list from this spike is the order of work in M3.1.

## Foundations

F2, F3

## What we already know

- The most frequent numbers in the ATL-88 measurements: 202 (`__sysctl`), 54 (`ioctl`), 601 (`mdbg_service`), 20 (`getpid`), 4, 5, 6 (`write`, `open`, `close`), 363 (`kevent`), 340 (`sigprocmask`).
- The orbatlas measurements show the path of a single function run, not the whole initialization.
- The entry point of the executable gets `rdi = ap`, `rsi = cleanup` (orbsdk `start.S`).
- Procparam: 0x50 bytes, magic "ORBI", `sdk_version` and pointers to `libc_param`, `mem_param`, `fs_param` (orbsdk `crt1.c`).

## Hypothesis

libkernel initialization is several dozen different calls, mainly sysctl (process and system information), procparam (598), dynlib and memory mappings.

## Method

1. On the console: a homebrew from orbsdk that does nothing at start; collect the klog. The harness does not trace syscalls today (that would need a hook in the console kernel), so we use a static measurement: sigprobe/x86jit on the libkernel initialization functions (`_init`, libc startup procedures).
2. In OpenProspero (after M2): run libkernel and record all syscalls through DTrace (S17); every `ENOSYS` is an item on the list.

## Time box

4 days for the static part; the dynamic part lasts until the end of M3.

## Result

An ordered list of initialization calls with arguments and expected results; stack layout and auxv.

## Done when

The list covers the initialization up to the first call of user code.

## If the hypothesis fails

Scope: small. The initialization list is longer than we assume. The scope of M3 changes, not the architecture.

## Feeds

Chapter 03, chapter 04, M3.1.
