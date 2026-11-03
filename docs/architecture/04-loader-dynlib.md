# 04 — Loader and dynlib

## Goal

The kernel loads the Sony executable, libkernel and `.sprx` modules exactly as libkernel expects:
through the `dynlib_*` family of syscalls. Symbol resolution by NID, relocations, TLS and the
initialization order are in the kernel, as they are at Sony. There is no separate dynamic linker in
userspace.

## Decisions

- **Dynlib in the kernel (ADR-004, confirmed in S04 (`op-5ry.8`)).** libkernel 11.00 has no relocation
  code, symbol lookup or lazy binding, although it carries relocations itself (195 RELATIVE,
  10 R_64, 58 JUMP_SLOT). Its first syscall is 599 (`dynlib_process_needed_and_relocate`).
  So the kernel relocates, including libkernel itself. A helper in userspace would only repeat what the
  Sony kernel does. A prototype of this role works in the VM and is about 1 220 lines of C; we estimate
  the full contract at 2.8–3.2 thousand lines.
- **Contract measured on 11.00:**

  | Syscall | Number | Notes |
  |---|---|---|
  | `dynlib_dlsym` | 591 | Takes the **name** unchanged; libkernel also passes the NID text (`BaOKcng8g88`) and `module_start`; handle 0 is the executable |
  | `dynlib_get_list` | 592 | Module order; libkernel builds its own list and init order from it |
  | `dynlib_load_prx` | 594 | Returns a module that is already relocated |
  | `dynlib_unload_prx` | 595 | |
  | `dynlib_do_copy_relocations` | 596 | Once, after 599 |
  | `dynlib_process_needed_and_relocate` | 599 | First syscall of libkernel; loads dependencies and relocates |
  | `dynlib_get_info_ex` | 608 | Structure 0x1a8 B: name, handle, TLS fields, `init_proc` (0x128), `fini_proc` (0x130), segments, `ref_count` (0x1a4) |
  | `dynlib_get_proc_param` | 598 | Called by `sceKernelGetProcParam` |
  | `dynlib_get_obj_member` | 649 | Indexes: 1 = init, 2 = fini, 8 = module parameters |
  | `dynlib_get_info_for_libdbg` | 656 | No consumer in libkernel |
  | `dynlib_get_list2` | 659 | |
  | `dynlib_get_info2` | 660 | No consumer in libkernel |
  | `dynlib_get_list_for_libdbg` | 672 | No consumer in libkernel |

  The numbers come from measurements of libkernel exports (ps4-abi `measured/libkernel.json`) or, for 596
  and 599, from reading libkernel 11.00 (S04); the syscall names are a convention, not a fact. Console
  experiments confirm the reading (`op-5ry.29`).
- **Division of work kernel / libkernel (S04):**
  - the kernel maps, binds symbols by NID and relocates (599, 594, 596), and gives the addresses of `init`/`fini`
    in 608 and 649;
  - libkernel calls `init(args, argp, module_start)` for each module except the executable, in the order from 592,
    and `fini` on unload and, in reverse order, on exit;
  - `module_start` calls the module's own `_init` through the third argument; that is why orbsdk (whose crt
    ignores this argument) saw that "`module_start` is never called";
  - the executable's `DT_INIT` is not called by the loader: the executable initializes itself with its own crt.
- **Image alignment (S07):** all 413 modules from `/system/common/lib` (11.00) have `p_align` 0x4000 and
  segments aligned to 16 KiB, which never share a 16 KiB page. The loader maps images in 16 KiB pages, and an
  image with an unaligned segment must not start, just as on the console (orbsdk doc-9, error 0x80aa001a;
  to do in M2).
