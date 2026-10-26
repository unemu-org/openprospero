---
layout: bead.njk
permalink: "beads/op-3yj-5.html"
id: "op-3yj.5"
title: "Port 8d+: buffer atomics in gcn-spirv (MUBUF atomic, glc)"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

In 8d, atomics are a named error (R-M4 in docs/research/port-gcn-spirv-8d.md): with glc, the value returned by a line depends on the order of lines, which the guide does not specify. Corpora: two interp cases, both glc. To do: ordering semantics (console question in F1 op-5ry.40), variant glc=0 with one commutative operation, differential test with several lines at the same address. Separate review.
