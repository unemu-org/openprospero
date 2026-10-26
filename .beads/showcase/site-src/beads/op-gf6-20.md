---
layout: bead.njk
permalink: "beads/op-gf6-20.html"
id: "op-gf6.20"
title: "Supervisor: /system and its ancestors read-only in the jail (trust in the authinfo policy)"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

The authinfo policy (op-gf6.5) recognises a binary by its path in the jail, so it is only as trustworthy as the non-writable /system, /system_ex and their ancestors in the tree of the title and the services. The supervisor (chapters 07/08) must mount them nullfs ro (and nosuid where needed), with no possibility of remounting from the jail, with a test that the title cannot create or replace a file under a path from the policy.
