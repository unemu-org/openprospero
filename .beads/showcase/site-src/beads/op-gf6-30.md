---
layout: bead.njk
permalink: "beads/op-gf6-30.html"
id: "op-gf6.30"
title: "Named open of shared Sony event flags (attr 0x100) for services"
status: "Open"
type: "Task"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "20m ago"
---

sce_evf.c returns ESRCH for every 540 evf_open. READ evidence (docs/research/m3-evf.md, op-gf6.28): every event flag that Sony code opens by name is created with attr 0x100 (39 names, e.g. SceShellCore SceSystemStateMgrInfo created with 0x120), so 0x100 very likely means 'shared, openable by name'; the console measurement of open after create with 0x21 gave ESRCH. ShellCore and the system services open many such flags, and NpManager's per-pid 'SceNpMgrIpcC%08x' flag is probably opened by the NpMgr server. Design and implement named open for 0x100 flags: id returned by open, close vs delete by an opener, duplicate shared names, creator exit, jail-tree scope, authinfo if any; measure on the console first (open after create with 0x121 in another process) and record the result. Needed for T2 (original services).
