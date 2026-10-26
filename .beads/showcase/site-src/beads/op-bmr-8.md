---
layout: bead.njk
permalink: "beads/op-bmr-8.html"
id: "op-bmr.8"
title: "Send the vhost-user kick patch to upstream QEMU"
status: "Open"
type: "Chore"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "5m ago"
---

Own build of QEMU with --enable-vhost-user (Homebrew disables vhost-user outside Linux) and the patch tools/qemu/patches/vhost-user-kick-pipe.patch. Upstream: write to the write end of the notifier instead of ignoring EBADF (hw/virtio/vhost-user.c, vhost_user_set_vring_kick). Build recipe in tools/qemu/ or a Homebrew tap. ADR-011.
