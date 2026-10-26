---
layout: bead.njk
permalink: "beads/op-5ry-36.html"
id: "op-5ry.36"
title: "Dump tool: SELF header and syscall 607 result per file"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

When dumping, save a file next to each ELF: <module>.authinfo.json (SELF header fields, result of 607, tool version), optionally the raw .selfhdr; for services .authinfo.runtime.json from 587. First check the argument of 607 on the console (path or fd). PS4 11.00, then PS5 7.00. Format: docs/research/s16-authinfo.md. Owner's tool.
