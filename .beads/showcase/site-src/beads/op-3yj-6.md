---
layout: bead.njk
permalink: "beads/op-3yj-6.html"
id: "op-3yj.6"
title: "Port 8d+: relaxing R-M7 (scalar read before vector write)"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

R-M7 in docs/research/port-gcn-spirv-8d.md is in the strict version: in a program with a vector write, every scalar read gets a wave barrier, and a read under per-line control, after a possible per-line error, or in a stage without a barrier (VS/PS) is a named error. Cost (MEASURED in 8d): game corpora and interp 0, LLVM buffer corpus 59 -> 33. Candidates from the log: (1) a per-line error before the barrier sets a flag instead of ending the call, (2) a scalar read before an instruction that may stop the line, (3) a barrier before the first write when all writes are at level 0, (4) disjointness of ranges from the origin of V# is ruled out, because decision O-1 (buffers via VA) excludes tracking the origin. Each relaxation requires proof in the log and a separate review. Do it when game shaders start hitting this.
