---
layout: bead.njk
permalink: "beads/op-bmr-5.html"
id: "op-bmr.5"
title: "Report FreeBSD systrace_linux panic and propose SYSTRACE_ABI_HEADER"
status: "Open"
type: "Chore"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Panic: kldload linux64 systrace_linux, dtrace -n 'syscall:linux::entry', any Linux syscall -> Fatal trap 12 (NULL systrace_probe_func), because the module does not depend on native systrace. Repro and analysis: docs/research/s17-systrace-orbis.md. Also applies to systrace_freebsd32 and systrace_linux32 (not reproduced). Together propose the SYSTRACE_ABI_HEADER hook (tools/build/patches/systrace-abi-header.patch); after acceptance we remove the patch (ADR-011).
