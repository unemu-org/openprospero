---
layout: bead.njk
permalink: "beads/op-5ry-17.html"
id: "op-5ry.17"
title: "S13: PS5 syscalls"
status: "Open"
type: "Spike"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

## Question

What do the syscall numbers reached by PS5 7.00 libraries do, in particular 140, 701–723 and 725–728 (which do not exist on PS4), and do numbers shared with PS4 have the same semantics?

## Why it blocks

The Prospero personality table has no source of names or semantics (orbatlas decision-20). Without it, M4.0 will not reach the DoD of M1–M3.

## Foundations

F1 (on PS5), F2

## What we already know

- ATL-88: 374 numbers on PS5 7.00, 346 shared with PS4; 267 exports are direct syscall stubs (252 distinct numbers), read from the first 12 bytes of the export.
- PS5 has additional ioctl groups `'H'`, 0xac, 0xae, 0xaf.
- No syscall table or kernel error map for PS5 (decision-20).

## Hypothesis

Numbers shared with PS4 have the same semantics; 701–728 are new calls (memory, processes, security) that can be grouped by the libkernel exports that call them.

## Method

1. For each number: the list of exports that reach it, with names from `names/ps5`.
2. On a PS5 console (after S14): call selected numbers with boundary input and compare with PS4.
3. For 701–728: grouping by exports and description of the observed effects.

## Time box

5 days for the first classification.

## Result

`contracts/prospero/syscalls.toml` with the class and source of each number.

## Done when

Each number from the PS5 libkernel initialization has a class and a test.

## If the hypothesis fails

Scope: small. More PS5 numbers have semantics different from PS4. Adapters are added; architecture unchanged.

## Feeds

Chapter 14, M4.0.
