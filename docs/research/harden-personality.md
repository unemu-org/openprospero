# Hardening: personality skeleton (op-5xv.6)

Line-by-line review of the code from `main` @ `3bbc86f`. Date: 2026-10-18. Branch `harden/personality`.

Scope:

- `kernel/sys/compat/orbis/*`: sysvec, `syscalls.master`, generated files, adapters 477, 73, 74
  and 202;
- `kernel/sys/compat/sce/*` without `sce_dynlib*` (that is op-s98.1): `imgact_sce.c`, `sce_vm.c`,
  `sce_event.c`, `sce_mdbg.c` (601), `sce_dbg.c` (DTrace and sysctl provider);
- `kernel/sys/modules/*`.

Prototype code of S02/S05 from the spike branches is not included.

Exception to the scope: fix F2 needs a reference counter in `struct sce_proc`. That structure
lives in `sce_dynlib.{c,h}`. The change there is 40 lines: `sce_proc_hold`, `sce_proc_release`
and `sce_proc_free`, which now only detaches. I did not review the rest of `sce_dynlib*`.

## Summary

- **18 findings:** 5 bug, 5 ABI risk, 3 FreeBSD-style, 1 dead code, 4 test gap.
- **9 fixed, 9 won't fix** with a justification.
- **VM:** `tests/orbis/run.py` gives **39/39** (MEASURED, QEMU TCG): 34 existing and 5 new.
  The new checks are also in the images: 3 in `events.c` and 1 in `pages.c`. The DTrace probes
  (`systrace`, `orbis:::nosys`, `sce:::mdbg-out-text`) pass.
- **`sce_event`:** slot −12 stays, plus folding the filter into the upper byte of the ident, with
  a proof of injectivity (point 3) and with rejection of idents outside the proof. I do not
  propose a hook in `kern_event.c`.

## 1. Findings

Line numbers from `main` @ `3bbc86f`.

