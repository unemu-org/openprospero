---
layout: bead.njk
permalink: "beads/op-5ry-25.html"
id: "op-5ry.25"
title: "S20: libproc, pid provider and ustack() for Sony processes"
status: "Closed"
type: "Spike"
priority: "Low"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Can the `pid` provider, `ustack()` and the libproc tools (`dtrace -c`/`-p`, `truss`) work with Sony processes, and what do they require (rtld_db, description of loaded modules, symbols)?

## Why it blocks

Chapter 10 assumes DTrace is the only tracing mechanism. S17 showed that `dtrace -c` gives "failed to control pid", and `truss` reports "ABI Orbis ELF64 … is not supported". Without `ustack()` and `pid`, debugging Sony userspace relies only on syscall probes.

## Foundations

F3, S04 (the loader shape and the module list decide what rtld_db can read).

## What we already know

- The `syscall:orbis:*` probes work when dtrace filters by `execname` or `pid` (S17).
- libproc recognises the process ABI and rejects unknown ones.

## Hypothesis

It is enough to teach libproc the Orbis ABI and give it the module list from dynlib (`get_list2`/`get_info2`), without a separate mechanism.

## Method

1. Read where libproc and truss check the ABI and how rtld_db reads the object list.
2. Check `ustack()` on an Orbis process from the S17 prototype and after S04.

## Time box

2 days.

## Done when

It is known what minimal change gives `ustack()` and `dtrace -p` for Sony processes, or that it cannot be done without a new moving part.

## If the hypothesis fails

Scope: small. Debugging Sony userspace through gdbstub and syscall probes; chapter 10 gets the limitation recorded permanently.

## Feeds

Chapter 10.
