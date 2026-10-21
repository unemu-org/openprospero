# S04: dynlib contract, kernel/libkernel split and loader prototype in the kernel

Spike `op-5ry.8`. Data: 2026-10-17. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`,
branch `spike/s04` from `eb6502a`.

Labels:

- **MEASURED**: measurement in orbdata or a recorded run on the console.
- **READ**: read in the disassembly of libkernel 11.00 or in sources and documents.
- **ASSUMED**: a conclusion that has not been checked.

Addresses are virtual addresses of `libkernel.sprx` 11.00 (file offset = address + 0x4000). There is no
Sony code or bytes here, only a description of behaviour. The disassembly was made locally by a research agent on
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/libkernel.sprx`.

## Summary

**The dynlib in the kernel (ADR-004) is confirmed.** The evidence points to it unambiguously:

1. **Libkernel 11.00 has no relocation or symbol resolution code** (READ). There is no relocation
   loop, no hash table, no lazy binding trampoline and no "reloc" strings except
   "processing copy relocations.". The first thing the libkernel entry (0x286c8) does is the
   syscall **599** `dynlib_process_needed_and_relocate`. Then, before initialization, it does only
   **596** `dynlib_do_copy_relocations`. Modules loaded later return from **594** already
   relocated (doc-15: "relocations applied", MEASURED on the console). Mapping, binding symbols by
   NID and relocations are therefore done by the Sony kernel. A variant with a helper in userspace would have to
   pretend to be the kernel, and libkernel does not need that.
2. **The prototype in the FreeBSD kernel works and is small.** Our own executable 0xFE10 imports by
   NID a function from our own module 0xFE18, has a TLS variable and the module's `DT_INIT`. Everything passes
   in the VM (`tests/orbis/run.py`: **28/28**, including 8 new checks). The kernel code is about
   **1220 lines** of C without comments and blank lines; I estimate the full contract at **2.8–3.2 thousand**
   (section "Size").
3. **Part of the work on the userspace side exists and belongs to libkernel, not to the kernel** (READ). This
   concerns the module list (from 592 and 608), the whole TLS (TCB, DTV under `%fs:8`, `__tls_get_addr` without a syscall)
   and all calls of `DT_INIT`/`DT_FINI` in the form `init(args, argp, module_start)`. Chapter
   04 ("the loader calls DT_INIT…", "TLS: … DTV under `%fs:8`") therefore needs to be made precise. The kernel gives
   data (608, 649), and libkernel calls and allocates.

Plan B (a helper in userspace) is not needed. Nothing argues for it: relocations and symbols
in the kernel are the simplest part of the prototype (about 400 lines), not the hardest.

## 1. Division of responsibilities (11.00)