- **Image contract (hardening `op-s98.7`).** A Sony image is hostile input. The loader rejects it with
  `ENOEXEC` and logs the reason when:
  - any program header points at bytes outside the file;
  - `PT_LOAD` or `PT_SCE_RELRO` does not start on a 16 KiB page in memory and in the file, overlaps
    another segment, or has `p_filesz > p_memsz`;
  - TLS, process or module parameters, or dynamic tables lie outside the image;
  - the number of symbols or relocations exceeds four times the largest 11.00 module.
  Relocations write only to writable segments and to RELRO, never to code. 594 loads only regular
  files from filesystems without `noexec` and checks this before opening the file. Names in
  `DT_NEEDED` must not contain a path. A failed 594 rolls back everything it loaded. The last 595
  rolls back the handle for good, and the mapping stays until M2.
- **Module format (S04):** `PT_DYNAMIC` and `PT_SCE_DYNLIBDATA` do not lie in any mapped segment,
  so the kernel reads them from the file; `PT_SCE_RELRO` is mapped, although it is not `PT_LOAD`; the absence of
  the `DT_INIT` tag means no init (value 0 is valid); a module refers to its own export as to an
  undefined symbol with module id 0.
- **NID:** the first 8 bytes of `SHA-1(name + 518D64A635DED8C1E6B039B1C3E55230)`, little-endian,
  11 base64 characters in the alphabet `A-Za-z0-9+-` (orbsdk `tools/nids/nid.py`, orbatlas `atlas-shared`).
- **Orbis module format:** `PT_SCE_DYNLIBDATA` (0x61000000) contains the dynamic tables,
  `PT_SCE_RELRO` (0x61000010) is RELRO, `PT_SCE_PROCPARAM` (0x61000001) and `PT_SCE_MODULEPARAM`
  (0x61000002) are parameters. `DT_SCE_*` tags run from 0x61000007 to 0x6100003F; `DT_SCE_PLTREL` and
  `DT_SCE_PLTRELSZ` are swapped relative to the numbering order (orbatlas `atlas-shared/src/sce.rs`).
- **Process start (S05 (`op-5ry.9`), `docs/research/s05-init-libkernel.md`):** the real libkernel
  11.00 runs its whole initialization in the VM (30 steps, 43 syscall numbers) and calls `main` of an empty
  orbsdk program. Requirements on the loader, each of which was a critical error in the VM:
  - `exec` loads libkernel itself and starts at its entry, not at the entry of the executable;
  - 599 processes `DT_NEEDED` of all objects loaded at `exec`, including libkernel
    (libkernel depends on `libSceLibcInternal`);
  - an import without an export does not stop loading: `libSceLibcInternal` imports `fork` and 9 other
    symbols that libkernel does not export. The policy is below ("Import without a provider");
  - after 599 and `call_preloaded_init`, libkernel calls 596, and `libSceSysmodule` pulls in 27 modules from
    `/system/common/lib` through 594;
  - libc init (`libSceLibcInternal`) is 3 steps before `module_start`: preinit (Atexit mutex,
    `_sceLibcParam` from procparam), 4 constructors, then `module_start`.
- **Exec libkernel variant (op-mol.6, [T2 evidence](../research/t2-libkernel-sys.md)):** after
  assigning the executable's authinfo profile, dynamic exec maps `/system/common/lib/libkernel.sprx`
  for the default/title profile and `/system/common/lib/libkernel_sys.sprx` for listed system
  profiles (currently SysCore and ShellCore). Both files identify as module `libkernel`; the
  executable's `DT_NEEDED=libkernel.prx` does not select the variant. The chosen object retains
  exec role, handle 8193, `AT_BASE`, and the entry point; 599 reuses it by module identity.
  Lookup stays relative to the process root, and a missing or invalid selected file fails exec
  without trying the other variant. Static images still enter directly. The mapping from our
  profile boundary to variant is **ASSUMED**: 11.00 userspace proves the common identity and
  required system exports, but does not reveal Sony's kernel predicate on authinfo/process type.
  No `ptype == 2`, path-prefix or missing-import heuristic is used.
