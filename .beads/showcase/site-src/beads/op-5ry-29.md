---
layout: bead.njk
permalink: "beads/op-5ry-29.html"
id: "op-5ry.29"
title: "S04: experiments dynlib on PS4 (dynlib_list, dynlib_dlsym_forms, dynlib_loadstart)"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Run tests/experiments/dynlib_{list,dlsym_forms,loadstart}.c on PS4 11.00 and fill in their .expected. They confirm the kernel/libkernel split from S04 (order of 592, fields 608/649, name forms in 591, relocations before init). Requires the console and the owner. Feeds chapter 04.
