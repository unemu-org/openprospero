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
| `prospero_sysent.c`, `prospero_sysvec.c` (built into `orbis.ko`) | `sys/compat/prospero` |
| PS5 format loader | `sys/compat/sce/sce_format.h`, `sce_image.c`, `imgact_sce.c`, `sce_dynlib.c` (per-image branch) |
| PS5 devices | `sys/compat/prospero/dev/*` |
| AGC frontend | `graphics/agc/` |

## Implementation status (amendment 2026-12-04, op-3p0.1)

**Loader.** The shared SCE activator picks the process personality from the main image's validated
format; the format is chosen again for every loaded image, so `PT_SCE_DYNLIBDATA` selects Orbis tables
even inside a Prospero process. There is no second activator. Prospero metadata is read from the
permissionless LOAD into a bounded kernel copy. Standard table VAs are translated relative to that
LOAD; module and library names stay offsets into the string table. The metadata LOAD is never mapped,
filled, published as a module-info segment or protected, so its shared `.bss` page keeps the preceding
RW mapping. `PT_GNU_RELRO` is an overlay inside an existing writable LOAD, protected after all LOAD
protections. TLS alignment 0 counts as 1. The upper word of ProcParam +0x10 is snapshotted for the
0x60-byte layout; reading it as the compiled SDK still waits for console evidence (orbatlas
decision-23).

**Personality skeleton.** Native amd64 only, in `sys/compat/prospero/`, built into the existing
`orbis.ko`: both vectors share the activator and the SCE state owner, and unload is refused while
either is in use. Prospero on arm64 and XI-selected PS5 exec are refused before the old VM is
replaced. Stack, exec register/FPU setup and signals provisionally reuse the Orbis hooks; that is an
implementation choice, not a PS5 ABI fact. The table admits only 4 and 20, each with PS4/PS5 stub and
argument evidence (orbdata `9ba1c240`) beside the entry; their argument and result interpretation is an
explicit compatibility assumption. Every other number is unnamed and returns ENOSYS, logged once per
number per process image with process, number and caller RIP (numbers beyond the 1024-slot table share
one suppression slot). FreeBSD indirect dispatch through 0 and 198 is disabled. 599 and 596 stay
unknown although they match PS4 numbers.

**Evidence.** The host harness compiles the production format and dynamic-table code. On the local
input all 413 PS4 common SPRXs match the pre-change parser exactly (table digest, mapped PHDRs, SDK
snapshot, result). Of 537 PS5 paths 536 parse: 535 PS5-format images and the PS4-format `store.prx`;
the 60-byte `libkernel_sys.sprx` is refused and the census (`tests/experiments/prospero-loader/`)
exits nonzero for it. ASan/UBSan finds nothing in the 949 valid images. In the VM, the decrypted
exec-type `system/common/lib/citroncore.elf` (`0xfe10`, entry 0x70) runs under the Prospero
personality with 59 staged modules, reaches libkernel startup and stops at its first syscall, 599
(`prospero: ... unknown syscall 599`), as S12 predicted. It then dies with SIGBUS because the call
fails. The next step is S13 (`op-5ry.17`): record 599's registers, buffers and result on the owner's
7.00 console, compare with the Orbis contract, and only then admit the number.

## What we do not do

- We do not assume that a PS5 number has FreeBSD or PS4 semantics.
- We do not extract shared code "by eye".

## Unknowns

- The meaning of the additional PS5 procparam fields (+0x10 lower half, +0x58): bead from S12.
- What M4.0 tests exec on: no decrypted PS5 game executable; the decrypted system executable
  `citroncore.elf` serves for personality bring-up (owner decision 2026-12-04, `op-5ry.49`).
- Semantics of PS5 syscalls: S13 (`op-5ry.17`).
- PS5 harness: S14 (`op-5ry.18`).
- authinfo: S16 (`op-5ry.20`).

## Sources

- orbatlas `atlas-shared/src/sce.rs`, `atlas-image/src/sce.rs`, decision-20.
- ps4-abi abi-36; unemups4 `crates/loader/src/image.rs`, `linker.rs`.
- `.research/kernel-interfaces-survey.md`.