- **Import without a provider (op-s98.6, `docs/research/m2-unresolved-imports.md`):** measured on PS4
  11.00 (`tests/experiments/m2_unresolved.app.expected`, 10/10 values). A strong (`STB_GLOBAL`)
  `R_X86_64_JUMP_SLOT` without an export does not stop 599; the slot gets
  `0xeffffffe00000000 | i`, where `i` is the index of the relocation in `DT_SCE_JMPREL` counted from 0, separately for
  each object. The address is non-canonical: for us a call ends in #GP and SIGBUS in the process that made
  the call. A data import, a weak (`STB_WEAK`) one and any other binding still give `ENOENT`. Slots
  with a sentinel are not bound again after a later 594 of the provider or after a repeated 599 —
  an assumption without a measurement on the console, pinned by a test; the note describes the experiment that checks it.
  **Superseded by the 2026-10-23 amendment below:** the VM no longer writes this marker; unresolved
  function imports keep a validated PLT continuation and an unresolved call ends in our resolver stub
  (SIGBUS/BUS_OBJERR with a `lazy-miss` log line). The retail marker stays as reference measurement
  (`docs/research/t3-experiment-audit.md`).
- **System module path (op-gf6.11, `docs/research/m3-sandbox-path.md`):** libkernel
  loads Sysmodule (and conditionally UBSan) from `/system/common/lib` when 585 `is_in_sandbox` returns 0,
  and from `/<word>/common/lib` (the word from 602) in the sandbox. A Sony process gets 585 = 0 today (the value
  in `rax`), and 602 with selector 0 writes empty text; the argument layout of 602 (selector, buffer,
  `size_t *` length) comes from reading libkernel, the rest of the 602 semantics is an assumption. We do not
  reproduce the sandbox variant with a random word; the title sandbox is a jail (chapter 07).
- **Searching `DT_NEEDED` (op-s98.20, `docs/research/m2-priv-lib-path.md`):** the program directory,
  `<program directory>/sce_module/`, `/system/common/lib/`, `/system/priv/lib/`. In 11.00, 12 dependencies of
  `common` modules exist only in `priv` (e.g. `libSceDipsw`), and no file name appears in both
  directories. The order on the console is not measured; Sysmodule itself loads modules from `priv` by an explicit
  path before `common`.
- **593 `get_module_info` (op-s98.19, `docs/research/m2-module-info.md`):** result 0x160 B (size
  measured on PS4 11.00): `size`@0, name[256]@8, 4 segments of 16 B @0x108 (the same layout and protection
  encoding as 608), segment count @0x148, fingerprint[20] @0x14c. Filled from the same module data
  as 608, under a shared lock, `copyout` after releasing it. Sysmodule sets the size to 0x160
  and reads only the name; the meaning of the other fields, the source of the fingerprint and the error codes are assumptions.
- **PS5 format (S12):** the same loader with a second table: a different "address → file offset" function,
  PS5 tag numbers, a `PT_LOAD` without permissions skipped, `PT_GNU_RELRO`. The format is chosen per image
  (`PT_SCE_DYNLIBDATA` present → PS4). Details in chapter 14.
- **Code:** C in the kernel, BSD license. The unemups4 loader (Rust) serves as an executable specification and
  a differential oracle, not as code to port 1:1.

## Elements

| Element | Location |
|---|---|
| `imgact_sce` (loading the executable and libkernel at `exec`) | `sys/compat/sce` |
| `sce_dynlib.c` (modules, symbols, relocations, TLS) | `sys/compat/sce` |
| Table of process objects | `struct proc` → pointer in the personality data |
| Differential oracle | `tests/loader`, runs unemups4 on the same module |

## Interfaces

- `exec` of file `0xFE10` with `PT_SCE_PROCPARAM` → the kernel maps the executable and libkernel, and the process
  starts at the entry point of **libkernel**, with `AT_ENTRY` = the entry of the executable in auxv. The rest
  (dependencies, relocations) libkernel delegates through 599 and 596.
- `dynlib_load_prx(path, …)` → module handle; dependencies are loaded from leaves, with cycle handling (e.g.
  libc ↔ libSceFios2, known from unemups4).
