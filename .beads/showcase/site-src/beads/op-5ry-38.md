---
layout: bead.njk
permalink: "beads/op-5ry-38.html"
id: "op-5ry.38"
title: "Diagnostics: gdb script loading module symbols and Sony export symbols in sce-ustack"
status: "Open"
type: "Task"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

1) Python script for gdb: reads kern.sce.dynlib_maps, makes copies with e_type ET_EXEC and add-symbol-file for each module. 2) sce-ustack: names of Sony exports from the kernel export table (NID + st_value) and the orbsdk NID base; result: module`nazwa+off. 3) Probe sce:::dynlib-unmap on 595. Chapter 10, S20.
