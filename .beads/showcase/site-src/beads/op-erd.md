---
layout: bead.njk
permalink: "beads/op-erd.html"
id: "op-erd"
title: "Owner decision: GPU role of the BC-250 board"
status: "Open"
type: "Decision"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "16m ago"
---

Owner decision 2026-10-21 made the AMD BC-250 (Zen 2 + RDNA 2) the bare-metal test machine instead of KVM on the Legion. Open: does the BC-250's GPU change the GPU strategy (today: opgpu over virtio/vhost-user to Metal on the Mac, M5), e.g. native RDNA 2 rendering on the board, headless CI rendering, or none? Chapters 09, 12, 13 and ADR-003 mark it as open.

---

### Comments

> **Mikołaj Mikołajczyk** · 13m ago
>
> BC-250 will be our "native" platform for OpenProspero. We will try to write a driver that passes gnm/agc commands there and behaves like on the console
