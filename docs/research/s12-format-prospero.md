S12: PS5 7.00 format — 537 modules; differences vs PS4: 12; separate loader needed: no; blockers for M4.0: no decrypted PS5 game executable available locally (store `eboot.bin` is an encrypted SELF), the Prospero syscall table, the meaning of the extra procparam fields

# S12: PS5 7.00 module format

Spike `op-5ry.16`. Data: 2026-10-18. Mac, no console. Branch `spike/s12` from `4bbcec4`.

Labels:

- **MEASURED**: counted by a script on the dump files, standard Python library only
  (`tools/s12/survey.py`, `tools/s12/nids.py`, only on branch `spike/s12`).
- **READ**: read in orbatlas (`atlas-shared/src/sce.rs`), unemups4 or in the strings of the
  libraries.
- **ASSUMED**: a conclusion that has not been checked.

Input:

- PS5 7.00 dump, `~/ps4-abi-store/ps5/firmware/7.00`, directories `system` and `system_ex`:
  537 ELF images = 521 `.sprx` + 1 `.prx` (modules `0xFE18`) and 12 `.self` + 3 `.elf` (executables
  `0xFE10`). All are decrypted;
- for comparison, 413 `.sprx` from PS4 11.00 (`system/common/lib`).

No Sony bytes and no code: I give only numbers, types, tag numbers and field layouts.

## Summary

**The hypothesis is confirmed.**

- **The PS5 dynamic tables are in a regular `PT_DYNAMIC`.** They point to standard ELF tables
  (`DT_STRTAB`, `DT_SYMTAB`, `DT_RELA`, `DT_JMPREL`, `DT_HASH`), which lie in a separate `PT_LOAD`
  with no permissions (MEASURED: 536 of 537 images).
- **The NID hash is the same as on PS4.** The PS4 algorithm (SHA-1 with the Sony suffix, 8 bytes, Sony
  base64) names **84.1 %** of unique PS5 import NIDs (5 511 of 6 552) with the names from the unemups4
  `data/ps5_names.txt`. On PS4 11.00 the same list gives 88.7 % (MEASURED). A different hash would give
  about 0 %.
- The other differences (12, point 5) are tag numbers, header type numbers and the procparam layout.
  One parser with a "PS5 format" branch in `sce_dynlib.c` handles them. **A separate
  `imgact_prospero` is not needed.**
- The format choice must be per image, not per process: in the PS5 dump there is a module in PS4 format
  (`store.prx` has `PT_SCE_DYNLIBDATA`, MEASURED).
- The PS5 libkernel has the same kernel/userspace split as PS4: `_orbis_rtld_entry`, stubs 599 and 596,
  the strings "processing copy relocations" (READ, strings). The model from chapter 04 (the kernel maps
  and relocates, libkernel initializes) carries over unchanged.

## 1. ELF header (MEASURED)

| | PS5 7.00 | PS4 11.00 |
|---|---|---|
| `e_type` | 522 × `0xFE18`, 15 × `0xFE10` | 413 × `0xFE18` (executables are encrypted) |
| `EI_OSABI` | 9 (FreeBSD) | 9 |
| `EI_ABIVERSION` | 3 (434), 2 (81), 1 (21), 0 (1) | 0 (413) |
| `e_machine` | 62 (x86-64) | 62 |
| `e_shoff` | 0 in 535; past the end of the file in 2 (`store.prx`, `ScePlayReady2.self`, which has 40 section headers outside the file) | 0 |

The unemups4 claim (TASK-233) that `e_shoff` points past the end of the file applies to 2 of 537 files.
The loader does not read sections anyway (S04), so this does not matter.

## 2. Program headers (MEASURED)

The PS5 layout is one for all 536 images: 521 modules and 15 executables. They differ only in
`MODULEPARAM` and `PROCPARAM`.

| # | Type | Flags | Notes |
|---|---|---|---|
| 1 | `PT_LOAD` | X (1) | text **execute-only** |
| 2 | `PT_LOAD` | R (4) | read-only data |
| 3 | `PT_GNU_EH_FRAME` | R | |
| 4 | `PT_LOAD` | RW (6) | data, RELRO |
| 5 | `PT_GNU_RELRO` | R | instead of `PT_SCE_RELRO` from PS4; alignment 1 |
| 6 | `PT_TLS` | R | always; initial data in 5 images; `p_align` 0 in 525 |
| 7 | `PT_SCE_MODULEPARAM` (0x61000002) or `PT_SCE_PROCPARAM` (0x61000001) | R | |
| 8 | `PT_LOAD` | RW | data, `.bss` |
| 9 | `PT_LOAD` | **none (0)** | dynamic tables, symbols, strings, relocations |
| 10 | `PT_NOTE` | 0 | GNU build-id (type 3, 20 B) inside segment 9 |
| 11 | `PT_DYNAMIC` | RW | inside segment 9 |
| 12 | `PT_SCE_COMMENT` (0x6fffff00) | 0 | in the file only |
| 13 | `PT_SCE_LIBVERSION` (0x6fffff01) | 0 | in the file only |
| 14 | `PT_NOTE` | 0 | in the file only, empty |

