---
layout: bead.njk
permalink: "beads/op-4h1.html"
id: "op-4h1"
title: "T1: Host app starts like a title (no services)"
status: "Open"
type: "Epic"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "7m ago"
---

Target epic (owner decision 2026-10-21, op-5ww). Done when: the host app eboot.bin (tests/experiments/host) starts in the VM inside the jail through the real libkernel/libc, loads all its modules, reaches main and runs the console experiments that need no services with the console's results, as a gate check (op-gf6.31); start-path ENOSYS cleaned up or justified. Reached as a demo in run 16 (docs/research/s98-17-eboot-blockers.md section 21).
