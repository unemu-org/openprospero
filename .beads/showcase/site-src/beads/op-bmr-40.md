---
layout: bead.njk
permalink: "beads/op-bmr-40.html"
id: "op-bmr.40"
title: "Pin the sources and check build reproducibility (gate M0)"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

tools/build/build.sh takes any checkout of FreeBSD stable/15 (FREEBSD_SRC), and the QEMU built by tools/qemu/build-qemu-macos.sh also has no pinned version in the repo. To do: store the FreeBSD commit and the QEMU version/commit (and the patches) in the repo; build.sh and build-qemu-macos.sh must check compatibility and refuse a different commit without an explicit override; two kernel builds from a clean obj give the same file (sha256 comparison), or the difference is described (timestamps, paths) and removed via SOURCE_DATE_EPOCH / WITH_REPRODUCIBLE_BUILD; a single command (e.g. tools/check.sh) runs the build, mkimage, smoke.py and tests/orbis/run.py and prints the result. Result to chapter 13. Note: obj/image is shared; do not run it in parallel with another VM test.
