---
layout: bead.njk
permalink: "beads/op-5ry-22.html"
id: "op-5ry.22"
title: "S18: Console file tree"
status: "Open"
type: "Spike"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

## Question

Which paths do libkernel, libc and the first Sony processes open, which of them must be writable,
and is a jail with nullfs mounts enough to recreate them?

## Why it blocks

Chapter 07 assumes zero kernel code for the file system. If Sony code depends on behaviour that
nullfs does not provide (e.g. `st_dev`/`st_ino` equal to 0 on `/data`), a layer in the personality is needed.

## Foundations

F2, F3

## What we know

- On `/data` the console returns `st_dev`, `st_ino`, `st_nlink` equal to 0 (orbsdk doc-5).
- Processes have no working directory (orbis-compat).
- ATL-88 collects the device and file paths passed to `open`.

## Hypothesis

Mounts are enough: `/system`, `/system_ex` (dump, read-only), `/app0` (application), `/data`,
`/user` (write), `/dev` (devfs with rules). Differences in `stat` do not affect Sony code.

## Method

1. From ATL-88: fixed paths passed to `open`, `stat`, `opendir`.
2. Build a jail layout with nullfs and run libkernel (after M2) with DTrace on `open*`.
3. For each `ENOENT` on a console path: add a mount or record the requirement.

## Time box

2 days for the static part; then incrementally in M3.

## Result

`runtime/supervisor/layout.toml` and a list of behaviours that nullfs does not provide.

## Done when

Initialisation of libkernel and libc reports no missing paths.

## If the hypothesis fails

Scope: medium. Sony code depends on behaviour that nullfs does not give. Then a path layer is built in the
personality (pattern `kern_alternate_path`). Chapter 07 changes.

## Feeds

Chapter 07, M3.3.
