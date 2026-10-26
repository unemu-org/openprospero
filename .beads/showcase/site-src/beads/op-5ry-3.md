---
layout: bead.njk
permalink: "beads/op-5ry-3.html"
id: "op-5ry.3"
title: "F3: kernel lab"
status: "Closed"
type: "Task"
priority: "High"
assignee: "Mikołaj Mikołajczyk"
origin: "human"
updated: "4h ago"
---

## Goal

The smallest OPENPROSPERO kernel on which spike prototypes can be built: it boots in TCG and KVM from the same image, recognises Sony ELF, has a skeleton of the Orbis personality with a few syscalls, reports every unhandled syscall, and shows all calls in DTrace. It is the seed of M1, not throwaway code.

## Components

| Part | Source | Scope in F3 |
|---|---|---|
| Build and image | [S08](S08-build-i-boot.md) | Cross-build from Linux, QCOW2, boot in TCG and KVM, serial console |
| Personality skeleton | chapter 03 | `orbis_sysvec.c`, brand by `e_type` 0xFE10 and `PT_SCE_PROCPARAM`, `sv_pagesize` |
| Startup syscalls | chapter 06 | 601 (`mdbg_service`, log), `exit`, `mmap`, `munmap`, `mprotect` (for `exp-loader`) |
| Missing report | chapter 10 | Each unknown number: `ENOSYS` + a line in the log |
| Tracing | [S17](S17-dtrace.md) | `systrace_orbis` |
| Test | F1 | The "hello" experiment |

## How the spikes use it

- **S04 (dynlib):** adds an `imgact` with the libkernel mapping and a relocation prototype.
- **S07 (16 KiB):** changes `sv_pagesize` and the `mmap` adapters.
- **S05, S18:** run libkernel (after S04) and collect `ENOSYS` and `ENOENT` from DTrace.

## Done when

The same image boots in TCG on the Mac and in KVM on the Legion; the "hello" experiment from F1 prints text identical to the console; `dtrace -n 'systrace_orbis:::entry'` shows its calls; CI builds the image and runs this test after every commit.

## Scope

The OpenProspero repository: `kernel/sys/compat/orbis`, `tools/build`, `tools/qemu`.
