---
layout: bead.njk
permalink: "beads/op-gf6-16.html"
id: "op-gf6.16"
title: "IPMI 622 in sys/compat/sce: design and implementation"
status: "Open"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "5m ago"
---

Sony IPMI transport according to docs/research/s22-ipmi.md and chapter 08: server/client/session objects with KID, named endpoints, connect, invoke sync/async with buffer copying between processes, queues, session flags, timeout/EINTR, cleanup after peer death; additionally event flags 538–546 and semaphores 549–556 of Sony. First a short design (steps as for dmem), then the code. Error codes, limits and the dispatcher record to be confirmed by the experiment s22_ipmi.
