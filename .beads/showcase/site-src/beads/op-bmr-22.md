---
layout: bead.njk
permalink: "beads/op-bmr-22.html"
id: "op-bmr.22"
title: "GCN interpreter over the control-flow graph with whole-wave semantics"
status: "Closed"
type: "Task"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

Port of the interpreter from unemups4 (interp.rs), rewritten: it executes cfg::Program with PC and whole-wave conditions (without structurize), VCCZ = VCC == 0. Chapter 09, port 6.