- Relocations: the full x86-64 set, including `R_X86_64_DTPMOD64`, `DTPOFF64`, `TPOFF64`.
- TLS belongs to libkernel: a TCB with a pointer to itself under `%fs:0`, DTV under `%fs:8`,
  `__tls_get_addr` without a syscall, the static TLS of the executable under
  `tp − round_up(tls_size, tls_align)` (consistent with the orbsdk measurement on 11.00). The kernel gives only
  `tls_index`, `tls_init_*` and `tls_offset` (for the executable) in 608, and libkernel sets `fsbase`
  through `sysarch` (165).
- Implementation risks: kernel writes to user mappings (TEXTREL only on private copies),
  relocations crossing a page boundary, late binding in RELRO while threads run,
  lock order (sx, vnode, map) during unload and fork, hostile images (parser to fuzz).
- **Fork (ADR-013, op-s98.9):** the dynlib objects, handles and TLS layout live in the
  reference-counted `sce_aspace`. A fork with `RFMEM` shares it (a module loaded by the parent is
  visible to the child until its `exec`); a copying fork deep-copies it under the fork gate, so the
  child's table matches its copied mappings. `exec` and exit drop the reference.

## What we do not do

- We do not decrypt SELF. The loader accepts decrypted ELFs and a narrow, explicit fake SELF
  profile from OpenOrbis (homebrew), read from the vnode with validation of each range before the address space
  is replaced; an encrypted SELF from the console is rejected with `ENOEXEC` (owner decision
  2026-10-19, op-s98.1, `docs/research/m2-self-entry.md`, amendment to ADR-000).
  The profile covers exact duplicates of PT_LOAD (identical header and bytes), which the OpenOrbis generator
  creates in title modules from `/app0/sce_module`: the canonical one is the header with the lowest
  index, and the duplicate becomes PT_NULL; any other range overlap is rejected (op-s98.22,
  `docs/research/m2-self-overlap.md`).
- We do not have rtld in userspace or a helper.
- We do not load modules from the repository; Sony modules are outside the repository (ADR-000).
  Exception (ADR-017): title processes that load libSceNpTrophy get our own module from the
  image through one loader substitution row; every other process keeps Sony's file.

## Unknowns

- Division of work kernel/libkernel and the cost of relocations in the kernel: S04 (`op-5ry.8`).
- Whether the console binds a sentinel slot again after a later loading of the provider (op-s98.6).

## Sources

- ps4-abi `measured/libkernel.json`; ps4-abi-console-run `abi-core/runtime/ps4abi.c`.
- orbsdk `tools/orbis-elf.py`, `runtime/crt/crt1.c`, `runtime/crt/crtlib.c`, `.backlog/docs/toolchain/doc-22`.
- unemups4 `crates/loader` (`dynamic.rs`, `linker.rs`, `image.rs`, `nid.rs`), `crates/kernel/src/thread.rs`.

## Amendments

- **2026-10-22, needed modules (op-mol.18).**
  - **File lookup.** Dependency discovery follows the `DT_NEEDED` filenames in tag order. The separate `DT_SCE_NEEDED_MODULE` table only gives module ids for import resolution; it does not give file paths. The two tables need not have the same count or order. For each filename, the loader searches, with the exact filename and case:
    1. the requesting object's directory;
    2. its `sce_module/`;
    3. common and priv, with a final `.prx` changed to `.sprx`.
  - **Reuse.** A path that is already loaded is reused. Module identity is reused only for the libkernel variant chosen at exec.
  - **A missing file is skipped, not an error.**
    - **When.** Every location returns ENOENT or ENOTDIR.
    - **What happens.** The file is logged once as `missing-module`, and loading continues.
    - **The fallback.** Only that importer, and only for the module named by the missing file, may receive the unresolved-import sentinel. It logs `unresolved-provider` once per object and module.
    - **Still errors.** Any other absent provider, DATA and WEAK imports, and any other file error. A failed 594 rolls back its new objects.
  - **Why.** Retail 11.00 ShellCore needs `libScePlayGoDev`, `libScePerf` and `libSceAppChecker`, and `libSceAbstractStorage` needs `libSceAbstractTwitch`. None of these exist on a retail console (MEASURED, `tests/experiments/t2_shellcore_libs.expected`), so the Sony loader must skip them.
  - **Not measured yet.** Sony's exact error selectivity, and whether modules are deduplicated by identity across paths (a T6 bead).
  - Research: `docs/research/t2-shellcore-deps.md`.

