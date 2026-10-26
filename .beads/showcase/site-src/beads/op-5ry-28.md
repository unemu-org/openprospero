---
layout: bead.njk
permalink: "beads/op-5ry-28.html"
id: "op-5ry.28"
title: "F1: console/VM klog diff with identifier masking"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

tools/experiments/diff: runs an experiment on the console and in the VM, masks the commit in the stamp and other identifiers (as ingest-klog --cut-from does), and makes the diff. Input: tests/orbis/klog.py from F3.
