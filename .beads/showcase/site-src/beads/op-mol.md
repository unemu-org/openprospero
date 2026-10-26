---
layout: bead.njk
permalink: "beads/op-mol.html"
id: "op-mol"
title: "T2: Original Sony services boot (SysCore, ShellCore)"
status: "Open"
type: "Epic"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "7m ago"
---

Target epic. Done when: the original SceSysCore starts SceShellCore under the supervisor in the VM and the service endpoints (e.g. SceLncService) answer over IPMI; required: IPMI steps 2-8, shared event flags and semaphores, fork/exec, signal frame, supervisor tree with read-only /system, budgets, authinfo, devices (chapter 08, S23 plan).
