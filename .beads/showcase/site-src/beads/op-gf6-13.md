---
layout: bead.njk
permalink: "beads/op-gf6-13.html"
id: "op-gf6.13"
title: "Hardening F7: sce_proc in the child after fork/vfork/rfork"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Once 2/66/251 are wired up, the child must get a copy or a new sce_proc table (today p_emuldata is NULL). docs/research/harden-personality.md F7.