| Task | Kernel | libkernel (userspace) | Evidence |
|---|---|---|---|
| Mapping eboot and libkernel at exec | maps both; starts the process at the **libkernel** entry (`e_entry` 0x286c8), not at eboot; `rdi` = FreeBSD stack (argc, argv, envp, auxv); auxv must have `AT_ENTRY` = eboot entry | — | READ 0x286c8, 0x29780 (without `AT_ENTRY` → `int 0x44`); MEASURED doc-19 ("ap … 1 argv 0 0 3") |
| Loading DT_NEEDED at start | 599 (by name: loads the needed modules and relocates everything) | then loads libSceSysmodule itself through 594 and calls `sceSysmodulePreloadModuleForLibkernel` through dlsym | READ 0x286d2, 0x2a0ff…0x2a22a; which modules 599 loads: ASSUMED |
| Relocations of libkernel | kernel (libkernel has 195 RELATIVE, 10 R_64, 58 JUMP_SLOT and no relocation code) | none | READ |
| Relocations of eboot | kernel (599); copies through 596 | none | READ 0x29ea1 |
| Relocations of modules loaded later | kernel (594 returns the relocated module) | none; after 594 only 608, 649 and init | READ 0x2bb96; MEASURED doc-15 |
| Import by NID (`NID#lib#mod`) | kernel, eagerly (no lazy binding) | none | READ (no code and no trampoline) |
| `dlsym` (591) | kernel; the name goes through unchanged (libkernel does not hash it); libkernel passes both the name ("module_start") and the NID text ("BaOKcng8g88") | `sceKernelDlsym` 0x2c6f0, errno mapping | READ 0x2c6f0, 0x2c04d; MEASURED dlsym-2 (handle 0 → ESRCH) |
| Static TLS of eboot | provides `tls_*` in 608; writes the TPOFF64 of eboot with the same offset | allocates the area, TCB (`tcb[0]` = tp, `tcb[1]` = DTV), block at `tp − round_up(tls_size, tls_align)`, copies `.tdata`, sets FS | READ 0x29b4d…0x29e07; MEASURED doc-19 (block tp−0xa0 for memsz 0x98, align 32) |
| DTV, `__tls_get_addr` | none | everything, without a syscall; DTV with generations | READ 0x289c0; MEASURED (orbdata: no syscall) |
| TLS of modules | assigns `tls_index`, resolves DTPMOD64 to this index | dynamic TLS only (a module does not get static TLS) | READ 0x287e0 (static only for handle 0) |
| `DT_INIT` of start modules | provides `init_proc` in 608 (+0x128) and 649(1) | `init(0, 0, dlsym(h, "module_start"))` in order 592, skipping handle 0 | READ 0x2a440…0x2a532 |
| `DT_INIT` of eboot | — | **not** called (handle 0 skipped); eboot's crt initializes itself | READ 0x2a4d8; MEASURED doc-19 |
| `DT_INIT` of a module loaded later | — | after 594: `init(args, argp, dlsym(h, "BaOKcng8g88"))`, only when ref_count == 1 | READ 0x2bfe8 |
| `DT_FINI` | — | `StopUnloadModule`: `fini(args, argp, dlsym(h, "KpDMrPHvt3Q"))`, then 595; at process exit in reverse order over the list | READ 0x2c390, 0x2a540 |
| `module_start`/`module_stop` | — | not called directly; the module's **own** `_init`/`_fini` calls them through the third argument (rdx) | READ libkernel 0x0…0xa7; consistent with doc-15 (orbsdk's crtlib ignores rdx, so "module_start never called") |
| Reference count, handles | kernel (608 +0x1a4) | own counter in 0x98-byte objects | READ |

## 2. Dynlib syscalls (wrappers in libkernel 11.00)

The stubs (READ) have the form `mov $nr,%rax; mov %rcx,%r10; syscall; jb → errno`. A stub exists for 591,
592, 593, 594, 595, 596, 598, 599, 608, 649, 656, 659, 660 and 672. There is **no** stub for 597.

| nr | arguments (READ) | notes |
|---|---|---|
| 591 `dlsym` | `(int handle, const char *name, void **addr)` | plain name or NID text; errno 3 = ESRCH |
| 592 `get_list` | `(int *handles, size_t max, size_t *count)` | order = order of `DT_INIT`; console: 33 entries, handles 0, 8193, 2… (MEASURED) |
| 593 `get_info` | `(handle, info)`, `size` = 0x160, name at +8 | rest unknown |
| 594 `load_prx` | `(path, flags, int *handle, 0)` | `LoadStartModule` gives flags 0, `…ForSysmodule` gives 0x10000 |
| 595 `unload_prx` | `(handle, flags, 0)` | called after `fini` |
| 596 `do_copy_relocations` | `(void)` | once, after TLS, before init |
| 598 `get_proc_param` | `(void **param, size_t *size)` | pointer to the `PT_SCE_PROCPARAM` of eboot |
| 599 `process_needed_and_relocate` | `(void)` | first syscall of the process |
| 608 `get_info_ex` | `(handle, flags, info)`, `size` = 0x1a8 | layout below; flags 1 = start, 2 = unwind |
| 649 `get_obj_member` | `(handle, index, void **out)` | 1 init, 2 fini, 8 module parameters |
| 656, 672 | — | stubs only, no calls; layout unknown |
| 659 `get_list2` | as 592 | console: 1 entry (MEASURED dlsym-2) |
| 660 `get_info2` | `(handle, info)` | no consumer in libkernel; layout unknown |

Layout of 608 (`struct sce_module_info_ex`, `kernel/sys/compat/sce/sce_dynlib.h`, with `_Static_assert`):

