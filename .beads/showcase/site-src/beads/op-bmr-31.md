---
layout: bead.njk
permalink: "beads/op-bmr-31.html"
id: "op-bmr.31"
title: "Hardening R14: read guest memory without &mut slice before PM4 parsing"
status: "Open"
type: "Task"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

opgpu-vhost creates a &mut [u8] over guest memory, which is formally aliasing UB and gives a TOCTOU when the guest changes the data during the run. Before parsing PM4 from guest memory in M5, switch to volatile reads or a copy. docs/research/harden-opgpu.md R14.
