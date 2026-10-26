---
layout: bead.njk
permalink: "beads/op-gf6-25.html"
id: "op-gf6.25"
title: "Sony processes with the game's uid instead of root (after measurement on the console)"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Second step after op-gf6.24: measure on PS4 11.00 the uid/gid/groups and jail id of the game process (an experiment in tests/experiments), and run the Sony processes with that uid in the jail, as on the console; this closes the privileges that the jail alone does not take away from root (setrlimit hard, set*id).
