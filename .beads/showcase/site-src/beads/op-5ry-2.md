---
layout: bead.njk
permalink: "beads/op-5ry-2.html"
id: "op-5ry.2"
title: "F2a: ATL-88 stage 1 (summary of kernel interfaces of 22 libraries)"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

## Goal

One measured inventory of everything the Sony libraries expect from the kernel, for PS4 11.00 and PS5 7.00: syscall numbers, ioctl commands with sizes, device and file paths, sysctl names, `mmap` protections and flags, names of semaphores, event flags and shared memory. The spikes read this inventory instead of measuring each one separately.

## What already exists

- Survey `.research/kernel-interfaces-survey.md` (2026-10-14): 349 syscall numbers and 31 ioctl commands on PS4, 374 and 34 on PS5, from 22 libraries per platform.
- Plan `.research/kernel-interfaces-plan.md`: three stages, format `orbatlas-kernel/1` in `measured/<platform>/kernel/`, summary `orbatlas-kernel-summary/1`, tasks ATL-88.1–88.20.
- orbatlas rules: "report, do not infer", the provenance of every fact, no names for PS5 numbers (decision-20), no Sony code in the results.

## Design

- The work takes place in orbatlas, according to its rules (worktree, tests, merge by the coordinator).
- From ATL-88 OpenProspero needs, above all:
  1. all 22 libraries → **all** images from the dump (413 on PS4, 521 on PS5), because initialization and services use libraries outside the current list;
  2. paths passed to `open` (S18, S01, S02);
  3. names passed to the semaphore, event flag and `shm_open` functions (S15);
  4. a map: export function → set of syscalls and ioctls (S05, S06).
- OpenProspero reads the result from orbdata at the commit recorded in `contracts/orbdata.lock` (chapter 11).

## To be settled along the way

- The order of the ATL-88 tasks, so that points 1–4 come first.
- Whether the scan of all images fits within the orbatlas measurement time.

## Done when

The summary for both platforms is in orbdata, and each spike listed under "Used by" reads its input from it.

## Scope

The orbatlas and orbdata repositories; OpenProspero only reads.
