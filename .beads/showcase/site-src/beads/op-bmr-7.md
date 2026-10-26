---
layout: bead.njk
permalink: "beads/op-bmr-7.html"
id: "op-bmr.7"
title: "Port of the GPU runtime from unemups4 to graphics/ (BSD, review of each piece)"
status: "Open"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "5m ago"
---

Changes from docs/research/s11-gpu-runtime.md: (0) build on macOS (11 lines), (1) translation of guest addresses instead of identity (~300 lines, mandatory), (2) narrow memory trait, (4) faithful EOP/EOS labels (remove fence_policy and the rescue paths), (5) rendering without a window, (7) split of ps4-core. Together about 2–3 thousand lines. Work in the owner's unemups4 repo; together with ADR-007/008 (BSD). Blocks M5.
