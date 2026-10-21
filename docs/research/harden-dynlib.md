# Hardening: sce_dynlib (prototype S04, op-s98.7)

Line-by-line review of the code from `main` @ `7c24715`. Date: 2026-10-18. Branch `harden/dynlib`. Bead
`op-s98.7` (discovered from `op-s98.1`). This is only the hardening part: the M2 functions are listed in point 3
as gaps, not fixes.

Scope:

- `kernel/sys/compat/sce/sce_dynlib.c`, `sce_dynlib.h`, `sce_dynlib_sys.c`;
- handlers 591, 592, 594, 595, 596, 599, 608, 649, 659 (and 598, which sits in the same file);
- places where other code takes the table lock: `imgact_sce.c` (exec) and `sce_dbg.c`
  (`kern.sce.dynlib_maps`).

I treat the Sony image as hostile input: every offset and size from the headers, from `PT_DYNAMIC` and from
`PT_SCE_DYNLIBDATA` must be checked before the kernel uses it.

## Summary

- **26 findings:** 10 bug, 3 ABI risk, 1 FreeBSD-style (lock order), 1 dead code,
  1 diagnostics, 7 won't fix, 3 reviewed without comments.
- **16 fixed, 7 won't fix** with a justification, 3 unchanged.
- **VM:** `tests/orbis/run.py` gives **56/56** (MEASURED, QEMU TCG): 39 existing and 17 new.
  `dynlib_test` has 10 new checks (bits 15 and 22–30).
- **M2 gaps** (point 3): loading libkernel at exec, DT_NEEDED of exec objects in 599, the policy for
  unresolved imports (op-s98.6), PS5 format (S12), COW file mapping, real unload.

## 1. Findings

Line numbers from `main` @ `7c24715`. Files relative to `kernel/sys/compat/sce/`.

