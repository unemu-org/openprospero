---
layout: bead.njk
permalink: "beads/op-5ry-18.html"
id: "op-5ry.18"
title: "S14: Harness PS5"
status: "Open"
type: "Spike"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

## Question

How do we run test programs on PS5 7.00 and collect their result the same way as on PS4 (`ps4-abi-console-run`), and can early system processes be observed?

## Why it blocks

Prospero reference tests (chapter 12) and black-box tracing of services (chapter 08) need a harness. Today only the PS4 version exists.

## Foundations

F1

## What we already know

- PS4: payload to GoldHEN BinLoader (port 9090), result from the klog (port 3232), logging through syscall 601 (`ps4-abi-console-run`).
- ps4-abi abi-124 (etaHEN harness) is in To Do and has moved to orbatlas.
- In `~/src` there are PS5 tools: Y2JB (running code in userspace through the YouTube app), `ps5-webkit-autoloader`, `PS5-SELF-Decrypter` (payload with kernel access).
- Early processes may finish before the tools attach, so the startup trace will be incomplete.

## Hypothesis

A payload loader available on 7.00 and the klog port give the same model as on PS4: one C file, result in text, commit and firmware markers.

## Method

1. Establish the payload launch chain on the 7.00 console we own.
2. Port `abi-core/runtime/ps4abi.c` to PS5 (symbol resolution and logging).
3. Run the `dlsym` experiment and compare the result with PS4.

## Time box

5 days.

## Result

`ps5-abi-console-run`, or an extension of the harness with a PS5 platform; one passing experiment.

## Done when

The same C file gives a result on PS4 and PS5 with one command.

## If the hypothesis fails

Scope: small. On 7.00 payloads cannot be run repeatably. Then the PS5 reference tests are only static (F2), and S13 and S15 rely on static measurements.

## Feeds

Chapter 08, chapter 12, S13, M4.