| offset | field |
|---|---|
| 0x000 | `size` |
| 0x008 | `name[256]` |
| 0x108 | `handle` |
| 0x10c | `tls_index` (u16) and flags in bits 16–17 |
| 0x110 | `tls_init_addr` |
| 0x118 | `tls_init_size` |
| 0x11c | `tls_size` |
| 0x120 | `tls_offset` |
| 0x124 | `tls_align` |
| 0x128 | `init_proc` |
| 0x130 | `fini_proc` |
| 0x148 | `eh_frame_hdr_addr` |
| 0x150 | `eh_frame_addr` |
| 0x158 | eh_frame sizes |
| 0x160 | `segments[4]` {addr, size, prot} |
| 0x1a0 | `segment_count` |
| 0x1a4 | `ref_count` |

Fields 0x138, 0x140 and 0x158 are not read by libkernel, and their meaning is unknown.

### Module-info names (T1 correction, op-4h1.1, 2026-10-21)

The name at +8 is the loaded **file basename**, including its extension, rather than
`DT_SCE_MODULE_INFO`. MEASURED: [dynlib_list.expected](../../tests/experiments/dynlib_list.expected)
reports `eboot.bin`, `libkernel_sys.sprx` and `libSceRtc.sprx`;
[dynlib_loadstart.expected](../../tests/experiments/dynlib_loadstart.expected) reports
`libSceRandom.sprx` across repeated load/unload. The title record
[m2_unresolved.app.expected](../../tests/experiments/m2_unresolved.app.expected) reports
`eboot.bin`, `libkernel.sprx`, `libSceFios2.prx` and `libc.prx`.

The current S04 oracle therefore expects `dynlib_test`, `libkernel.sprx`, `testmod.prx`
and `bootdep.sprx` for its own images. The `main`/`testmod` names in the original
prototype transcript below describe the old behavior, not console expectations.
The internal ELF module identity still drives DT_NEEDED and import binding.
593 follows 608's filename rule by analogy; its actual name bytes remain unmeasured.
659 contains handles only; 660 and the libdbg variants 656/672 remain unimplemented,
with no established name layout. Evidence, scope and console questions are in
[t1-module-info-name.md](t1-module-info-name.md).

### What libkernel does around 594 and 595 (READ; needed in M2)

- `sceKernelLoadStartModule(path, args, argp, flags, opt, int *res)`: `flags` must be 0, and `opt`
  NULL (otherwise 0x80020016). Steps after a successful 594:
  1. If the handle is already known, libkernel raises its counter and ends.
  2. Otherwise it creates an object and calls 608(h, 1). Error → 595 and 0x80020002.
  3. 649(h, 8) gives the module parameters. The size must be > 0x17, and the SDK version in +0x10 (after
     masking) not greater than 0x11000000. Otherwise 595 and 0x80020008 or 0x80020063.
  4. Raises the TLS generation.
  5. Calls init, only when ref_count == 1.
  6. A negative init result with SDK ≥ 0x2000000: fini(0, 0, 0), TLS cleanup, 595, and the result is
     0x80020064 or 0x80020016.
- `sceKernelLoadStartModuleForSysmodule` passes `flags | 0x10000`.
- `sceKernelStopUnloadModule`:
  - handle 0 → 0x80020016;
  - unknown handle → 0x80020003;
  - with ref_count == 1: fini, TLS cleanup, removal of the object, 595;
  - otherwise it only decrements the counter and calls 595.
- `sceKernelGetModuleInfoFromAddr` returns the 608 structure (0x1a8 bytes). This settles the
  orbsdk doc-3 question "424 vs 352" (MEASURED-STATIC).
- `dlopen`, `dlsym`, `dlclose` and `dlerror` in libkernel are stubs (they return 0 or −1).

## 3. Prototype

### Test files (built with orbsdk)

The orbsdk toolchain works on this Mac: clang 22.1.8, `tools/orbis-elf.py`, `orbis-nids.py stubs`.
The files are built without libc and libkernel (`tests/orbis/build.py`, `build_dynlib`):

- `testmod.c` is a module with the exports `testmod_add` and `testmod_name_ok`, `_init` (DT_INIT),
  a pointer requiring `R_X86_64_RELATIVE`, and a call to its own export through the PLT
  (`R_X86_64_JUMP_SLOT` to a symbol of module 0). This last element is necessary, because
  `orbis-elf.py` refuses without `DT_PLTGOT`, and a module without imports has no PLT.
- `main.c` + `start.S` is the executable that imports both exports (`GLOB_DAT`
  and `JUMP_SLOT` with names `NID#B#B`) and has two `__thread` variables (local-exec, `-fPIE`).
  `s04_rtld()` does what libkernel's rtld does according to the reading: 599, 596, static TLS from the data of 608
  (`sysarch(AMD64_SET_FSBASE)`), then `init(0, 0, dlsym(h, "module_start"))` for each handle
  from 592 except 0.
