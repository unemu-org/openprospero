---
layout: bead.njk
permalink: "beads/op-bmr.html"
id: "op-bmr"
title: "M0: reproducible environment"
status: "Closed"
type: "Epic"
priority: "High"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Definition of Done (variant 2, owner decision 2026-10-18; KVM on the Legion and CI moved to op-49p):
The kernel OPENPROSPERO boots in TCG on a Mac from an image built by tools/build; the build is reproducible (pinned commits of FreeBSD stable/15 and QEMU in the repo; two builds from a clean state give the same kernel, or the difference is explained in chapter 13); a panic gives a backtrace (S08, measured); one command runs the build, the image, the smoke test and tests/orbis; ADR-000–011 are in docs/adr.