PS4 11.00 has a different layout, also one for all 413 modules (MEASURED):

- `LOAD` RX (some with extra high flag bits, e.g. 0x08000000);
- `PT_SCE_RELRO`, `LOAD` RW, `MODULEPARAM`;
- `DYNAMIC` and `PT_SCE_DYNLIBDATA` in the file only;
- `TLS`, `EH_FRAME`, `LIBVERSION`.

Packing (MEASURED):

- Every `PT_LOAD` with permissions has `p_vaddr` aligned to 16 KiB.
- `p_vaddr − p_offset ≡ 0 (mod 16 KiB)` for all 2682 `PT_LOAD` segments.
- **Segment 9 (no permissions) starts in the last 16 KiB page of the previous RW `PT_LOAD`.**
  The gap from the end of its `p_memsz` is 0 in 232 images and less than 16 B in 304. Its `p_offset` is
  not aligned. This is the "tight packing" from unemups4.
- Conclusion: segment 9 cannot be mapped with its own permissions, because it shares a page with `.bss`.
  The loader reads tables from it (from the file) and does **not map** it. The last page of `.bss` stays RW.
  Whether the PS5 libkernel reads these tables from memory is unknown (ASSUMED: no, as on PS4, where
  `PT_SCE_DYNLIBDATA` is not mapped either).

## 3. Dynamic tags (MEASURED; meanings READ from orbatlas)

PS5 uses 53 different tags, PS4 uses 35. On PS5 the standard ELF tags replace the Sony tags for the tables:

| Role | PS4 | PS5 |
|---|---|---|
| strings | `DT_SCE_STRTAB`/`STRSZ` (0x61000035/37), offset in `DYNLIBDATA` | `DT_STRTAB`/`DT_STRSZ` (5/10), VA in segment 9 |
| symbols | `DT_SCE_SYMTAB`/`SYMENT` (0x61000039/3B) | `DT_SYMTAB`/`DT_SYMENT` (6/11); size still in `DT_SCE_SYMTABSZ` (0x6100003F) |
| hash | `DT_SCE_HASH` (0x61000025) | `DT_HASH` (4, SysV); `DT_SCE_HASHSZ` (0x6100003D) stays |
| relocations | `DT_SCE_RELA`/`RELASZ`/`RELAENT` (0x6100002F/31/33) | `DT_RELA`/`RELASZ`/`RELAENT` (7/8/9) + `DT_RELACOUNT` (0x6ffffff9) |
| PLT | `DT_SCE_JMPREL`/`PLTRELSZ`/`PLTREL`/`PLTGOT` (0x61000029/2D/2B/27) | `DT_JMPREL`/`DT_PLTRELSZ`/`DT_PLTREL`/`DT_PLTGOT` (23/2/20/3) |
| file name | `DT_SCE_ORIGINAL_FILENAME` (0x61000009) | 0x61000041 (offset in `DT_STRTAB`; build path) |
| own module | `DT_SCE_MODULE_INFO` (0x6100000D) | 0x61000043 |
| needed module | `DT_SCE_NEEDED_MODULE` (0x6100000F) | 0x61000045 |
| exported library | `DT_SCE_EXPORT_LIB` (0x61000013) | 0x61000047 |
| imported library | `DT_SCE_IMPORT_LIB` (0x61000015) | 0x61000049 |
| library attributes | 0x61000017 / 0x61000019 | same numbers |

Other tags:

- **Common to both:** `DT_NEEDED`, `DT_SONAME` (235 on PS5), `DT_INIT`, `DT_FINI`,
  `DT_INIT_ARRAY` and `DT_FINI_ARRAY` with their sizes, `DT_PREINIT_ARRAY`/`SZ`.
- **On PS4 only, in all images:** `DT_DEBUG` (0x15) and `DT_FLAGS` (0x1e). On PS5 they are in 16
  and 1 images.

**The values of tags 0x61000043–49 have the PS4 layout** (MEASURED on `libSceLibcInternal`):

- id in bits 63:48, version in 47:32, name offset in `DT_STRTAB` in 31:0;
- `#lib#mod` ids in symbol names are resolved through them.

There are no unknown tags. Every tag from the 537 images has a meaning in the table or in the ELF spec.

One PS5 image has the PS4 format: `system/common/lib/store.prx` (`PT_SCE_DYNLIBDATA`, tags 0x61000007–3F, `PT_SCE_RELRO`).

## 4. Relocations, TLS, procparam, moduleparam (MEASURED)

- **Relocation types:** the same set on both platforms: `R_X86_64_RELATIVE` (8), `JUMP_SLOT` (7),
  `64` (1), `GLOB_DAT` (6), `DTPMOD64` (16). PS5: 766 925 / 31 191 / 9 128 / 1 974 / 16; PS4:
  799 617 / 20 515 / 64 603 / 122 / 15. There is no `COPY`, `TPOFF64` or `DTPOFF64` in any system library.
- **TLS:** `PT_TLS` in every image, initial data in 5. `p_align` 0 must be treated as 1.
- **moduleparam:** 0x20 B, the same magic as on PS4, in 522 modules. On PS4 also 0x18 B in 4
  modules.