- **2026-11-03, LIBVERSION trailer and COMMENT provider in Sony-built SELFs (op-q8o.6, `docs/research/t6-celeste-boot.md`, Blocker 3).**
  - **What.** The Sony-built SELFs in the owner's Celeste dump carry the data of their `PT_SCE_LIBVERSION` segment (`0x6fffff01`) after the SELF, without a SELF entry: the header `file_size` ends at the last entry's data. Some also have a SELF data entry for `PT_SCE_COMMENT` (`0x6fffff00`). MEASURED (SELF and ELF headers, trailer lengths): `eboot.bin` (188-byte trailer, COMMENT entry), `libc.prx` (10 bytes, COMMENT entry), `libSceFios2.prx` (17 bytes, no COMMENT). Whether Sony's SELF maker or the dump tool placed the LIBVERSION data there is not established (ASSUMED: console files have the same shape). SELFs built by the OpenOrbis kit have neither segment.
  - **Change.** The fake-SELF profile accepts a declared `file_size` up to the file size (larger is refused). Every later range check and read is bounded by the declared size, so the trailer is never read or mapped. `PT_SCE_LIBVERSION` needs no SELF coverage (the loader does not load it); a provider entry for it is refused. A `PT_SCE_COMMENT` provider passes the usual provider checks, is not required, and is never mapped or read.
  - **Unchanged.** The profile fields, the encrypted-entry refusal, the providers required for LOAD, RELRO and DYNLIBDATA, and all other checks.

- **2026-10-22, static Sony executables (op-mol.28).**
  - **Which images.** `/mini-syscore.elf` and `/SceSysAvControl.elf` are plain static ET_EXEC images with a PT_SCE_PROCPARAM segment (MEASURED on the decrypted dump).
  - **When we claim them.** The Orbis activator claims a plain ET_EXEC only inside the `sony` jail, and only when its process parameters pass structural checks: size, Sony magic and version. PT_SCE_PROCPARAM alone is not enough. Everywhere else the native ELF activator gets first refusal, so a native binary with a stray header still runs natively.
  - **Unchanged.** SCE executable types still get EPERM in prison0.
  - **Load order.** `orbis.ko` must be preloaded at boot. A late `kldload` fails before any activator is registered.
  - **Checks.** Process-parameter and TLS checks run before the caller's VM is replaced.
  - **Start path.** Static images use the shared Sony mapping and start path, enter their own entry with AT_BASE=0 and set up their own TLS. Process parameters stay available through 598, and the dynlib list is empty.
  - Research: `docs/research/t2-static-exec.md`.

## Process start (op-s98.1)

A dynamic Orbis exec maps the executable and the profile-selected `libkernel` from
`/system/common/lib/libkernel.sprx` (title) or `/system/common/lib/libkernel_sys.sprx` (listed system)
inside the process root (both with a "text" reference for the whole read),
starts at the libkernel entry with `AT_ENTRY` of the executable and `AT_BASE` of libkernel,
registers libkernel with handle 8193 (as on the console; the last 595 gives `EBUSY`). An image without
dynamic tables keeps the direct entry. Structural image errors give `ENOEXEC` before the old
address space is destroyed (a shared choice of the code segment for the preflight and the loader);
the remaining PHDR-only checks still to be moved: `op-s98.18`. Setting `p_sysent` precedes
`exec_map_stack`, and the fixed 2 MiB stack is created before the arguments and auxv are copied (op-s98.14).

