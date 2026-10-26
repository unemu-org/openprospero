---
layout: bead.njk
permalink: "beads/op-5ry-40.html"
id: "op-5ry.40"
title: "F1: GCN compute shaders on PS4 as the ground truth for semantics"
status: "Open"
type: "Task"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Extend the console harness (ps4-abi-console-run) to run small GCN compute shaders through GNM (sceGnmDispatchDirect on a compute or graphics queue) with set user SGPRs and an input/output buffer; read the result to klog or a file. Case format = the same data file as the GCN interpreter tests (code + input registers/memory + expected result). First, the list of open semantic questions from the interpreter port. Chapter 12. Requires PS4 11.00 and the owner.
