---
layout: bead.njk
permalink: "beads/op-gf6-17.html"
id: "op-gf6.17"
title: "Sony event flags 538–546"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "50m ago"
---

Named Sony event flags for Orbis processes according to docs/research/m3-ipmi-design.md §5 (create/delete/open/close/wait/trywait/set/clear/cancel), on FreeBSD mtx+CV in sys/compat/sce, domain as for IPMI. Semantics of the AND/OR modes, clear, multiple waiters and lifetime to be measured (extension of the s22_ipmi experiment). Needed by the original SysCore/ShellCore (S22 §6) and by the libraries (SystemService, AvSetting).
