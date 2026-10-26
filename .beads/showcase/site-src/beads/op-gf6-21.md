---
layout: bead.njk
permalink: "beads/op-gf6-21.html"
id: "op-gf6.21"
title: "freebsd-class syscalls in the Orbis table: ABI audit and enablement (97, 209, 480 and the rest)"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "23m ago"
---

Run B no. 13 (docs/research/s98-17-eboot-blockers.md §20): eboot gets ENOSYS from syscalls which in the contract have the freebsd class (number, arguments and FreeBSD implementation) but status missing: 97 socket, 209 poll, 480 ftruncate; after ftruncate ENOSYS the shm object has size 0 and the process dies with SIGBUS. contracts/orbis/syscalls.toml has 189 such records. Task: audit each freebsd-class record with status missing against FreeBSD stable/15 (whether the ABI from PS4 11.00, based on FreeBSD 9, matches today's entry: structures, flags, COMPATn entries, required modules), and split them into: enable as is / enable as COMPATn / move to an adapter (separate bead) / leave missing with a reason. Enable the safe groups with tests in tests/orbis (the contract requires a test for each live record), starting with 97, 209, 480. Audit note in docs/research, chapter 03, and KPI in ADR-011 if applicable. Orbis processes only.
