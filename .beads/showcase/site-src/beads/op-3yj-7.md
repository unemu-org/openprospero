---
layout: bead.njk
permalink: "beads/op-3yj-7.html"
id: "op-3yj.7"
title: "Harness: separate scalar memory error bit in the error word"
status: "Open"
type: "Task"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Fault::Memory is one bit for both scalar and vector errors. In an SMRD program, check_faults_with therefore accepts a vector memory fault from a line outside EXEC when some line in EXEC correctly reports its own fault (review 8d round 5, variant H1c). Split the bit (e.g. Fault::ScalarMemory) in the recompiler and in the test ABI, and narrow the rule for lines outside EXEC to scalar faults. Note: docs/research/port-gcn-spirv-8d.md, "Coordinator review, round 4".
