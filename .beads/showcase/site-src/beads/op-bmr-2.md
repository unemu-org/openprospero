---
layout: bead.njk
permalink: "beads/op-bmr-2.html"
id: "op-bmr.2"
title: "CI runner for the BC-250 bare-metal board"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "1h ago"
---

Owner decision 2026-10-21: CI runs on the BC-250 board bare-metal, not in a Proxmox VM on Legion. A runner that, after each commit, builds the image, deploys it to the BC-250 (USB, PXE or another method from S08b op-5ry.23), boots it and runs the smoke and Orbis checks over the board's console/result channel. The controller host and the deploy method follow from S08b.
