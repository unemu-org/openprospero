---
layout: bead.njk
permalink: "beads/op-gf6-14.html"
id: "op-gf6.14"
title: "477: translation of MAP_SYSTEM and the other mmap bits for Sony, without direct memory"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

Split out of op-gf6.7, because it blocks demo op-s98.17 (run 6 B: libc maps the heap with mmap(0x880000000, 16 MiB, RW, MAP_SYSTEM|MAP_ANON) and gets EINVAL; docs/research/s98-17-eboot-blockers.md §14). Scope: the 477 adapter translates the bits according to chapter 05 (0x2000 MAP_SYSTEM outside the game budget, 0x80 with MAP_FIXED is MAP_EXCL, 0x100 MAP_GUARD, 0x200000/0x400000 unchanged, anon without SHARED/PRIVATE is PRIVATE), preserving 16 KiB pages. Without /dev/dmem, 586, 572 and the budget (these stay in op-gf6.7); the budget only as an explicit place for a counter, if needed.
