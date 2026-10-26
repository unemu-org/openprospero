---
layout: bead.njk
permalink: "beads/op-5ry-42.html"
id: "op-5ry.42"
title: "S01: experiments /dev/gc and /dev/dce on PS4 (E1 gc_probe, E3 dce_probe, E2 gc_submit)"
status: "Open"
type: "Task"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Run tests/experiments/s01_{gc_probe,dce_probe,gc_submit}.c on PS4 11.00 and fill in the .expected files. WARNING: step S6 of E2 sends an IB from outside the process and may hang the GPU — only on a console that can be restarted, and as the last step.
