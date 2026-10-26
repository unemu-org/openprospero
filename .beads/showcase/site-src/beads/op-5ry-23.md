---
layout: bead.njk
permalink: "beads/op-5ry-23.html"
id: "op-5ry.23"
title: "S08b: Build and boot OpenProspero bare-metal on the BC-250 board"
status: "Open"
type: "Spike"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "1h ago"
---

## Question

Does OpenProspero (FreeBSD stable/15 kernel with the Orbis personality) build into an image that boots bare-metal on the AMD BC-250 board, and can the gate's Orbis checks (tests/orbis/run.py) run against that board instead of QEMU?

Owner decision 2026-10-21: integration tests and CI run on BC-250 bare-metal, not in KVM on Legion. The Mac VM (QEMU TCG) stays for the daily gate.

## Why this blocks

It blocks the CI runner (`op-bmr.2`) and the choice of the QEMU CPU model that matches the real hardware (`op-bmr.4`). It also brings the bare-metal constraint of ADR-003 (planned for M8) forward for the test machine.

## Foundations

S08 (closed): scripts `tools/build/`, `tools/qemu/`, steps in `docs/research/s08-build-boot-tcg.md`. ADR-003 (QEMU for development, bare metal as a constraint). Chapter 13 (environments).

## What we already know

- On the Mac: build ~20 min (incremental ~1 min), gate ~5 min in TCG.
- BC-250: AMD APU board with Zen 2 CPU cores and an RDNA 2 GPU (to be confirmed on the board: exact CPU model, CPUID, devices, firmware/UEFI, serial console, network and storage).
- The TCG CPU model today is EPYC-Rome (Zen 2), so the CPU family matches.

## Hypothesis

FreeBSD stable/15 boots on the BC-250 with a serial console and network; the same image (or a bare-metal variant of it) runs the Orbis checks; the result channel used in the VM (COM2) has a bare-metal equivalent (second serial port or network).

## Method

With the owner (hardware access): record the board's CPUID and device list (e.g. from a FreeBSD live USB: dmesg, pciconf -lv, cpuid); boot our image from USB or PXE; find the console and result-channel transport; run the smoke and Orbis checks; note every driver gap.

## Done when

A note in docs/research with the board facts, the boot procedure and the gap list; chapter 13 and ADR-003 updated (amendment); follow-up beads for gaps.

---

### Comments

> **Mikołaj Mikołajczyk** · 12m ago
>
> CI will be on github. BC-250 is our final target for manual testing.
