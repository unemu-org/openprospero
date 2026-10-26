---
layout: bead.njk
permalink: "beads/op-5ry-56.html"
id: "op-5ry.56"
title: "PS4 experiment: file offset in mmap, mincore at 16 KiB, effect of mprotect on part of a page"
status: "Open"
type: "Task"
priority: "Medium"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "5m ago"
---

Owner notes 2026-10-19, for the next session on the console (tests/experiments, do not send without the owner). (a) mmap of a file without MAP_FIXED, with offset 0x1000 (aligned to 4K, not to 16K): EINVAL; rounding down, or shifting the address by pos & 0x3fff (our sce_vm.c shifts it, as FreeBSD does at 16 KiB). (b) mincore: how many bytes of the vector for len (len/16K or len/4K) and how subpages are combined (OR, AND, first). (c) mprotect(+0x1000, 0x1000, PROT_READ) on an RW page, then a write at +0x0 and +0x3000: does the whole 16 KiB page get the new protection; record si_addr from the signal (SIGSEGV handler; the experiment ends after the first write, or with siglongjmp). Remember: the GoldHEN host is a system process; preferably run it via application op-5ry.55.
