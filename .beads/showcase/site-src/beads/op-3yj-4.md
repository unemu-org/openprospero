---
layout: bead.njk
permalink: "beads/op-3yj-4.html"
id: "op-3yj.4"
title: "GPU executor: dispatch watchdog (shader looping in hardware)"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

The recompiler translates faithfully: a GCN program that never terminates in hardware yields a module that also never terminates (case e07 from adversarial review 8c v2; interp: StepLimit). The guest is hostile input, so the executor must bound dispatch time: a fence timeout, or an iteration counter injected into the loop, and a named error/fault instead of hanging the host. To decide at design time: the mechanism (VkFence timeout vs. a counter in SPIR-V), recovery after VK_ERROR_DEVICE_LOST on MoltenVK, and the report to the guest. Depends on the compile ladder op-3yj.2. Chapter 09 and risk map 15 to be updated at closing.
