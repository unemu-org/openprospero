---
layout: bead.njk
permalink: "beads/op-5ry-12.html"
id: "op-5ry.12"
title: "S08: Build stable/15 from Linux and boot in TCG"
status: "Closed"
type: "Spike"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Question

Does the `OPENPROSPERO` kernel from `stable/15` build from Linux through `tools/build/make.py`, does the same QCOW2 image boot in QEMU TCG on a Mac (M5 Pro) and in KVM on the Legion with `-cpu EPYC-Rome`, and which CPU features does TCG report as unsupported?

## Why it blocks

This is all of M0. If the build from Linux does not work, a FreeBSD build VM is needed (an extra moving part).

## Foundations

Part of F3

## What we know

- Modern FreeBSD supports cross-building from Linux and macOS through `tools/build/make.py`.
- PS4 is Jaguar (SSE4a, AVX, BMI1, F16C), PS5 is Zen 2; Zen 2 is a superset of both.

## Hypothesis

The build works from Linux; TCG will report the lack of some EPYC-Rome features that are not needed for boot.

## Method

1. Cross-build `buildworld` and `buildkernel` on the Legion; the image via `makefs` and `mkimg`.
2. Boot in KVM on the Legion and in TCG on the Mac with the same image and serial console.
3. Record the QEMU warnings about CPU features and the boot time in TCG.
4. Trigger a panic (`sysctl debug.kdb.panic=1`) and check the backtrace on the serial console.

## Time box

3 days.

## Result

Build script, image, list of CPU features unavailable in TCG, boot time.

## Done when

The same image boots to a shell in both environments, and a panic gives a backtrace.

## If the hypothesis fails

Scope: small. Cross-build from Linux does not work. Then the build runs in a FreeBSD VM on the Legion (one more moving part in the environment, not in the system).

## Feeds

Chapter 02, chapter 13, M0.
