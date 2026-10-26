---
layout: bead.njk
permalink: "beads/op-5ry-19.html"
id: "op-5ry.19"
title: "S15: service IPC and init start"
status: "Closed"
type: "Spike"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "just now"
---

## Question

How does PS5 7.00 userspace start (which process is init, what does it launch, and in what order), and by what transports do the system services communicate? Does init work without being PID 1?

## Why it blocks

The supervisor (chapter 08) must start Sony's init without taking over PID 1, and the Sony IPC mechanisms that FreeBSD lacks must be implemented in `sys/compat/sce`.

## Foundations

F2 (static part), F1 on PS5 (dynamic part)

## What we know

- The plan assumes the supervisor as a subreaper in a jail; this is a hypothesis that init tolerates it.
- Hypotheses about the organization of the GUI (React Native, .NET, mini-syscore) are unconfirmed.
- The names of semaphores, event flags and shared memory are within the scope of ATL-88 (strings passed to the observed functions).

## Hypothesis

Services mainly use Unix sockets and shared memory plus a few Sony mechanisms (event flags, Sony semaphores); init checks its PID in few places.

## Method

1. Statically: in the 7.00 modules find the calls that create sockets, `shm_open`, semaphores and event flags with their names (ATL-88 K-pieces with names).
2. On the console (after S14): the list of processes and open descriptors after start.
3. Statically: init's references to `getpid`/`getppid` and its behaviour when the PID is not 1.

## Time box

7 days.

## Result

A service map: process, transport, endpoint names, dependencies; a list of the Sony mechanisms to implement.

## Done when

It is known which mechanisms the kernel must provide to start the first two services.

## If the hypothesis fails

Scope: large. Sony's init requires PID 1 or features that the jail does not provide. Then init runs as PID 1 in a separate instance (a separate VM, or a jail with its own init), and the supervisor controls it from outside. Chapter 08 and the supervision model change.

## Feeds

Chapter 01, chapter 08, M4.1–M4.4.
