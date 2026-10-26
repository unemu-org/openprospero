---
layout: bead.njk
permalink: "beads/op-zt3.html"
id: "op-zt3"
title: "tests/orbis: make the gate faster and allow running only the needed checks"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "2h ago"
---

After switching to the COM2 channel (op-57b), the orbis step in tools/check.sh takes about 600–730 s instead of about 340 s (gate 20261020-113156: 726 s). Find where the cost comes from (slow console writes at 10 ms per character, extra frame and dmesg commands, wait_exit) and shorten it without weakening the checks.
