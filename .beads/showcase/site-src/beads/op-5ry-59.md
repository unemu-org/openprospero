---
layout: bead.njk
permalink: "beads/op-5ry-59.html"
id: "op-5ry.59"
title: "S23: startup chain SceSysCore → SceShellCore on PS4 11.00 under the supervisor"
status: "Closed"
type: "Spike"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question
What do SceSysCore and SceShellCore 11.00 (from the dump) need from the kernel and the file tree to start under opsupervisor in a jail and expose IPMI endpoints for the title (SceLncService etc.)? In what order, which devices (mbus, sbl_srv, authmgr, geom.ctl, kratos_sbram), syscalls (budgets 568/569/571/609, authinfo 587/607/610, spawn), files (/user/data, /system_data), flags and semaphores (SceBootStatusFlags)?

## Why it blocks
Owner decision 2026-10-20: the title gets its services from the original processes (chapter 08). Without this the host app will not pass the creation of the SceLncService client (op-s98.17, §18).

## Foundations
docs/research/s22-ipmi.md §6, chapter 08, S15 (op-5ry.19, PS5), the 11.00 dump outside the repo.

## Hypothesis
SysCore can be run as an ordinary process under the supervisor (not PID 1), and ShellCore after it; the set of required mechanisms is finite and mostly consists of things the title also needs.

## Method
Statically: the startup path of SysCore and ShellCore (main, init, spawn, the first IPMI servers), the list of syscalls, devices and files on that path with error tolerance; which subsystems can be skipped (audiod, compositor, vdec/venc proxy). Optionally on the console: list of processes and open descriptors.

## Time box
5 days.

## Result
docs/research/s23-syscore-boot.md: the order, kernel and file tree mechanisms, what can be skipped, the plan of steps.

## Done when
There is a list of steps to start SysCore→ShellCore up to the exposure of SceLncService.

## If the hypothesis fails
Init/SysCore requires PID 1 or features unavailable in the jail: plan B from the risk row 'Sony init without PID 1' (chapter 15).

## Feeds
Chapter 08, M3/M4, op-s98.17.
