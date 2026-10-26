---
layout: bead.njk
permalink: "beads/op-gf6-24.html"
id: "op-gf6.24"
title: "Sony processes only in jail: exec of a Sony image outside the jail rejected, tests and eboot in jail"
status: "Closed"
type: "Task"
priority: "Critical"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "2h ago"
---

Owner decision 2026-10-21 (replaces D3 from docs/research/m1-privileged.md and op-gf6.23): the FreeBSD jail limits the privileges of Sony processes (prison_priv_check, process visibility, sysctl only CTLFLAG_PRISON), not a MAC hook or per-call adapters. First step of the sandbox from chapter 07: the kernel rejects exec of a Sony image in prison0 (with a test); the test runner tests/orbis and starting eboot in the VM start Sony processes in a jail (jail(8) with a configuration, no new process; opsupervisor and the read-only /system tree are op-gf6.20). Jail parameters justified by the needs of the Sony libraries (sysvipc, sockets etc.). Tests: the examples from the review of op-gf6.21 (PF_ROUTE, raw socket, port <1024, cpuset IRQ/ROOT, sched on a pid outside the jail, sysctl write via 202) are refused inside the jail; a native process outside the jail is unchanged. Documentation: chapters 03 and 07, the D3 amendment in m1-privileged.md, ADR (amendment with date), risk map; op-s98.11 to be closed if the jail closes gap 202. Second step (separate bead): a regular uid instead of root, after the measurement on the console.
