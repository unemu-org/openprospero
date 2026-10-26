---
layout: bead.njk
permalink: "beads/op-5ry-26.html"
id: "op-5ry.26"
title: "F1: measure the BinLoader input contract on PS4"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Payload that logs the registers on entry, stack alignment and protection of its own pages. Replaces the exp-loader assumption (rdi=rsi=0, stack aligned to 16 B; docs/research/f3-kernel-lab.md). Requires a PS4 11.00 console and the owner. Feeds chapter 12.
