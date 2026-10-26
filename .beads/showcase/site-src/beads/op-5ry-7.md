---
layout: bead.njk
permalink: "beads/op-5ry-7.html"
id: "op-5ry.7"
title: "S03: Equeue and events"
status: "Closed"
type: "Spike"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Do `sceKernelCreateEqueue`, `sceKernelAddUserEvent`, `sceKernelWaitEqueue` and the GPU/flip events sit
on FreeBSD `kqueue`/`kevent`, and what filters and fields does Sony add?

## Why it blocks

GPU fence and flip reach the process as events (chapter 09). If equeue is kqueue, the Sony filters
are a few `EVFILT_*` in the personality; if not, a separate mechanism is needed.

## Foundations

F1, F2

## What we know

- `kevent` (363) is one of the most reached numbers in the ATL-88 measurements (20 PS4 functions).
- On the console `kevent` is 32 bytes, i.e. the layout from before FreeBSD 12 (orbsdk).
- mesa-ps4 does not use equeue; it polls the EOP label in memory.

## Hypothesis

Equeue is kqueue with extra filters (GPU EOP, flip, user events) and a `udata` field that
libkernel uses for its own structures.

## Method

1. ATL-88: syscalls reached through the functions `sceKernel*Equeue*` and `*Event*`.
2. On the console: a payload that creates an equeue, adds a user event, registers a VideoOut flip
   event and logs the raw `kevent` structures before and after `WaitEqueue`.

## Time box

3 days.

## Result

List of filters with numbers, fields and trigger semantics; design of `sce_event.c`.

## Done when

The user event and the flip event are described at the level of the raw `kevent`.

## If the hypothesis fails

Scope: medium. Equeue is not kqueue. Then a custom event object is built in `sys/compat/sce`; chapter 06 and the delivery of GPU events in chapter 09 change, the GPU protocol does not.

## Feeds

Chapter 06, chapter 09, M3, M5.
