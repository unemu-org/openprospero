---
layout: bead.njk
permalink: "beads/op-3yj-1.html"
id: "op-3yj.1"
title: "8b: static check of direct SGPR/VGPR indices against the wave allocation"
status: "Closed"
type: "Task"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

ISA guide 3.6.1: access to SGPR/VGPR outside the allocation (PGM_RSRC1) reads SGPR0 / does not write. Today both sides apply this only to s_movrel. A direct index outside the allocation is detectable statically: a named error in the recompiler and an error in the interpreter; v_movrel* in 8b as s_movrel. docs/research/port-gcn-spirv-8a.md round 3.
