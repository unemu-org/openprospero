---
layout: bead.njk
permalink: "beads/op-5ry-43.html"
id: "op-5ry.43"
title: "S01: compute queue — layout of 0xc030810d and doorbell page semantics"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

MapComputeQueue (ioctl 0xc030810d) and DingDong (writing the pointer to the doorbell page without a syscall): argument layout, ring, dispatch; how the runtime should notice the write (polling vs. write protection). Chapter 09, point 7.
