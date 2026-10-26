---
layout: bead.njk
permalink: "beads/op-bmr-6.html"
id: "op-bmr.6"
title: "ADR-011 candidate: personality handler names without the sys_/orbis_ prefix"
status: "Open"
type: "Chore"
priority: "Backlog"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

The syscalls.master generator (sys/tools/syscalls) adds the prefix, so probes and ktrace show orbis_mmap instead of mmap. It needs a hook in the generator; low priority (chapter 10).
