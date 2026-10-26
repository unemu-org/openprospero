---
layout: bead.njk
permalink: "beads/op-5ry-35.html"
id: "op-5ry.35"
title: "Initial MXCSR of the process and thread on PS4 and PS5"
status: "Open"
type: "Task"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Read MXCSR at payload start and in a new thread (ps4-abi run), on PS4 11.00 and PS5 7.00. If MM=1, the personality starts with the same value (today 0x1f80), and tests dependent on MM run only on KVM. Feeds chapters 06 and 12 (S19).
