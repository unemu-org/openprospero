---
layout: bead.njk
permalink: "beads/op-5ry-32.html"
id: "op-5ry.32"
title: "PM4 dump with memory: extend ps4-gnm-scrape"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

The GoldHEN plugin ps4-gnm-scrape (unemups4/tools) dumps only the DCB bytes. For F4 and S11 we need the memory that the DCB addresses: shaders (.sb), V#/T# descriptors, vertex and index buffers, textures, labels, real DCB addresses. Then conversion to the dump format from graphics/protocol/SPEC.md. Celeste frame condition in F4. Requires the console and the unemups4 owner.