- The result is `.oelf` files in the Sony format: `ET_SCE_EXEC_ASLR`/`ET_SCE_DYNAMIC`, `PT_SCE_DYNLIBDATA`,
  `PT_SCE_RELRO` and symbols `NID#lib#mod`.

Facts about the format confirmed on these files:

- `PT_DYNAMIC` and `PT_SCE_DYNLIBDATA` **are not in the mapped segment**, so the kernel reads them
  from the file.
- `PT_SCE_RELRO` is mapped, although it is not a `PT_LOAD`.
- `DT_INIT` has the value 0 (a function at base+0), so "absent" means a missing tag, not zero.
- RELATIVE carries an unnamed STT_SECTION symbol with `st_shndx` 0, so RELATIVE must ignore
  the symbol.
- A module refers to its own export through an undefined symbol with module identifier 0.

The prototype discovered the last two facts as bugs on the first run.

### Kernel (`kernel/sys/compat/sce`)

| File | Content | Lines (without comments) |
|---|---|---|
| `sce_dynlib.h` | `DT_SCE_*` tags, `struct sce_obj`/`sce_proc`, `sce_module_info_ex` with assertions | 144 |
| `sce_dynlib.c` | object table in `p_emuldata`, NID (SHA-1 from the kernel), image parser, mapping, symbol lookup, relocation loop (RELATIVE, 64, GLOB_DAT, JMP_SLOT, DTPMOD64, DTPOFF64, TPOFF64) | 664 |
| `sce_dynlib_sys.c` | 591, 592, 594, 595, 596, 598, 599, 608, 649, 659; loading by path and DT_NEEDED | 318 |
| `imgact_sce.c` | exec through the loader (PIE at 0x400000, static images from F3 still work) | 92 |

Decisions of the prototype:

- Pages are anonymous and filled from the file (no sharing). Final access rights are
  set at once; relocation writes go through `proc_writemem()`, so they work on
  read-only pages, also with late binding.
- The table is freed in `sv_onexit` and `sv_onexec_old`.
- `sysarch` (165) was added as a FreeBSD syscall, because TLS in userspace needs it.

Changes to the FreeBSD tree outside ADR-011: **none**.

### Result in the VM (`tests/orbis/run.py`, 28/28)

```
dynlib: ok   599 process_needed_and_relocate
dynlib: ok   596 do_copy_relocations
dynlib: ok   608 tls_offset == round_up(tls_size, tls_align)
dynlib: ok   sysarch(AMD64_SET_FSBASE)
dynlib: ok   592 get_list: the executable and testmod
<118>sce.dynlib object handle 0x0 name main tls_index 0x1 tls_offset 0x20 init 0x0 segments 0x2
<118>sce.dynlib object handle 0x1 name testmod tls_index 0x0 tls_offset 0x0 init 0x0 segments 0x2
dynlib: ok   DT_INIT of testmod called once, by user space
dynlib: ok   testmod_add(2, 3) == 1005 (import by NID; DT_INIT ran once before)
dynlib: ok   module relocations: RELATIVE pointer and a JUMP_SLOT to its own export
dynlib: ok   static TLS initialised from .tdata / .tbss is zero / writable
dynlib: ok   591 dlsym(testmod, "testmod_add") == the bound import
dynlib: ok   591 dlsym by NID text
dynlib: ok   591 dlsym of an unknown name fails ESRCH
dynlib: ok   591 dlsym on handle 0 for a module's name fails ESRCH (console: ESRCH)
dynlib: ok   594 load_prx of a loaded module returns its handle
dynlib: ok   608 ref_count 2 after a second 594 / 595 drops it to 1
dynlib: ok   598 get_proc_param / 649 index 1 == 608 init_proc / 659 get_list2
<118>sce.dynlib bind testmod_add testmod+0x10 testmod_name_ok testmod+0x30
<118>sce.dynlib tls tls_value tp-0x20 tls_zero tp-0x1c
```

DTrace sees `syscall:orbis:dynlib_*`, e.g. `dynlib_process_needed_and_relocate = 0 errno 0`
and `dynlib_dlsym = -1 errno 3`.

## 4. Differential comparison

