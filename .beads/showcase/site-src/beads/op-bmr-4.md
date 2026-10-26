---
layout: bead.njk
permalink: "beads/op-bmr-4.html"
id: "op-bmr.4"
title: "Pin CPU model and QEMU machine version"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "1h ago"
---

Establish the exact QEMU string -cpu <model>,<disabled features> and -machine pc-q35-X.Y for the Mac VM so that the guest CPUID matches the BC-250's Zen 2 CPU as closely as TCG allows (owner decision 2026-10-21: BC-250 replaces Legion as the real test machine). Set it as the default in tools/qemu/run.sh and record it in chapter 13. Input: the BC-250 CPUID from S08b (op-5ry.23).
