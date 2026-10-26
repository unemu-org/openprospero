---
layout: bead.njk
permalink: "beads/op-gf6-15.html"
id: "op-gf6.15"
title: "588: memory range name (mname) for Sony processes"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

Split out of op-gf6.8, because it blocks demo op-s98.17 (run 7 B: libc names the heap with 588 right after mmap MAP_SYSTEM; ENOSYS ends the start with a trap; docs/research/s98-17-eboot-blockers.md §15). Scope: 588 with the facts from orbdata (arguments, name length), the name stored at mapping as metadata from op-gf6.14 and visible where the console shows it (572 virtual_query, if established; otherwise storage only), errors for a range outside the map, an invalid length and a bad pointer. No memory pools, 379 and 628.
