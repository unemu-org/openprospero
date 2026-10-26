---
layout: bead.njk
permalink: "beads/op-gf6-23.html"
id: "op-gf6.23"
title: "MAC policy mpo_priv_check for Sony processes (D3, op-5xv.8)"
status: "Closed"
type: "Task"
priority: "Critical"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

Owner decision 2026-10-21: one MAC hook (mpo_priv_check) closes the privileges of Sony processes instead of per-call adapters, in line with D3 in docs/research/m1-privileged.md (the third live call with a path to privileges). Reason: op-gf6.21 enables FreeBSD syscalls which, as root without a jail, reach into the system (cpuset_setaffinity with CPU_WHICH_IRQ/CPU_LEVEL_ROOT, sched_setscheduler/setparam/setpriority for foreign pids, PF_ROUTE, SOCK_RAW, ports <1024, setrlimit hard, set*id). Scope: the policy denies privileges to Orbis processes by default, with an explicit, justified list of allowed ones; the identity of a Sony process is established robustly (cred label or sysvec, decision in a note); native processes unchanged; it also closes the sysctl write gap via 202 (op-s98.11), if that follows from the same policy. Tests: an Orbis guest gets EPERM on the examples from the review, a native process gets success. Documentation: chapter 03, a note in docs/research, ADR-011 (dependencies on the MAC interface), risk map if applicable.
