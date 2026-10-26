---
layout: bead.njk
permalink: "beads/op-gf6-27.html"
id: "op-gf6.27"
title: "Sony jail gets its own devfs with a ruleset (no mem, kmem, io or raw disks)"
status: "Closed"
type: "Task"
priority: "Critical"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "2h ago"
---

Owner decision 2026-10-21: right after op-gf6.24 step 1 merges, close the device exposure. Step 1 uses path=/, so the jail sees the host /dev and jailed root can read /dev/mem, /dev/kmem and raw disks (PRIV_KMEM_READ; securelevel=3 only blocks writes). Give the jail its own root directory (e.g. a nullfs mount of / or a minimal tree) with mount.devfs and a devfs ruleset that exposes only the devices Sony userspace needs (null, zero, random/urandom, the Sony personality devices such as dmem*, ...), each justified. The full jail tree with read-only /system stays in op-gf6.20. Tests: inside the jail /dev/mem, /dev/kmem, /dev/io and disk devices do not exist; Sony images and all Orbis checks still pass.
