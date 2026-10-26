---
layout: bead.njk
permalink: "beads/op-gf6-19.html"
id: "op-gf6.19"
title: "Start SceSysCore → SceShellCore under opsupervisor (plan S23 §7)"
status: "Open"
type: "Task"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Nine steps from docs/research/s23-syscore-boot.md §7: the init→SysCore contract (flags, budget, argv/env/fd, authinfo, process type), the file tree and library profile, mechanisms (evf/sema/622, rfork+exec+kqueue, budgets/authinfo), SysCore as a child of the supervisor, spawn of ShellCore, ShellCore stages up to SceLncService, connection of the title and 0x30013, the remaining services, then removal of the auxiliary processes. Depends on op-gf6.16 (IPMI), op-gf6.17/18 (evf/sema), op-gf6.5 (authinfo), op-s98.9 (fork/exec), the supervisor and the jail (chapters 07/08).
