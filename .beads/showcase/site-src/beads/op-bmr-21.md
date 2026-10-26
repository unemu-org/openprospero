---
layout: bead.njk
permalink: "beads/op-bmr-21.html"
id: "op-bmr.21"
title: "GCN: s_mov_fed_b32 and VOP3 readlane/writelane/readfirstlane forms on hardware"
status: "Open"
type: "Task"
priority: "Backlog"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

ACO knows s_mov_fed_b32 (0x35), the guide and LLVM do not; the guide has VOP3 readlane/writelane/readfirstlane forms, LLVM rejects them. Plus a second oracle (CLRX outside the tree, GPL) for MIMG vaddr widths and SOPP spelling.
