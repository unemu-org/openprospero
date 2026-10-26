---
layout: bead.njk
permalink: "beads/op-gf6-26.html"
id: "op-gf6.26"
title: "Shrink the withheld list to kld*, chroot and ktrace once Sony processes run in a jail"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Unassigned"
origin: "human"
updated: "4h ago"
---

Owner decision 2026-10-21: after op-gf6.24, the jail denies most privileged calls with EPERM, as the PS4 console does (docs/research/m1-privileged.md section 7, op-s98.16). Keep withheld (ENOSYS) only for kld* (console returns ENOSYS) and for chroot and ktrace (prison_priv_check allows them in a jail). The other withheld records become live FreeBSD calls that the jail denies; each needs a guest test showing EPERM in the jail. Update the contract, chapter 03 and m1-privileged.md, and close op-s98.16 if the EPERM answers match the console.
