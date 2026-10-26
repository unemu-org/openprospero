---
layout: bead.njk
permalink: "beads/op-3yj-3.html"
id: "op-3yj.3"
title: "Port 8c+: SCC from the per-line mask at s_cbranch_scc* (LLVM kill pattern)"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Question O-1 from docs/research/port-gcn-spirv-8c.md. Every LLVM program with kill has s_andn2_b64 s[..], s[..], vcc; s_cbranch_scc0. Today this is named error W3 (LLVM 96/159). The H-pas rule for SCC (as for EXEC) gave 115/159 compatible (MEASURED in 8c). To do: proof that disabled lines have no effects visible to the host (exports, messages, scalars read later), or a separate computation of SCC for the whole wave. Without proof it stays a named error. Separate review before merge.
