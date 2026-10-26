---
layout: bead.njk
permalink: "beads/op-gf6-22.html"
id: "op-gf6.22"
title: "Orbis signal frame and sigreturn 417: a handler that returns"
status: "Open"
type: "Task"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Orbis processes inherit the native amd64 signal trampoline (sigtramp.S), which after the handler calls 417 sigreturn; 417 is UNIMPL in the Orbis table (S06 left it unresolved), so a handler that returns does not resume the thread. That is why op-gf6.21 leaves 37 kill, 456 sigqueue and the signal notification modes in 461 disabled. Task: establish the signal frame layout, ucontext/mcontext and FPU/XSAVE state that libkernel 11.00 expects (orbdata, reading the libraries, measurement on the console through an experiment), design the Orbis frame and trampoline and 417, then enable 37, 456 and 461 with tests for a handler that returns, and unblock the IPMI cases with EINTR that require returning from the handler. Orbis processes only.
