---
layout: bead.njk
permalink: "beads/op-bmr-30.html"
id: "op-bmr.30"
title: "Hardening F10/F14: gc/dce post with sce_proc_hold, remove debug.sce_event_post"
status: "Open"
type: "Task"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

sce_event_post on another process must hold a reference (sce_proc_hold/release). Remove the test hook debug.sce_event_post once gc/dce raise events. docs/research/harden-personality.md F10, F14.