| # | File:line | Weight | Finding | Fix |
|---|---|---|---|---|
| D1 | `sce_dynlib.c:424–432` | bug | `p_offset + p_filesz > va_size` wraps around 2^64: an offset close to 2^64 passes the test. Headers outside `PT_LOAD`/`PT_SCE_RELRO` (`PT_DYNAMIC`, `PT_SCE_DYNLIBDATA`) were not checked at all; only `vn_rdwr` protected them | **fixed**: every header, `p_offset ≤ va_size` and `p_filesz ≤ va_size − p_offset`. Test: `bad/offwrap` (`p_offset = 2^64 − 0x4000`) → `ENOEXEC` |
| D2 | `sce_dynlib.c:433–437` | ABI risk | The 16 KiB rule from S07 was not enforced: `rounddown2` silently widened the segment to the page. The console rejects such images (READ: each of the 413 modules has `vaddr` and offset on a 16 KiB page; ASSUMED from the loader message "not page aligned") | **fixed**: `PT_LOAD`/`PT_SCE_RELRO` with `p_vaddr` or `p_offset` outside a 16 KiB page → `ENOEXEC`. Tests: `bad/misaligned` (exec, 0x405000) and `dynlib/bad/misaligned.prx` (594) |
| D3 | `sce_dynlib.c:424–438` | bug | Overlapping segments were accepted: a later copy overwrote an earlier one, and the protection loop gave the page the protection of the last segment (e.g. text and data on one page) | **fixed**: ranges rounded to 16 KiB must be disjoint. Test: `bad/overlap` |
| D4 | `sce_dynlib.c:510–526` | bug | `PT_TLS`: a second header overwrote the first and took the second index; a `p_align` that is not a power of 2 gave a garbage `tls_offset` in `roundup2` (libkernel computes the same and puts the block at `tp − offset`); `filesz > memsz` and an init image outside the image were not checked (libkernel copies from `tls_init_addr`) | **fixed**: one `PT_TLS`; `filesz ≤ memsz`; alignment a power of 2, at most 16 KiB; block at most 1 GiB (the 608 fields are u32; limits ASSUMED); init image inside the image. Tests: `bad/tlsalign` (0x18), `bad/tls2` |
| D5 | `sce_dynlib.c:511` | bug | The TLS index was taken at parse time, also for an image whose load later failed: gaps in the DTV numbering | **fixed**: the index is given only to the object inserted into the table. Test: no direct one (the number is visible only in 608 of a successful object); indirectly the TLS checks of `dynlib_test` (2–4, 20) |
| D6 | `sce_dynlib.c:527–535` | ABI risk | `PT_SCE_PROCPARAM`/`MODULEPARAM` and `PT_GNU_EH_FRAME` outside the image: 598, 649 and 608 gave libkernel addresses outside the object | **fixed**: the range must lie inside the image (`sce_in_span`), otherwise `ENOEXEC`. Test: no separate image; the same function as in D4 |
| D7 | `sce_dynlib.c:398–402` | ABI risk | 594 did not check `EI_DATA` (exec did it in `imgact_sce`) | **fixed**: only `ELFDATA2LSB` |
| D8 | `sce_dynlib.c:761–762` | bug | Relocation targets were checked against `[0, size)`, but `r_offset` is the image vaddr: for an executable outside vaddr 0, `proc_writemem()` could write below the image, and real targets were rejected. In any object a relocation could patch the text (`proc_writemem` bypasses protection) | **fixed**: the 8 bytes written must lie in one writable `PT_LOAD` or `PT_SCE_RELRO` of that object; otherwise `ENOEXEC` and a log line. Test: `dynlib/bad/textreloc.prx` (first RELA entry → 0x100, text) → `ENOEXEC`, in `dmesg` "relocation at 0x100 outside its writable segments" |
| D9 | `sce_dynlib_sys.c:160–190` | bug | 594 that failed after loading (missing module from DT_NEEDED, rejected relocation) left objects in the table: the next 594 on this path returned the handle of an unrelocated module (a jump into an unbound PLT), and every further 594 failed on it in `relocate_pending` | **fixed**: `sce_dynlib_unload_after()` removes, unmaps and frees everything that this call loaded. Test: after `textreloc.prx`, 592 shows the same number of objects as before, and later 594 work |
| D10 | `sce_dynlib_sys.c:192–211` | bug | 595 only went down to `refs = 1` and logged "unsupported": the module kept a handle valid forever with `ref_count 1`, so a stale handle kept working after `fini` in libkernel | **fixed**: the last 595 retires the object. Handles are not reused (they only grow); 591/592/595/608/649 and search by path and module name do not see it; the next 594 of this file loads a fresh copy with a new handle. The mapping stays (M2), so code bound to the old copy still works. Tests: `dynlib_test` 29 and 30 |
| D11 | `sce_dynlib_sys.c:48–65` | bug | `sce_dynlib_load_path` opened everything and copied it as executable code: a module from a filesystem mounted `noexec` became code (`mmap` with `PROT_EXEC` of such a file is refused), and a device was read like a file | **fixed**: as exec (`exec_check_permissions`), a regular file on a mount without `MNT_NOEXEC`, otherwise `EACCES`. The execute bit is not required (as `dlopen` rtld). Tests: tmpfs `noexec`, `/dev/zero`, a directory → `EACCES` |
| D12 | `sce_dynlib_sys.c:55–57` | bug | Opening a device (tty) could block while the table was locked, and through D14 also fork and exit of the whole system. A FIFO does not block: `fifo_open` rejects an open without a file from the kernel (`EINVAL`, READ and MEASURED) | **fixed**: `FNONBLOCK` and D11. Test: a FIFO fails at once |
| D13 | `imgact_sce.c:94–102` | FreeBSD-style | Exec took the table sx while the image vnode was locked, and 594/599 open modules (vnode locks) under sx: opposite orders. There is no deadlock (the exec table is new, the process is single-threaded), but WITNESS would report it | **fixed**: exec takes sx before relocking the vnode. The kernel has no WITNESS, so checked by reading; exec of Sony images in `run.py` works |
| D14 | `sce_dbg.c:85` | bug | `kern.sce.dynlib_maps` slept on the table sx while holding `allproc_lock`: a 594 reading a slow file stopped every fork and exit behind the reader | **fixed**: `sx_try_slock`; a process still loading is skipped. Test: the check "dynlib_maps while Sony processes come and go" passes |
| D15 | `sce_dynlib.c:259–266` | dead code | `sce_libref` received `is_module`, and both branches of the expression for `version` were the same (ADR-010) | **fixed**: argument removed |
| D16 | `imgact_sce.c:103–110` | diagnostics | A rejected image did not say why (the process got only `Abort trap`) | **fixed**: `imgact_sce: the image cannot be loaded (error N)` on the terminal; the tests use it |
| W1 | `sce_dynlib.c:474–482` | won't fix | Segments are copied with `vn_rdwr(UIO_USERSPACE)` into the process memory while the vnode and sx are locked. If another thread replaced the reservation with a mapping of the same file, a page fault in the copy would reach the locked vnode | **won't fix**: COW file mapping (M2) removes this copy path; it concerns only the process's own (ASSUMED rare) |
| W2 | `sce_dynlib.c:288–289`, `734`, `787` | won't fix | `DT_INIT`/`DT_FINI` and `st_value` are not bounded to the image | **won't fix**: these are only user-space addresses that we give to libkernel or write into the process GOT; the image harms only itself |
| W3 | `sce_dynlib.c:300–307` | won't fix | Tables in DYNLIBDATA at an unaligned offset are read as `Elf64_Sym`/`Elf64_Rela` | **won't fix**: amd64 reads unaligned words, and the kernel is built without SSE; rejecting could break real images (I did not check Sony's alignment) |
| W4 | `sce_dynlib_sys.c:112–117` | won't fix | A module name from DT_NEEDED containing "/" or ".." leaves the search directories | **won't fix**: a process can pass any path to 594 anyway; D11 concerns the final file |
| W5 | `sce_dynlib_sys.c:185–186` | won't fix | When `copyout` of the handle after a successful 594 fails, the reference stays | **won't fix**: the caller's error, the effect is only in its process |
| W6 | `sce_dbg.c:46–51` | won't fix | `sce:::dynlib-map` also fires for objects that D9 later retires (there is no unmap probe) | **won't fix**: the S20 tool; the unmap probe comes with real unload (M2) |
| W7 | `sce_dynlib.h:13–35` | won't fix | `DT_SCE_*` constants that the code does not use (e.g. `HASH`, `FINGERPRINT`) | **won't fix**: they document the format in one place; ADR-010 concerns code paths |
| W8 | `sce_dynlib_sys.c:283–326` | reviewed | 608: stack or heap leak at `copyout` of 0x1a8 bytes? | no comments: buffer with `M_ZERO`, structure without holes (size and offset assertions in `.h`), `name` by `strlcpy` into a zeroed buffer |
| W9 | `sce_dynlib_sys.c:242–266` | reviewed | 592/659: `copyout` under shared sx | no comments: sx allows sleeping, the page fault path does not take `sp->lock` |
| W10 | `sce_dynlib.c:789–790` | reviewed | `R_X86_64_DTPMOD64` to an object without TLS writes 0 | no comments (ASSUMED): libkernel does not reach the DTV for such a module |

Lock order after the fixes (READ): table `sx` → vnode → vm map (`vm_map_*`,
`proc_writemem`); `PROC_LOCK` only without sx (`sce_proc_get`, `sce_proc_hold`); `allproc_lock` → try of
`sx` without sleeping (`sce_dbg.c`). There is no path in the reverse order.

### Second round (independent review, 2026-10-18)

Line numbers from `harden/dynlib` @ `6237df5`. Fixes in commit `6c80d7c`. Tests for S1–S7 are in
`op-s98.8` (a safety filter stopped work on them); the full `tests/orbis/run.py` after the fixes:
56/56 (MEASURED), so the fixes do not break anything that was already checked.

| # | File:line | Weight | Finding | Fix |
|---|---|---|---|---|
| S1 | `sce_dynlib.c:437` | bug | `PT_LOAD`/`PT_SCE_RELRO` with `p_memsz == 0` skipped all checks, and the fill loop read `p_filesz` bytes under `base + p_vaddr`: a write to any user address | **fixed** (no test): `p_filesz > p_memsz` → `ENOEXEC` before skipping the empty segment; every read bounded to `[lo, hi)` |
| S2 | `sce_dynlib_sys.c:194`, `sce_dynlib.c:969` | bug | A failed 594 could leave dangling GOT entries: `relocate_pending` walked the whole list, so an older, unrelocated object (after a failed 599) bound to objects that the rollback later freed | **fixed** (no test): a `pending` flag; a call relocates only its own objects and binds only to its own or already relocated ones; `sce_dynlib_settle()` at the end of 594 and 599; a failed 599 leaves the objects, and 594 returns `ENOEXEC` on their path |
| S3 | `sce_dynlib.c:969` | ABI risk | A retired object that was never bound broke every later 594 (`ENOENT`) | **fixed** (no test): `relocate_pending` skips `unloaded` |
| S4 | `sce_dynlib.c:722–737` | ABI risk | Linear symbol lookup per relocation, under exclusive `sx`: quadratic cost for a hostile image | **fixed** (no test): limits of 128 Ki symbols, 1 Mi RELA, 8192 JMPREL (×4 the maximum of the 413 modules of 11.00, READ), `maybe_yield()` every 1024 relocations; hash `DT_SCE_HASH` in M2 |
| S5 | `sce_dynlib_sys.c:59` | bug | `vn_open` ran the device's `VOP_OPEN` before checking `VREG`/`MNT_NOEXEC` | **fixed** (no test): `namei(LOCKLEAF \| LOCKSHARED)`, the check, then `vn_open_vnode(FREAD)`; the contract of `vn_open_vnode` checked in `vfs_vnops.c` (READ) |
| S6 | `sce_dynlib.c:491–495` | ABI risk | The image reservation was not counted towards `RLIMIT_VMEM`/racct (swap reserve is counted by `vm_map_insert`, READ) | **fixed** (no test): `kern_mmap_racct_check()` before the reservation, as in `vm_mmap_object()` |
| S7 | `sce_dynlib_sys.c` (W4) | bug | A `DT_SCE_NEEDED_MODULE` name with "/" or ".." left the search directories | **fixed** (no test): `ENOENT` and a log entry; W4 is no longer "won't fix" |
| S8 | `tests/orbis/dynlib/main.c:292` | test gap | Check 26 accepted any errno | open in `op-s98.8` |
| S9 | `tests/orbis/dynlib/main.c:288` | test gap | Check 24 did not distinguish the reason for `ENOEXEC` | partly: every `ENOEXEC` now logs its reason (`sce_dynlib_refused`); assertion in `op-s98.8` |
| S10 | `tests/orbis/run.py:207–211` | test gap | The D14 test could not detect the bug (nothing held `sp->lock`) | open in `op-s98.8` |
| S11 | `sce_dynlib.c` (module with `lo != 0`) | bug | Leak of `obj` (`goto out` instead of `out_free`) | **fixed** (no test) |

## 2. Tests (MEASURED)

`tests/orbis/run.py` (QEMU TCG, kernel from the branch after the last commit): **56/56**.

New in `build.py` (`build_hostile`): images made from our own by patching headers,
without any Sony bytes. From `syscalls`: `bad/misaligned`, `bad/overlap`, `bad/offwrap`. From `dynlib_test`:
`bad/tlsalign`, `bad/tls2`. From `testmod.prx`: `dynlib/bad/textreloc.prx`, `dynlib/bad/misaligned.prx`,
`dynlib/bad/strtab.prx`.

New in `run.py` (17):

1. five hostile executables rejected with `ENOEXEC` (one check per image);
2. rejected executables free the table (`vmstat -m`, `sce_dynlib` unchanged);
3. a rejected text relocation is in the log;
4. ten `dynlib_test` checks separately: text relocation `ENOEXEC`; nothing is left after a
   failed 594; unaligned module and strtab outside DYNLIBDATA `ENOEXEC`; FIFO fails at once;
   device, `noexec` and directory `EACCES`; the last 595 retires the handle; a repeated 594 gives a new
   copy, and the old binding works.

Before `dynlib_test`, `run.py` mounts a tmpfs with `noexec` at `/tmp/nx` and makes the FIFO `/tmp/fifo.prx`.

On `main` the checks D2, D4, D8, D10 and D11 do not pass (READ from the code: `misaligned` loads,
`textreloc.prx` patches the text and 594 returns 0, the last 595 leaves `ref_count 1`, `noexec` loads).
I did not run them on `main`.

## 3. M2 gaps (not fixes)

- **exec loads libkernel** (S05): today `AT_BASE` = 0 and libkernel is not in the table.
- **599 and DT_NEEDED of exec objects**: 599 processes only the DT_NEEDED of the executable and what follows
  from it; objects that exec loads itself (libkernel) M2 must cover in the same pass.
- **Policy for unresolved imports** (op-s98.6): today every unresolved import ends 594/599 with
  `ENOENT`.
- **PS5 7.00 format** (S12): a separate loader branch.
- **COW file mapping** instead of copying (also removes W1).
- **Real unload**: unmapping a retired object, reference counts of dependencies, unmap probe
  (W6). Today retired objects count towards `SCE_DYNLIB_MAX_OBJS` (256), so a process that
  loads 256 modules during its life gets `ENOMEM` afterwards.
- Lookup through `DT_SCE_HASH` (today linear) and read-only `RELRO` again after late binding.

## 4. Proposals (for beads, no changes to `docs/architecture/`)

1. Chapter 04 may write the 16 KiB rule for module segments as a loader contract (today it is
   only in S07), and that relocations write only to writable and RELRO segments.
2. It is worth measuring on the console (E-test S04): `EACCES` or another code for 594 with `noexec`, from a
   device and from a directory, and what the console does with the handle after the last 595.

## Steps on Legion

`ACCEL=kvm python3 tests/orbis/run.py`.
