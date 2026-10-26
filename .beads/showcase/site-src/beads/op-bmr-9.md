---
layout: bead.njk
permalink: "beads/op-bmr-9.html"
id: "op-bmr.9"
title: "Report to QEMU the vhost-user bugs from macOS (fcntl fd, SHMEM_MAP, del_eventfd, reconnect)"
status: "Open"
type: "Chore"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

From opgpu-vhost-robust: (a) blocking fcntl on received fds other than sockets on macOS, (b) NULL vdev in SHMEM_MAP before start, (c) assertion memory_region_del_eventfd after a failed vhost stop, (d) no reconnect in vhost-user-base (startup patch: tools/qemu/patches/vhost-user-base-reconnect.patch, outside ADR-011). Plus: why QEMU on macOS does not see the vhost-user socket close. Requires the owner as author.
