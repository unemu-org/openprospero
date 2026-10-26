---
layout: bead.njk
permalink: "beads/op-gf6-29.html"
id: "op-gf6.29"
title: "Jail gap: a jailed Sony process can make the kernel send SIGIO to a prison0 process in its session"
status: "Open"
type: "Bug"
priority: "Backlog"
assignee: "Unassigned"
origin: "human"
updated: "37m ago"
---

Low priority by owner decision 2026-10-21 (security is not a goal now). jexec keeps the launching shell's session; FreeBSD fsetown() checks only session equality (pget without PGET_CANSEE) and pgsigio() checks uids but not prisons. A jailed Sony process can therefore set a prison0 process in its session as SIGIO owner (fcntl F_SETOWN, FIOSETOWN/TIOCSPGRP/SIOCSPGRP ioctl, or accept() inheriting a listener's owner) and trigger SIGIO into prison0. Tried fixes, both dropped: per-path owner adapters (incomplete), and a jail-local session via a setsid helper plus an exec guard (broke the interactive runner: setsid fails for a process-group leader, and uprintf diagnostics vanish without a controlling tty). Proper fix: an upstream prison check in pgsigio/fsetown (description in docs/research/m3-freebsd-class.md), or the supervisor (op-gf6.20) launching Sony processes in their own session.
