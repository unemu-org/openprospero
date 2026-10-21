# 14 — Prospero

## Purpose

The second personality on the same mechanism as Orbis: `sysentvec`, `exec`, dynlib, memory, devices,
tracing. It differs in the syscall table, the module format and the devices. Shared code moves to
`sys/compat/sce` only once the differences are measured.

## Decisions

- **Reference firmware 7.00.** It is the only dump, and the same one that orbdata measures
  (`ps5/firmware/7.00`: 521 `.sprx`, 12 `.self`, 3 `.elf`; the dump does not contain the kernel).
- **Module format: the same family as PS4, a different parser (S12 (`op-5ry.16`),
  `docs/research/s12-format-prospero.md`).** 537 images of 7.00, 12 differences from PS4, each to be
  handled in the format branch in `imgact_sce` and `sce_dynlib.c`. A separate `imgact_prospero` is
  not needed. The most important differences:
  - no `PT_SCE_DYNLIBDATA`: the dynamic tables are in a plain `PT_DYNAMIC` with the standard
    `DT_STRTAB`, `DT_SYMTAB`, `DT_RELA`, `DT_JMPREL`, `DT_HASH`, and they sit in a `PT_LOAD` without
    permissions that starts in the last 16 KiB page of `.bss`. The loader reads it from the file and
    does not map it;
  - module and library tags 0x61000041/43/45/47/49 instead of PS4 numbers, with the same layout of
    values;
  - 5 `PT_LOAD` (X, R, RW, RW, no permissions), `PT_GNU_RELRO` instead of `PT_SCE_RELRO`, `p_align` of TLS 0;
  - procparam 0x60 B, SDK version in the upper half of the u64 at +0x10;
  - unchanged: `e_type`, relocation types, NID hash (the PS4 algorithm accounts for 84.1% of imports),
    moduleparam, rtld in libkernel with 599/596, so the kernel/libkernel split from chapter 04 holds.
  The format is chosen **per image**, not per process: a PS5 dump contains a module in PS4 format
  (`store.prx`). `e_shoff` past the end of the file occurs in only 2 files; the loader does not read
  sections anyway.
- **Syscall table without names.** ATL-88 knows 374 numbers; only on PS5 are 140, 701–723 and 725–728.
  orbatlas decision-20 forbids giving PS5 numbers names and arity without evidence. We establish the
  semantics by tracing on the console (S13 (`op-5ry.17`), S14 (`op-5ry.18`)).
- **Devices:** additional ioctl groups `'H'`, 0xac, 0xae, 0xaf. The AGC graphics (RDNA2) is M7 on the
  same protocol and GPU runtime, with a separate frontend.
- **PS5 GUI** (hypothesis: React Native with a .NET layer) is to be confirmed on 7.00 before M7.

## Elements

| Element | Location |
|---|---|
| `prospero_syscalls.master`, `prospero_sysvec.c` | `sys/compat/prospero` |
| PS5 format loader | `sys/compat/sce/imgact_sce.c` (PS5 branch) |
| PS5 devices | `sys/compat/prospero/dev/*` |
| AGC frontend | `graphics/agc/` |

## What we do not do

- We do not assume that a PS5 number has FreeBSD or PS4 semantics.
- We do not extract shared code "by eye".

## Unknowns

- The meaning of the additional PS5 procparam fields (+0x10 lower half, +0x58): bead from S12.
- What M4.0 tests exec on: no decrypted PS5 game executable (bead from S12).
- Semantics of PS5 syscalls: S13 (`op-5ry.17`).
- PS5 harness: S14 (`op-5ry.18`).
- authinfo: S16 (`op-5ry.20`).

## Sources

- orbatlas `atlas-shared/src/sce.rs`, `atlas-image/src/sce.rs`, decision-20.
- ps4-abi abi-36; unemups4 `crates/loader/src/image.rs`, `linker.rs`.
- `.research/kernel-interfaces-survey.md`.
