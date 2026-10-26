---
layout: bead.njk
permalink: "beads/op-5ry-57.html"
id: "op-5ry.57"
title: "S22: IPMI (622) and the SceLncService service for the PS4 title"
status: "Closed"
type: "Spike"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "58m ago"
---

## Question
How does IPMI work on PS4 11.00 (syscall 622 and possibly others), what does the title (host app eboot.bin and a typical game) want from the SceLncService service and other services through IPMI on the startup path, and should OpenProspero run the original Sony services (SceShellCore and others from the 11.00 dump), or provide its own small replacements?

## Why it blocks
Demo op-s98.17 (run 10 B, docs/research/s98-17-eboot-blockers.md §18): after preloading 24 modules, sceIpmiMgrCreateClient(SceLncService) gets ENOSYS from 622 and the module ends with SIGILL. Chapter 08 (services and IPC) assumes S15 (op-5ry.19, PS5); this is its slice for PS4 and one service.

## Foundations
The full decrypted 11.00 firmware outside the repo (~/src/orbkit-dev/obj/ps4fw-11.00/11.00), orbdata (chapter 11), chapter 08, S05.

## What we know
The IPMI client is created by libSceIpmi; error 0x8002004E = ENOSYS from 622. The Sony services are vsh processes (SceShellCore, SceSysCore) in system/vsh and system/sys.

## Hypothesis
IPMI is one syscall with multiplexed operations (create server/client, connect, send/recv sync and async, event flags) on kernel objects; it can be built on FreeBSD mechanisms in sys/compat/sce without changes to the tree. The title on the startup path needs a few simple answers from SceLncService (e.g. application state), which a small service can give; the full original services require the SysCore startup chain and are a separate, larger step.

## Method
1. Statically (reading, without copying bytes): libSceIpmi — the list of operations of 622, argument layout, objects (server, client, session, event flag), sync/async semantics; on the server side — which module/process registers SceLncService (grep of service names in system/vsh, system/sys).
2. Statically: on the title's startup path (Sysmodule, SystemService, UserService, AppContent etc.) — which IPMI services and which methods are called, with what data, and what happens on error (tolerated or fatal).
3. Optionally on the console (the owner may enable PS4): a trace of 622 in the game process through the host app.

## Time box
3 days.

## Result
Note docs/research/s22-ipmi.md: the ABI of 622 (operations, structures), a map of the services called at startup with their methods and error tolerance, a recommendation: original services vs own replacements for the title's start, with cost and risk; a list of kernel mechanisms to implement.

## Done when
It is known what the kernel must provide for IPMI and which service must answer for the host app to get through startup to main/result; decision (a)/(b) is ready for the owner.

## If the hypothesis fails
If IPMI requires mechanisms outside FreeBSD in a way that is impossible in sys/compat: a new plan B bead (a hook in the kernel, ADR-011) and an entry in the risk map (15-risks).

## Feeds
Chapter 08, ADR (original vs replacement services), op-s98.17.
