---
layout: bead.njk
permalink: "beads/op-5ry-10.html"
id: "op-5ry.10"
title: "S06: Orbis syscall numbers and FreeBSD semantics"
status: "Closed"
type: "Spike"
priority: "Low"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

For each of the 349 syscall numbers reached by PS4 11.00 libraries: is it a FreeBSD syscall with that number and the same semantics, a `freebsd11_*` version, or a Sony-specific call?

## Why it blocks

The personality table (chapter 03) classifies each number as `freebsd`, `adapter` or `sony`. A classification error is a silent semantic error.

## Foundations

F1, F2

## What we already know

- ABI-146: 127 thin wrappers use numbers shared by FreeBSD 9 and 11, with arity matching `syscalls.master`.
- Sony renumbered some calls: the raw `_umtx_op` 454 returns `ENOSYS`.
- PS4 only: numbers 677, 678, 679. Numbers above the FreeBSD 11 range are Sony calls (e.g. 533, 534, 591–674).
- Matching arity is evidence of shape, not of behaviour (warning in `names/libkernel.yaml`).

## Hypothesis

Numbers below about 500 are mostly FreeBSD 9/11 with identical semantics; the exceptions (umtx, part of the thread and signal calls) can be detected by a test.

## Method

1. Take the list of numbers from ATL-88; add arity and the FreeBSD name from orbdata where available.
2. For each `freebsd` number: a test on the console through `ps4-abi-console-run` with boundary input (bad descriptor, NULL, wrong flag) and comparison of errno with FreeBSD 11.4.
3. Move the numbers that differ to `adapter` or `sony`.

## Time box

5 days for the first classification; then incrementally.

## Result

`contracts/orbis/syscalls.toml` with the class of each number and a reference to the fact and the test.

## Done when

Each number from the libkernel initialization (S05) has a class confirmed by a test.

## If the hypothesis fails

Scope: small. More numbers have Sony semantics. Adapters are added; the personality boundary and the syscall table stay.

## Feeds

Chapter 03, chapter 06, M1, M3.
