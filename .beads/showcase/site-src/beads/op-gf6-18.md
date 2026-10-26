---
layout: bead.njk
permalink: "beads/op-gf6-18.html"
id: "op-gf6.18"
title: "Sony semaphores 549–556"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Named Sony semaphores for Orbis processes according to docs/research/m3-ipmi-design.md §5 (create/delete/open/close/wait/trywait/post/cancel), count/max, atomic wait for a count, on mtx+CV in sys/compat/sce. E.g. SystemService opens SceLncSuspendBlock%08x through 551 (S22 §5). Semantics to be measured.
