---
layout: bead.njk
permalink: "beads/op-gf6-28.html"
id: "op-gf6.28"
title: "evf_create rejects attr 0x121 used by libSceNpManager (EINVAL)"
status: "Closed"
type: "Bug"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "10m ago"
---

Run 15 (2026-10-21, main afcb79e): the PS4 host app calls 538 evf_create(name, attr=0x121, pattern=0) from libSceNpManager start and gets EINVAL, because kernel/sys/compat/sce/sce_evf.c:286 accepts only attr bits 0x33. Bit 0x100 is set by real Sony code that works on the console, so it is a valid attribute. Accept 0x100 (store it), find from orbdata/library reading what libkernel uses it for (likely process-shared/named visibility), document the meaning as READ or provisional in docs/research/m3-evf.md, add a host test and a guest case with attr 0x121, and list the measurement for the next console round. NpMgr then reports 0x80020016 (EINVAL) today.