**Own oracle, run.** `tests/orbis/dynlib_oracle.py` is an independent reader of
`.oelf` in Python (stdlib, no code shared with the kernel). From the images it computes what the kernel must report:
module names, `tls_index`, `tls_offset = round_up(memsz, align)`, `DT_INIT` relative to the
segment, the export address with a matching NID, and `tp − &var = tls_offset − st_value`. All
4 lines are **equal** to the kernel's results (checks "S04 oracle" in `run.py`).

**unemups4: logic read, not run.** Its loader is HLE: it does not load the real
libkernel, does not implement 591–672 and has no DTV. Running it on the same module would require
a harness with its `VirtualMemoryManager` (beyond the time limit). Comparison with its algorithm
for the values the test observes:

| Quantity | Prototype kernel | unemups4 (read) | Agreement |
|---|---|---|---|
| `testmod_add`, `testmod_name_ok` (relative to base) | +0x10, +0x30 | searches by NID (prefix before `#`), base + `st_value` → +0x10, +0x30 | yes |
| RELATIVE | B + A | B + A | yes |
| GLOB_DAT/JUMP_SLOT | S | S (addend skipped) | yes |
| Static TLS of eboot | tp − round_up(memsz, align) = tp−0x20; `tls_value` tp−0x20, `tls_zero` tp−0x1c | tp − round_up(memsz, align) | yes |
| DTPMOD64 | `tls_index` of the module | module handle | **no** (unemups4 is wrong; the test does not touch this) |
| DTPOFF64/TPOFF64 | `st_value` + A / − offset | placeholder / raw addend | **no** (unemups4 has a TODO) |
| Init | `DT_INIT` from 608, in order 592, `init(0, 0, module_start)`, handle 0 skipped | module's `e_entry` as init, from leaves, `rdi` = fake pthread | **no** (unemups4's convention does not match libkernel) |
| Handles | eboot 0, modules from 1 | from 1, eboot is not 0 | **no** (console: eboot 0) |
| Lookup | NID + library name + module from `DT_SCE_*` | only NID, first hit from a HashMap | agrees for unique NIDs |

Conclusion: where unemups4 implements a thing correctly, the results agree. The divergences are
known gaps of unemups4 (dynamic TLS, init, handles), not errors of the prototype. As a differential
oracle for the TLS relocations and initialization of unemups4 it is not suitable; experiments
on the console are better.

## 5. Size and risks

The prototype: about 1220 lines (above). The relocation and symbol core (`sce_resolve`, `sce_apply`,
`sce_dynlib_relocate`, the tag parser) is about 400.

Estimate of the full contract, in lines of kernel C:

| Missing | ~lines |
|---|---|
| Copy-on-write mapping of file pages (vnode object, `VOP_SET_TEXT`) instead of copying | 150 |
| Loading libkernel at exec, entry into libkernel, auxv with `AT_ENTRY` | 150 |
| `DT_SCE_HASH` instead of linear search | 80 |
| R_X86_64_COPY (596), other relocation types, TEXTREL check | 120 |
| Unload: unmapping, dependency reference counts, order, freeing the TLS index | 250 |
| RELRO after late binding, segment access rights | 60 |
| Error paths and cleanup after a partial load | 150 |
| Search paths and sandbox (`/app0`, `/system/common/lib`, `randomized_path` 602) | 150 |
| 593, 656, 660, 672, other indices of 649, flag variants of 608 | 250 |
| Module and SDK parameters (checks from 594), fingerprint | 80 |
| `fork` of a Sony process (table copy), threads | 120 |
| **Total** | **≈ 1560 → whole 2.8–3.2 thousand** |

This is more than the "1–2 thousand" from the hypothesis, but the relocation core alone fits in it with a margin; the rest
is module lifetime handling and error paths. The PS5 format is a separate branch (S12) and is not counted here.

Risks (from the most serious):

1. **Writing to user memory from the kernel.** `proc_writemem()` forces the write through
   `vm_fault(VM_PROT_COPY)`, so it works on RO and RX. The same path is used by debuggers, which is why
   it is well tested, but relocations create private copies of text pages (TEXTREL). With
   COW mapping one must make sure not to write into the vnode object.
2. **Relocations crossing a page boundary.** `proc_writemem` handles them, because it writes through
   uio. With our own fast path (mapping pages in the kernel) this is a common error.
