---
layout: bead.njk
permalink: "beads/op-5ry-39.html"
id: "op-5ry.39"
title: "opgpu: dead transport error path and seq deduplication"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Kernel gc: when opgpu(4) reports a dead transport (ENOSPC/timeouts), the error goes to GPU processes via equeue/ERROR; runtime: dropping duplicates by seq (at-least-once delivery). Chapter 09.