- **procparam (15 system executables):**
  - **0x60 B** (PS4: 0x50 according to orbsdk `crt1.c`, READ);
  - common with PS4: size at +0x00, magic `ORBI` at +0x08, u32 at +0x0c (PS4 `entry_count`);
    on PS5 it holds 5;
  - on PS4 +0x10 is a u64 `sdk_version` (e.g. 0x01000051). On PS5 the lower half is 0x10590001
    (13 files) or 0x09590001 (2), and **the upper half (+0x14) is the SDK version**: 0x07000044
    in 13 files (7.00, matching the firmware) and 0x05000004 in `ScePlayReady*`;
  - pointers are still zeros in the file (they are filled by `RELATIVE` relocations, ASSUMED);
  - qword 1 at +0x58 in 13 files.

  The meanings of the lower half of +0x10 and of the field at +0x58 are ASSUMED; a decrypted
  game executable is needed.
- **Executable from the store:** the only local `eboot.bin` (`callers/ppsa-01341`) is an
  encrypted SELF (MEASURED: SELF magic, not ELF). The PS4 eboot in `ps4/callers` is the same.
  I therefore decoded the procparam from the system executables.

## 5. Differences from PS4 and what the loader does with them

PS4 facts from chapter 04 and S04. "Branch" means the PS5 format branch in the same `imgact_sce`
and `sce_dynlib.c`.

| # | Difference | PS4 | PS5 | Is a branch enough? |
|---|---|---|---|---|
| 1 | Where the dynamic tables come from | `PT_SCE_DYNLIBDATA`, file only; tags are offsets | `PT_DYNAMIC` with VA in a `PT_LOAD` without permissions | yes: a different function "address → file offset" |
| 2 | Module and library tag numbers | 0x61000009/0D/0F/13/15 | 0x61000041/43/45/47/49 | yes: a table of numbers |
| 3 | Strings, symbols, relocations, PLT | `DT_SCE_*` tags | standard `DT_*` | yes: a table of numbers |
| 4 | Symbol hash | `DT_SCE_HASH` | `DT_HASH` (SysV) | yes; the S04 loader searches linearly anyway |
| 5 | Segments | 2 `PT_LOAD` (RX, RW) | 5 `PT_LOAD`: X, R, RW, RW, no permissions | yes: a loop over `PT_LOAD`; a segment without permissions is skipped |
| 6 | Execute-only text | RX | X | yes: `PROT_EXEC` on amd64 still allows reads (ASSUMED: nothing in Sony depends on the lack of read) |
| 7 | RELRO | `PT_SCE_RELRO` (0x61000010) | `PT_GNU_RELRO` | yes: a different type number |
| 8 | Tight packing | aligned segments | segment 9 in the last page of `.bss` | yes: segment 9 is not mapped |
| 9 | procparam | 0x50 B, u64 SDK at +0x10 (orbsdk) | 0x60 B, SDK in the upper half of the u64 at +0x10 (+0x14) | yes: 598 returns the address; `sceKernelGetCompiledSdkVersion` reads the field in userspace (ASSUMED for PS5) |
| 10 | `p_align` of TLS 0 | 1 | 0 (525) | yes: 0 as 1 |
| 11 | `EI_ABIVERSION` | 0 | 0–3 | yes: do not check it |
| 12 | Module in PS4 format in the PS5 dump | — | `store.prx` | yes: format chosen per image (`PT_SCE_DYNLIBDATA` present → PS4) |

No differences (MEASURED): `e_type`, OSABI, `e_machine`, NID hash, symbol names `NID#lib#mod`,
the layout of module and library tag values, relocation types, moduleparam, `p_vaddr ≡ p_offset (mod
16 KiB)`, `PT_LOAD` alignment of 16 KiB, rtld in libkernel with 599/596.

**Hypothesis result: a separate `imgact_prospero` is not needed.** Identification (`e_type`,
`PT_SCE_PROCPARAM`) is common. All differences are a parser of one image. Chapter 14 can
stay with "Prospero branch in `imgact_sce`". The Prospero personality (syscall table, sysvec)
is separate, but that is not the loader.

## 6. Blockers for M4.0

1. **No decrypted PS5 game executable.** Only the system `.self`/`.elf` files. A decision is needed on
   what M4.0 tests exec with:
   - the system executable from the dump;
   - a file built with our own PS5 toolchain, if an equivalent of orbsdk is made.
2. **Prospero syscall table.** The PS5 libkernel has 340 stubs, numbers up to 725 (MEASURED,
   stub pattern as on PS4). Classification in the style of S06 is a separate spike.
3. **procparam:** the meaning of the lower half of the +0x10 field, the +0x58 field and the (relocated) pointers.
   A decrypted eboot or a measurement on a PS5 console is needed.

## 7. Experiments

None. Everything in this spike corresponds to the dump. The questions from point 6 require a PS5, and
the experiment tools (ps4-abi-console-run) support only PS4 today.

## Steps on the Legion

None.

## Time

About 2 hours against a limit of 4 days.
