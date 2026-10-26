---
layout: bead.njk
permalink: "beads/op-5ry-52.html"
id: "op-5ry.52"
title: "Legion: opgpu reconnect after reset and PING delays on KVM"
status: "Closed"
type: "Task"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "just now"
---

1) run_robust.py --scenarios harden --recover with QEMU_EXTRA=vhost-user-base-reconnect on Linux (on macOS QEMU 11.1.2 aborts: ring restore failed: -22). 2) run_ping.py on KVM. docs/research/harden-opgpu.md.