3. **RELRO and late binding.** 594 may bind imports of an already running object (eboot importing
   from a module loaded later). The prototype writes through RO, so RELRO stays RO, but this must
   be done atomically with respect to the other threads of the process.
4. **Locks.** One `sx` per process held during file I/O (`vn_rdwr`) and `vm_map_*`. The lock order
   (sx → vnode → map) must be settled before unload and `fork` arrive.
5. **Hostile image.** Every offset from `PT_SCE_DYNLIBDATA` is checked against bounds (the prototype does
   this). Size limits are already in the code; the full loader needs fuzzing of the parser.
6. **Compatibility with libkernel.** The same formulas on both sides (e.g. `tls_offset`). A divergence gives a silent
   TLS error. The prototype has the check `608 tls_offset == round_up(…)` and the oracle.

## 6. Console experiments (`tests/experiments/`, expected results empty)

All build with the ps4-abi rules (without relocations and without writable bytes; checked through
`build.py`):

- `dynlib_list.c` (E2/E4/E5): order of 592; for each handle 608(h, 1) with name, `tls_index`
  and flags, TLS fields, init/fini relative to the segment, number of segments and `ref_count`; 649(h, 0..12)
  for the first three; how many bytes 660 and 593 write.
- `dynlib_dlsym_forms.c` (E1): whether 591 accepts "module_start", "BaOKcng8g88",
  "BaOKcng8g88#A#A", the export name and its NID.
- `dynlib_loadstart.c` (E7, b3): raw 594 on `libSceRandom.sprx` (without init), then a call to
  `sceRandomGetRandomNumber`. It works only if the kernel relocated the module before any
  `DT_INIT`. Also `ref_count` after the second 594 and two 595s.
- `dynlib_common.h`: a syscall with four arguments (r10) and the layout of 608.

Further, described but not implemented:

- E3: which modules 599 loads (comparison of eboot with DT_NEEDED and without).
- E8: `DT_FINI` of eboot at exit.
- E9: TPOFF64 in PRX.
- E10: `p_align` in `tls_offset`.

## 7. Conflicts with the architecture

1. **Chapter 04, Decisions, "Initialization: the loader calls `DT_INIT`/`DT_FINI` of the executable
   and does not call `module_start`".** This is imprecise. It is libkernel in userspace that calls, not the kernel. It does **not
   call** the `DT_INIT` of the executable (handle 0 is skipped; eboot's crt initializes itself).
   The `DT_INIT` of modules gets `module_start` as the third argument, and the module's `_init` calls it;
   the `DT_FINI` of eboot is called at exit. Proposed sentence: "The kernel maps, binds and relocates
   (599, 594, 596) and provides `init`/`fini` in 608/649; libkernel calls `init(args, argp,
   module_start)` of every module except the executable, in order 592, and `fini` on
   release and exit".
2. **Chapter 04, Interfaces ("the kernel maps the file and libkernel, performs the relocations of libkernel,
   sets up TLS, jumps to the entry point").** TLS is set up by libkernel, not the kernel, and the jump is to the
   **libkernel** entry with `AT_ENTRY` in auxv. Proposed sentence: "exec: the kernel maps eboot
   and libkernel, starts at the libkernel entry with auxv (`AT_ENTRY` = eboot entry); libkernel calls
   599, 596, builds TLS and the init calls".
3. **Chapter 04, contract table.** 592, 596, 599 and 608 are missing (used by libkernel),
   and 656, 660 and 672 have no consumer in libkernel. 592 and 608 are in practice more important than 659
   and 660.
4. **Chapter 11.** The facts about 596 and 599 have no record in orbdata, because no export reaches them. In `contracts/`
   I recorded them as `read:libkernel.sprx@11.00#<address>`. This is a new kind of anchor, which needs a decision:
   a disassembly reading as the source of a fact, or a measurement in orbdata.
5. **Chapter 06.** `sysarch` (165) is needed in the personality from the first process with TLS.
6. **ADR-011.** No new changes in the FreeBSD tree.
7. **Generator (op-bmr.6).** The names `dynlib_*` do not collide with native ones, so the probes are readable
   (`syscall:orbis:dynlib_dlsym`). The prefix `orbis_` applies only to collisions.

## Steps on the Legion

`ACCEL=kvm python3 tests/orbis/run.py`. Requires orbsdk from `build/` (toolchain, `orbis-elf.py`)
or a previously built `dynlib/`.

## Time

About 3 hours against a limit of 7 days.