- **2026-10-23, eager and lazy modules (op-mol.42, owner decision).** DT_NEEDED alone no longer maps a module at exec. Initial 599 maps the executable plus the rows of one evidence-labelled table, `runtime/policies/dynlib-eager.def`:
  - `libkernel`, `libSceLibcInternal` and `libSceSysmodule`, measured on retail. An own title whose ProcParam name empties the Sysmodule preload (TMPS10058) reaches `main` with exactly these three libraries and the executable.
  - `libSceHmd`, promoted from a `lazy-miss` in SysCore and scoped to executables that declare it. Every later promotion is one row that names its evidence and scope.

  Original libkernel and Sysmodule perform every other load themselves (the Sysmodule preload and explicit loads), with their own initializers and arguments. This is why ShellCore no longer starts libSceNpManager in mode 0 at startup: the system preload filters NP out, and ShellCore loads it itself in mode 1, as on retail.
  - Function imports stay on validated PLT continuations until their provider arrives. Every successful provider load binds the pending imports of already-loaded objects, as measured on retail (TMPS10056). Unload puts the slots back on the resolver, including JMP_SLOT relocations found in RELA.
  - DATA and TLS imports cannot wait: their provider is loaded during relocation and logged.
  - An unresolved call goes through our own resolver stub, a sealed RX page, and the Orbis-private 601 operation `OPLT`. The call logs `dynlib lazy-miss <module> <library> <nid> pid <pid> comm <name>` once, then delivers SIGBUS/BUS_OBJERR. That log line is the evidence for promoting a module to the eager table.
  - **Amendment 2026-10-25 (op-mol.60, `docs/research/t2-npsns-sibling.md`):** several files can declare the same module identity and export different libraries (`libSceNpSns.sprx` and `libSceNpManager.sprx` both declare `libSceNpManager`). A loaded object counts as the provider of an import only if it exports the import's library. Otherwise discovery continues through the importer's declared filenames. If no file exports the library, the absolute relocation is refused with `unresolved-data`, as before.
  - **Amendment 2026-10-25 (S25 `op-mol.62`, `tests/experiments/npdeps-calibration/README.md`):** "DATA imports cannot wait" was an assumption, and it is wrong for an absolute relocation to a function. MEASURED on retail (TMPS10059, empty preload): an `R_X86_64_64` relocation to a libSceNpUtility function leaves NpUtility unloaded at `main`, with the slot outside any provider, and nothing from NpUtility's DT_NEEDED is loaded either. Such a relocation must wait for its provider like a function import, and be bound when the provider arrives. The VM's "eager by data import" for function symbols ran NpUtility's initializer before its dependencies existed (ShellUI, S24 r63–r65). Imports of data objects (`STT_OBJECT`) and TLS were not measured and keep the current rule. The pending slot value is OPEN. Implemented in op-mol.63 (`docs/research/t2-abs-func-pending.md`): an absolute relocation whose import is a function (`STT_FUNC`, or `STT_NOTYPE` with a function export in a loaded provider) points to an own RX thunk until the provider arrives (an early call logs `lazy-miss`, ASSUMED), is bound on arrival and reset on unload; unaligned slots are written by byte copy.
  - No FreeBSD change is involved. The exact retail exception record and the complete exec selector remain unestablished.

  Research: `docs/research/t2-dynlib-startup.md`, `t2-preload-param.md`, `t2-np-alloc.md`.
- **2026-10-25, loader limits from a firmware census (op-mol.58).** The loader limits in `sce_dynlib.h` are set from a census of all 544 ELF files of the 11.00 firmware, with about 2x headroom: DT_NEEDED filenames, needed modules and libraries, symbols, relocations, TLS and objects. ShellUI holds the maxima, with 89 DT_NEEDED filenames and 103 imported libraries. PLT tables are bounded dynamic allocations instead of fixed arrays. The worst-case object and PLT payload is about 30 MiB per address space. With this, S24 r61 loads and runs ShellUI. Census table: `docs/research/t2-dynlib-limits.md`.
