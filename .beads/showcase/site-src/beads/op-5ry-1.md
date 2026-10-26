---
layout: bead.njk
permalink: "beads/op-5ry-1.html"
id: "op-5ry.1"
title: "F1: differential experiments"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

## Goal

One C file with the experiment, the same binary payload on the console and in OpenProspero, the result as text, and the comparison as a diff. Every experiment becomes a reference test.

## What already exists

- `ps4-abi-console-run`: a flat payload (entry at offset 0, no relocations, no writable bytes, `payload.ld`), sent to the GoldHEN BinLoader on port 9090; the result is read from klog on port 3232.
- The experiment runtime `abi-core/runtime/ps4abi.{c,h}`: symbol resolution through the raw syscall 591 (name, not NID), logging through syscall 601 (`rdi = 7`).
- Result saving: `hardware/<run>/` with `.klog` and `.json`, with commit and firmware markers; format `orbatlas-hw-run/1`, which orbatlas already accepts through `ingest-klog`.
- Ready experiments, e.g. `hardware/experiments/dlsym.c`, `modlist.c`.

## Design

1. **The same payload in both worlds.** In OpenProspero the payload runs a small Sony ELF `exp-loader` (built with orbsdk through `orbis-elf.py`): it maps the payload RX and jumps to the entry with the same registers as BinLoader. The experiment binary is byte-for-byte the same.
2. **The payload uses only raw syscalls** (591 for symbols, 601 for the log, plus whatever is under test). Thanks to this, experiments with the syscalls alone work in the kernel lab (F3) long before M3.
3. **The result in the same format.** In OpenProspero syscall 601 writes to `msgbuf`; a script reads the VM's serial console and saves `hardware/<run>/` in the same format as on the console.
4. **Comparison:** `tools/experiments/diff <experiment>` runs on the console and in the VM, normalises addresses and identifiers (the same masking mechanism as `ingest-klog --cut-from`), and makes a diff.
5. **Experiments live in `tests/experiments/`.** Each has one line of description and the expected console result saved in the repository (without data identifying the console).

## To be settled along the way

- In which process BinLoader runs the payload (context, privileges, loaded modules). `exp-loader` must recreate this context as far as the experiment depends on it.
- Whether `exp-loader` can be a Sony process with a normal libkernel (after M3), or whether at first it works without libkernel, with raw syscalls only.

## Done when

- Console part: `tools/experiments/run dlsym` gives a `hardware/<run>/` record on PS4 11.00.
- OpenProspero part: the "hello" experiment (601 + `exit`) gives the same text on the console and in the VM (requires F3).

## Scope

The OpenProspero repository; it uses the code of `ps4-abi-console-run` (move or dependency, to be decided at the start).
