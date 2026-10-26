---
layout: bead.njk
permalink: "beads/op-5ry-31.html"
id: "op-5ry.31"
title: "S07: pages16k and pages16k_unmap on PS4"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Run tests/experiments/pages16k{,_unmap}.c on PS4 11.00 and fill in .expected. Settles whether munmap of a part of a 16 KiB page also extends the range (VM assumes so). Plus probes from docs/research/s07-pages16k.md: auxv from our own crt, MAP_ALIGNED(12/13), mmap of a file with offset 0x1000, accepted Sony bits, ReserveVirtualRange with length 0, MapDirectMemory2 with 0x1000, syscall 677.
