# S07: 16 KiB page on FreeBSD amd64

Spike `op-5ry.11`. Date: 2026-10-17. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`, branch `spike/s07` from `2f5036d`.

Labels:

- **MEASURED**: console or measured data;
- **READ**: disassembly of libkernel 11.00 or sources;
- **ASSUMED**: conclusion.

Addresses refer to `libkernel.sprx` 11.00. The disassembly reading was done locally by a research agent; there is no code or Sony bytes here.

## Result in brief

**16 KiB only in `sys/compat`: yes.** No hook in `vm` and no new patch to the FreeBSD tree is needed.

- The kernel's `PAGE_SIZE` stays 4 KiB. The personality applies in syscalls the same rules that FreeBSD applies for its own page, only with a 16 KiB page (`kernel/sys/compat/sce/sce_vm.c`, 125 lines of code).
- Everything this requires, `vm` of FreeBSD already has: `MAP_ALIGNED(n)` for an aligned address allocation, `VMFS_ALIGNED_SPACE` for the loader, `kern_mmap`/`kern_munmap`/`kern_mprotect` with any range aligned to 4 KiB. The own image activator (`imgact_sce`) and our own auxv writing give `AT_PAGESZ`.
- **The premise of the spike is outdated.** `sv_pagesize` does not exist in `stable/15`. Pages are not set per ABI in `sysentvec`; they are set in the places through which the process sees them.
- **Sony code takes the page size from the sysctl `hw.pagesize`** (READ: `getpagesize` in libkernel; the auxv path looks dead). The console printed 16384 (MEASURED, klog orbis-porting-kit). The personality answers 16384 through the adapter of syscall 202.
- **libkernel wrappers align nothing for the kernel.** `mmap`, `munmap`, `mprotect` and `mtypeprotect` pass unchanged (READ). That is why the kernel (in our case the personality) must apply the 16 KiB rules.
- `mprotect` on a fragment of a 16 KiB page **extends the range to the whole page and returns no error**: orbsdk doc-8 measured a write at +8K that got a fault after `mprotect(+4K…+8K)` (MEASURED). This is the FreeBSD rule with a 16 KiB page, not `EINVAL`. The prototype does the same. The working assumption of the coordinator ("EINVAL for munmap/mprotect on half a page") therefore contradicts the measurement: `EINVAL` gives only `MAP_FIXED` with an address not aligned to 16 KiB (FreeBSD rule).

## 1. How stable/15 handles the page size

Checked with `grep` over `sys/`:

| Place | Behaviour | Per ABI? |
|---|---|---|
| `sv_pagesize` | **does not exist** in `struct sysentvec` (stable/15) | — |
| `AT_PAGESZ` | `imgact_elf.c:1453` `elf_auxargs->pagesz = PAGE_SIZE`; written by `sv_copyout_auxargs` | yes, through own activator and auxargs |
| `AT_PAGESIZES` | `kern_exec.c:1844` copies the global `pagesizes[]` onto the stack; pointer in auxv | yes, through overwriting the table in `sv_copyout_auxargs` |
| `hw.pagesize` | `kern_mib.c:177` `SYSCTL_INT … PAGE_SIZE`, global constant | no; an `__sysctl` adapter in the personality is needed |
| `hw.pagesizes` | `kern_mib.c:258`, global (with a 32-bit variant) | no (the prototype does not change it) |
| `kern_mmap` | `pageoff` from `pos & PAGE_MASK`; length rounded up; `MAP_FIXED` with a mismatched offset → `EINVAL`; `MAP_ALIGNED(n)` with `n ≥ PAGE_SHIFT` | the adapter computes the same for 16 KiB and calls `kern_mmap` with a range aligned to 16 KiB |
| `kern_munmap`, `kern_mprotect` | address rounded down, end rounded up to `PAGE_SIZE`; no `EINVAL` for lack of alignment | the adapter does the same for 16 KiB |
| `imgact_elf` | `maxsalign` and ASLR from `pagesizes[]` | not applicable; Sony images are loaded by `imgact_sce`/`sce_dynlib` |

What a per-ABI page size gives "for free": nothing, because the mechanism does not exist. What only the personality gives: everything the process sees (auxv, sysctl, results and errors of memory syscalls).

What the personality does not change and what is invisible:

- The internal 4 KiB granularity: faults, stack growth, the shared 4 KiB page at the top of the address space.
- Mappings created by the kernel outside the personality's syscalls: the stack from `exec_map_stack`, the shared page.

The process does not get an address to them that it could interpret differently (ASSUMED; the stack and shared-page ranges are aligned to 4 KiB, but the Sony process does not unmap them).

## 2. What Sony code expects

Details and addresses are in the agent's report (summary below).

- **`getpagesize`** (`k+AXqu2-eBc`, 0xfbd0, READ) does the same as the FreeBSD algorithm:
  1. returns the remembered value, if there is one;
  2. otherwise calls `_elf_aux_info(AT_PAGESZ)`;
  3. otherwise calls **sysctl {6, 7}** (202).

  No one in libkernel writes the auxv pointer that `_elf_aux_info` (0x8e460) reads. The auxv path is therefore dead, and the sysctl works (READ from the lack of a writer; ASSUMED that nothing outside the text sets it).
- `sysconf(_SC_PAGESIZE)` calls `getpagesize`; `_SC_THREAD_STACK_MIN` is the constant 0x4000. Threads reject a stack < 16 KiB (READ; MEASURED in orbsdk doc-8).
- rtld in libkernel itself uses the masks 0x3fff when reserving and mapping its own memory (READ).
- **Wrappers without checks:** `mmap`, `munmap`, `mprotect`, `sceKernelMmap/Munmap/Mprotect`, `sceKernelMtypeprotect` (READ).
- **Wrappers with checks (they reject with 0x80020016):** `MapFlexibleMemory`, `MapNamedFlexibleMemory`, `ReleaseFlexibleMemory`, `MapDirectMemory`, `ReserveVirtualRange`, `MapSanitizerShadowMemory`. They check the length, and most also the address. `MapFlexibleMemory` does not check the address. `ReserveVirtualRange` passes length 0 (READ).
- **Flags and Sony protection in 477** (READ; names in quotes are community conventions):
  - 0x80 "NO_OVERWRITE";
  - 0x100 "VOID" (with fd −1, without `MAP_ANON`);
  - **0x2000 "SYSTEM" (collides with FreeBSD's `MAP_GUARD`)**;
  - 0x200000;
  - 0x400000 "NO_COALESCE";
  - protection 0x10 and 0x20 (GPU);
  - `MAP_ALIGNED(≥14)` with `ReserveVirtualRange` and `MapDirectMemory`;
  - `MAP_ANON` without `SHARED` and without `PRIVATE` from the flexible memory wrappers.
- **Sony images** (READ, all 413 modules of `/system/common/lib` 11.00):
  - every `PT_LOAD` (826) and `PT_SCE_RELRO` (413) has `p_align = 0x4000` and `vaddr` and offset aligned to 16 KiB;
  - no segment shares a 16 KiB page with another;
  - `p_memsz` is almost never a multiple of 16 KiB, and the next segment starts exactly at the rounding up;
  - the message "rtld: segment #2 … is not page aligned" (doc-9, MEASURED) shows that the console loader requires 16 KiB (ASSUMED: kernel).
- **unemups4** (READ): aligns only the "anywhere" allocation, unmap works in 4 KiB, mprotect enforces nothing, `sysconf` returns 4096, and auxv is empty. It is not usable as an oracle for 16 KiB.

## 3. Prototype

`kernel/sys/compat/sce/sce_vm.c` (125 lines of code):

- **477 `orbis_mmap`:**
  - `len == 0` → `EINVAL`;
  - without `SHARED`/`PRIVATE` → `PRIVATE`;
  - `pageoff = pos & 0x3fff`, length rounded to 16 KiB;
  - `MAP_FIXED` with the address minus `pageoff` not aligned → `EINVAL`;
  - without `MAP_FIXED` adds `MAP_ALIGNED(14)` (unless the process asked for more), and the hint is rounded up;
  - result + `pageoff`.

  The Sony bits from the list above (including 0x2000) are logged and give `EINVAL` up to S02. They are not passed on with their meaning in FreeBSD.
- **73 `orbis_munmap`, 74 `orbis_mprotect`:** the range extended to whole 16 KiB pages, then `kern_munmap`/`kern_mprotect`. `munmap` with length 0 → `EINVAL` (as in FreeBSD).
- **202 `orbis_sysctl`:** `{CTL_HW, HW_PAGESIZE}` → 16384, the rest through `sys___sysctl`. An assertion checks that the argument structures are the same.
- **auxv:** `imgact_sce` gives `Elf_Auxargs` with `pagesz = 16384`. The personality wraps the native `sv_copyout_auxargs` and overwrites the `AT_PAGESIZES` table with `{16384, 2 MiB, 0}`.
- **Loader S04** (`sce_dynlib.c`): the image range and the protection of segments are counted in 16 KiB pages, and modules are placed at an address aligned to 16 KiB (`VMFS_ALIGNED_SPACE(14)`). Sony images have `p_align` 0x4000 and do not share pages (above), so per-segment protection in 16 KiB pages is unambiguous.

Changes in the FreeBSD tree outside ADR-011: **none**.

### Tests (`tests/orbis/run.py`: 32/32, was 28)

`tests/orbis/images/pages.c` (14 checks, all ok):

- auxv `AT_PAGESZ` = 16384, `AT_PAGESIZES[0]` = 16384, sysctl `hw.pagesize` = 16384;
- 8 × mmap without `MAP_FIXED` gives addresses aligned to 16 KiB;
- mmap(0x1000) maps the whole 16 KiB page (byte 0x3fff can be written);
- `MAP_FIXED` at +0x1000 → `EINVAL`;
- munmap of 4 KiB in the middle removes the whole 16 KiB page (`MAP_FIXED|MAP_EXCL` succeeds there);
- mprotect of 16 bytes and back to RW work;
- length 0 → `EINVAL`;
- `MAP_ANON` without `SHARED`/`PRIVATE` works;
- flag 0x2000 → `EINVAL`.

`pages_mprotect.c`: `mprotect(+0x2000, 0x10, R)`, then a write to byte 0 ends with SIGBUS (exit code 138), so the protection covered the whole 16 KiB page. The console behaved the same in doc-8.

Console experiments also run in the VM through exp-loader:

- `pages16k` gives a klog in the console format (`runs/<data>-pages16k/run.klog`): P1 `value 16384`, P2 `low14 0x0` ×8, P3 `rc 22`, P6 `rc 22` ×2, P7 write of byte 0x3fff succeeds;
- `pages16k_unmap` gets a fault when reading byte 0 after munmap(+0x1000, 0x1000), that is, the whole page was removed.

All 28 earlier checks stay green. One probe name changed, because munmap is now an adapter: `syscall:orbis:orbis_munmap` (op-bmr.6).

## 4. Interaction with the S04 loader

- Sony images have `p_align` 0x4000 and segments aligned to 16 KiB (READ, 413 modules). The loader must: (1) map in whole 16 KiB pages (it does); (2) give modules a base aligned to 16 KiB (it does); (3) reject a segment not aligned to 16 KiB as the console does (it does not do this yet: the message from doc-9 suggests error 0x80aa001a at spawn). This is M2 (op-s98.1).
- The last partial 16 KiB page of a module belongs to it. Nothing else may land there; the loader ensures this by reserving whole pages.

## 5. Console experiments (`tests/experiments/`, `.expected` empty)

- `pages16k.c`:
  - P1: sysctl `hw.pagesize`;
  - P2: alignment of 8 mmaps;
  - P3: unaligned `MAP_FIXED`;
  - P4: munmap of half a page plus mprotect (a weak test: FreeBSD 15 reports no mprotect error on a hole);
  - P5: mprotect of 16 bytes;
  - P6: length 0;
  - P7 (last, may end the run): write of byte 0x3fff after mmap(0x1000).

  In the VM it agrees with the assumptions, and the VM result is saved in the klog format for comparison.
- `pages16k_unmap.c`: munmap(+0x1000, 0x1000), then a read of byte 0. A fault means 16 KiB (VM behaviour); the value 0x5a would mean 4 KiB.
- Further measurements by the agent (described, not implemented):
  - a dump of auxv from our own crt (whether the kernel gives `AT_PAGESZ`);
  - `MAP_ALIGNED(12/13)` (`EINVAL` means the internal `PAGE_SHIFT` is 14);
  - mmap of a file with offset 0x1000;
  - which Sony bits the kernel accepts;
  - `ReserveVirtualRange` with length 0;
  - `MapDirectMemory2` with length 0x1000;
  - `sceKernelGetPhysPageSize` (677).

## 6. Conflicts with the architecture

1. **Chapter 05, Decisions, "The personality aligns the addresses and lengths of mmap/munmap/mprotect to 16 KiB and returns 16384 from getpagesize and the sysctl hw.pagesize. How exactly, S07 establishes".**
   Proposed sentence: "The personality applies in 477, 73 and 74 the FreeBSD rules with a page size of 16 KiB: lengths and ranges extended to whole 16 KiB pages, address allocation aligned to 16 KiB (`MAP_ALIGNED(14)`), `EINVAL` only for an unaligned `MAP_FIXED` and length 0 (mprotect: MEASURED doc-8). `hw.pagesize` = 16384 through adapter 202 (`getpagesize` of libkernel reads it from there), `AT_PAGESZ` = 16384 in auxv. No change in `vm`."
2. **Chapter 05, "getpagesize".** `getpagesize` is a libkernel function in userspace, not a syscall. The contract is the sysctl `{CTL_HW, HW_PAGESIZE}`.
3. **Bead S07, "sv_pagesize".** Such a field does not exist in stable/15; it must be corrected in the description if the bead is cited.
4. **Chapter 05 and S02.** The Sony bits in 477 (0x80, 0x100, 0x2000, 0x200000, 0x400000; protection 0x10/0x20) and the lack of `SHARED`/`PRIVATE` belong to the contract of flexible and direct memory. **0x2000 = "MAP_SYSTEM" collides with `MAP_GUARD`**, so the adapter must translate the bits, not pass them through. The prototype rejects them with a log.
5. **Chapter 04 (loader).** A segment not aligned to 16 KiB should give a spawn error as on the console (0x80aa001a, doc-9), not a mapping.
6. **ADR-011.** No new hooks.

## Steps on the Legion

`ACCEL=kvm python3 tests/orbis/run.py`.

## Time

About 1.5 hours against a limit of 3 days.
