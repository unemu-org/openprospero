---
layout: bead.njk
permalink: "beads/op-bmr-3.html"
id: "op-bmr.3"
title: "Upstream mktables patch (sed \\> on macOS) to FreeBSD"
status: "Open"
type: "Chore"
priority: "Low"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

lib/libsysdecode/mktables uses \> in sed -E; the macOS libc regex ignores it and buildworld fails. Patch: tools/build/patches/macos-libsysdecode-mktables.patch (output byte-identical to GNU sed). The same code is in main. Once accepted upstream, we remove the patch (chapter 13).
