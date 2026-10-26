---
layout: bead.njk
permalink: "beads/op-5xv-9.html"
id: "op-5xv.9"
title: "source.py: #else/#elif at the include guard level exits the guard"
status: "Open"
type: "Task"
priority: "Backlog"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Review op-5xv.3: line_depths keeps the guard's #else at depth 1, so the section header and enum in the guard's #else branch count as [KERNEL]. The file under the lock does not have such an #else (cosmetic). Fix: #else/#elif at the guard depth ends the exception.