| # | File:line | Weight | Finding | Fix |
|---|---|---|---|---|
| F1 | `sce/imgact_sce.c:100–114` | bug | Exec of a Sony image from a native process that fails after `exec_new_vmspace` (bad `e_entry`, loader error, `exec_map_stack`) leaves `p_emuldata` with a new table. The process dies with the old sysvec, whose `sv_onexit` does not free the table: a leak of `sce_proc` on each such attempt | **fixed**: `sce_proc_free(imgp->proc)` on every error path after `sce_proc_get`. Test: `badentry` ×10, `vmstat -m` for `sce_dynlib` unchanged; message `outside the text segment` |
| F2 | `sce/sce_dbg.c:67–83` | bug | `kern.sce.dynlib_maps` takes `p_emuldata` under `PROC_LOCK`, releases the lock and then reads the table. `_PHOLD` protects against exit (exit waits for `p_lock` after `P_WEXIT`), but not against exec: `sv_onexec_old` → `sce_proc_free` may free the table under the reader (use-after-free). Today reachable only with an exec of a Sony image from a Sony process (59 is not yet in the table), but `sce_proc_free` is also called from exit | **fixed**: reference counter in `sce_proc` (`sce_proc_hold` under `PROC_LOCK`, `sce_proc_release`); `sce_proc_free` only detaches. Test: 200 sysctl reads in parallel with 20 Sony processes |
| F3 | `sce/imgact_sce.c:143`, `orbis/orbis_sysvec.c:165–170`, `sce/sce_event.c:356–362` | bug | `kldunload orbis` with a live Sony process frees the sysvec, static `sysent` entries and `filterops`, which the process still points to (panic on the next syscall). `kqueue_del_filteropts` returns `EBUSY` with live knotes, but `SYSUNINIT` ignores the result | **fixed**: own `modevent` instead of `EXEC_SET`. `MOD_QUIESCE`/`MOD_UNLOAD` return `EBUSY` when any process (including a zombie) has the Sony sysvec. `sce_event_unload()` releases the slot or returns `EBUSY`. Test: `kldunload orbis` with `spin` → `Device busy`; after `pkill` → 0; `kldload` works again |
| F4 | `sce/sce_event.c:227` | bug | `bt.sec * 1000000000` for a huge `sec` overflows `int64_t` (UB in C, in practice wraps to a negative or small timeout) | **fixed**: `sec < 0` or `sec ≥ INT64_MAX/10^9` → event `EV_ERROR` `EINVAL`. Test: `events.c`, timer 2^63−1 s |
| F5 | `sce/sce_event.c:204–235` | bug | `sce_fold()` is not injective for idents with a non-zero upper byte. Two Sony knotes could share one host knote (point 3) | **fixed**: filters raised by the kernel accept only idents with an upper byte of 0; −15 accepts only idents that are a `int32` sign extension. Others → `EV_ERROR` `EINVAL`. Tests: `events.c` (2 cases) |
| F6 | `sce/sce_vm.c:174–175` | ABI risk | `hw.pagesize` with a buffer and without a length pointer returns 0 without copying. `userland_sysctl` treats it as a 0 B buffer and returns `ENOMEM` | **fixed**: `ENOMEM` when `old != NULL`. Test: `pages.c` |
| F7 | `orbis/orbis_sysvec.c` (no `sv_onfork`) | ABI risk | `fork` does not copy `p_emuldata`: the child of a Sony process gets an empty dynlib table. Unreachable today, because 2, 66 and 251 are not in the Orbis table | **won't fix** for now: when 2/66/251 are connected, the adapter must copy or recreate the table (proposal for the bead) |
| F8 | `orbis/orbis_sysvec.c:83` | ABI risk | `cpu_fetch_syscall_args` handles indirect 0 (`syscall`) and 198 (`__syscall`): the number in `%rdi`. For Orbis this is FreeBSD 9 behaviour; whether the console has 198 is unknown (S06 does not see it) | **won't fix**: consistent with FreeBSD 9/11; entry for the S06 table |
| F9 | `sce/sce_event.c:223–226` | ABI risk | A `copyin` error on `bintime` (bad pointer in `data` with −15) aborts the whole call with `EFAULT`, instead of giving `EV_ERROR` for one change | **won't fix**: console behaviour unknown; experiment S03 E1 may add it |
| F10 | `sce/sce_event.c:175` | ABI risk | `sce_event_post()` reads `p_emuldata` without a lock and without a reference. Today only the test sysctl calls it, for its own process. A future `gc`/`dce` (called from another process's context) needs a reference | **won't fix** in this task; the `sce_proc_hold`/`release` API from F2 makes it possible. The requirement goes into a comment in `sce_event.h` at `gc` (op-gf6, M5) |
| F11 | `sce/sce_dbg.c:6–18, 42–43, 48–49, 61, 91–94`; `sce/sce_event.c:309, 341`; `sce/sce_event.h:19–21, 32` | FreeBSD-style | Lines longer than 80 columns (style(9)) | **fixed** |
| F12 | `orbis/syscalls.conf:1` | FreeBSD-style | The comment refers to a "Makefile" that does not exist; the tables are generated by `tools/build/sysent.sh` | **fixed** |
| F13 | `orbis/orbis_sysvec.c:172` | FreeBSD-style | The comment about `EXEC_SET` is outdated after F3 | **fixed** |
| F14 | `sce/sce_event.c:318–339` | dead code | `debug.sce_event_post` is a test hook in a production module (ADR-010). Only `events.c` uses it | **won't fix**: the only way to test filters −13/−14 until `gc`/`dce` exists; root only, Sony process only, on itself. Remove with `gc` (M5) |
| F15 | `sce/sce_mdbg.c:82` | test gap | 601 op 7 prints the process text with `printf` without a limit (console flood) | **won't fix**: deliberate mirror of the console klog (S04/F3). `sce_unsupported` has a limit, text lines do not |
| F16 | `sce/sce_vm.c` (`hw.pagesizes`) | test gap | `hw.pagesizes` still reports 4 KiB (S07, `status = partial`) | **won't fix** here: separate S07 item |
| F17 | `sce/sce_vm.c:65–70` | test gap | Sony 477 bits (0x80, 0x100, 0x2000, 0x200000, 0x400000, `prot` 0x10/0x20) return `EINVAL` | **won't fix** here: the implementation is op-gf6.7 (S02) |
| F18 | `sce/sce_event.c:348` | test gap | ADR-011: `kqueue_add_filteropts(EVFILT_SENDFILE)` takes a FreeBSD table slot. This is not a patch, so it is not in the register from chapter 02, but it is a dependency on the internal layout of `kern_event.c` (slot −12 free in stable/15) | **won't fix** in code: I added a log for a taken slot (it was already there) and a proposal for an entry in the ADR-011 register (point 4) |

Checked with no findings:

- **UNIMPL slots:** every `nosys` entry from the generator becomes a static `orbis_nosys` (`ENOSYS`,
  log with a limit, `orbis:::nosys`). Numbers outside the table go the same way through
  `orbis_fetch_syscall_args`. SIGSYS is disabled. Tests F3 (650, 5000).
- **477/73/74:** length overflows (`len + pageoff`, `roundup2`) are caught by `size < len`; addresses
  outside user space are rejected by `kern_mmap`/`kern_munmap`/`kern_mprotect`.
- **601:** `copyinstr` limited by `SCE_MDBG_LINE_MAX`, terminator on `ENAMETOOLONG`.
- **`orbis_copyout_auxargs`:** the length of `AT_PAGESIZES` is limited by `pagesizeslen`.
- **Generated tables** match `syscalls.master` (`tools/build/sysent.sh` gives no differences).
- **Modules:** `systrace_orbis` depends on `orbis` and `systrace` (S17); `kldunload systrace_orbis`
  works before `orbis`.

## 2. `p_emuldata`: fork, exec, exit

| Moment | What happens | State after the fixes |
|---|---|---|
| exec of a Sony image | `exec_new_vmspace` → old `sv_onexec_old` (Orbis: `sce_proc_free`), then `sce_proc_get` creates a new table | an error after `sce_proc_get` frees it (F1) |
| exec of a native image from a Sony process | `orbis_onexec_old` → `sce_proc_free` | unchanged |
| exit | `P_WEXIT`, waiting for `p_lock`, `sv_onexit` → `sce_proc_free` (knotes `knlist_clear`) | a reader holding a reference frees last (F2) |
| fork | the child's `p_emuldata` is NULL (field outside `p_startcopy`, structure from an empty zone entry) | F7: to do with 2/66/251 |
| kldunload | refused with live Sony processes and knotes in the slot | F3 |

## 3. `sce_event`: folding the filter into the ident (ADR-011)

The host ident is `ident ^ (t << 56)`, where `t = ~filter & 0xff`:

| Sony filter | t |
|---|---|
| −13 | 12 |
| −14 | 13 |
| −15 | 14 |
| −20 | 19 |
| −23 | 22 |

The t values are different for different filters.

**Thesis:** after the validation from F5, different pairs (Sony filter, ident) give different pairs
(host filter, host ident) in one kqueue.

**Proof.**

1. Filters raised by the kernel (−13, −14, −20, −23) go to one host filter (−12).
   Validation forces `ident >> 56 == 0`. Then the upper byte of the host ident is exactly t, and the
   lower 56 bits are the Sony ident. The host ident therefore determines t, and t determines the Sony
   filter; the lower bits determine the ident. The mapping is injective.
2. −15 goes to `EVFILT_TIMER` (−7), together with the native −7 timers of the process. Validation
   forces the ident to be a `int32` sign extension: the upper 33 bits all zeros or all ones, that is
   an upper byte of 0x00 or 0xff. After folding, the upper byte is 0x0e or 0xf1.
   - Two different −15 idents give different host idents (XOR with the same constant).
   - A collision with a native −7 would need a −7 timer with an upper byte of 0x0e/0xf1 and the same
     lower bits. libkernel does not create such timers: `sceKernelAddTimerEvent` passes an `int`
     through `movslq`, so the −7 ident has an upper byte of 0x00 or 0xff (READ S03, 0x1af10).
   - A collision is possible only if a Sony process calls raw 363 with −7 and such an ident.
     It then harms only itself, in its own kqueue.
3. FreeBSD filters −1…−11 pass unchanged and unfolded, so they do not share a knote with anything
   above.

**Why validation takes nothing away from the console:** the idents used by Sony fit the proof
(READ, S03).

- GNM: ident = event id, small numbers.
- VideoOut: `type << 48 | port << 40`, types ≤ 0x60, so bits 48–54.
- GPU exception: 0.
- cpumode and HR timer: `int`.

**Recommendation:** stay with slot −12 and folding with validation. A hook in `kern_event.c` (a larger
`EVFILT_SYSCOUNT` or a filter table per `sysentvec`) is not needed for PS4. Return to it if:

- Prospero (S13/M4) brings in more filters than one slot,
- or if FreeBSD registers `EVFILT_SENDFILE`.

The module init then prints an error, and device filters return `EINVAL`.

## 4. Proposals (for beads, no changes in `docs/architecture/`)

1. ADR-011 register in chapter 02: entry "slot `EVFILT_SENDFILE` (−12) taken by
   `kqueue_add_filteropts`; no patch; depends on stable/15 not registering it".
2. When connecting `fork`/`vfork`/`rfork` (2/66/251): copy or recreate `sce_proc` in the child (F7).
3. `gc`/`dce` (M5): `sce_event_post` with a `sce_proc_hold` reference and removal of
   `debug.sce_event_post` (F10, F14).
4. Console experiment: `copyin` error with −15 — `EFAULT` for the whole call or `EV_ERROR` (F9).

## 5. Tests (MEASURED)

`tests/orbis/run.py` (QEMU TCG, kernel from the branch): **39/39**.

New in `run.py`:

1. `imgact_sce refuses an entry outside the text segment`;
2. `a refused Sony exec from a native shell frees its table (no sce_dynlib leak)`;
3. `kern.sce.dynlib_maps while Sony processes come and go`;
4. `kldunload orbis refused while a Sony process runs`;
5. `kldunload orbis succeeds once no Sony process is left, and it loads again` (from 2026-10-19, when
   `orbis.ko` loads at boot: `kldunload of the boot-loaded orbis succeeds once no Sony
   process is left` and `orbis loads again and runs the syscalls image`, op-s98.13).

New in the images:

- `events.c`: ident −14 with a non-zero upper byte, ident −15 outside `int32`, timer 2^63−1 s;
- `pages.c`: `hw.pagesize` with a buffer without a length → `ENOMEM`.

`build.py` does `badentry` from the `syscalls` image with `e_entry = 0`.

## Steps on the Legion

`ACCEL=kvm python3 tests/orbis/run.py`.

## Time

About 3 hours.
