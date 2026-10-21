# S05: initialization of libkernel and libc on PS4 11.00

Spike `op-5ry.9`. Date: 2026-10-18. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`,
branch `spike/s05` from `27d2eb0`.

Markers:

- **MEASURED**: a run in the VM (prototype on the branch) or a measurement of orbdata/orbsdk;
- **READ**: local disassembly of `libkernel.sprx` and `libSceLibcInternal.sprx` 11.00;
- **ASSUMED**: a conclusion that has not been checked.

Addresses are virtual addresses of the given library and serve only as references. The description
is in our own words, without code or Sony bytes. The syscall number classes come from S06
(`docs/research/s06-syscalls-orbis.md`).

## Summary

**The real libkernel 11.00 runs the whole initialization in the VM and calls the homebrew `main`
(MEASURED).** An empty orbsdk program (`int main(void) { return 7; }`) ends with exit code **7**.
The prototype is only on the branch `spike/s05`.

Run (MEASURED, DTrace on `syscall:orbis`):

- **838 calls**, including **43 different numbers**;
- **17 sysctls**, of which 5 by name: `kern.smp.cpus`, `kern.proc.ptc`, `kern.sched.cpusetsize`,
  `machdep.tsc_freq`, `vm.ps4dev.trcmem_total`;
- **44 opens of files and devices**, 16 different paths;
- **27 modules** from `/system/common/lib` that `libSceSysmodule` loads (`sceSysmodulePreloadModuleForLibkernel`);
- 10 modules are loaded by 599: libkernel, `libSceLibcInternal`, `libSceGnmDriver` and their dependencies.

Statically (READ, point 2) the initialization of libkernel alone is 30 steps from the entry to the
jump to `AT_ENTRY`. The map of steps to syscalls, sysctls and files is in the tables of point 2.
libc (`libSceLibcInternal`) has 3 initialization steps before `module_start`.

**Blockers for M3** (without them the process does not reach `main`; each was a critical error in
the VM before I added it):

1. exec loads libkernel and starts at its entry (op-s98.1);
2. 599 also loads the dependencies of libkernel;
3. an import without an export binds to 0, instead of aborting the loading (op-s98.2; new finding:
   `libSceLibcInternal` imports `fork` and 9 other symbols that libkernel does not export);
4. sysctl app info `{1, 14, 35, pid}` and `{1, 14, 41}` in adapter 202 (op-gf6.5);
5. 557/558 `namedobj` (op-gf6.6) and 588 `mname` (op-gf6.8);
6. 0x2000 `MAP_SYSTEM` in 477 and all direct memory from S02: `/dev/dmem0..2`, 586, ioctl
   (op-gf6.7);
7. FreeBSD syscalls called from the first steps: 20, 340, 165, 416, 432, 466, 5, 54
   and the others from point 5.

Calls that returned `ENOSYS`, while libkernel and the libraries went on:

- 587 `get_authinfo` (147×), 532 `regmgr_call` (6×), 610 `budget_get_ptype` (3×);
- 487 `cpuset_getaffinity`, 482 `shm_open`;
- 99 `netcontrol`, 113 `socketex`, 538 `evf_create`;
- 593, 602, 612, 653 `blockpool_open`, 253 `issetugid`.

Missing devices (`/dev/gc`, `/dev/dipsw`, `/dev/notification*`, `/dev/camera`,
`/dev/rng`) also do not stop the start. The libraries print an error and go on.

## 1. Stack and auxv at entry (READ, entry 0x286c8 and function 0x29780)

- The kernel starts the process at the libkernel entry (chapter 04). Registers at entry:
  - `%rdi` = pointer to `argc` on the stack (FreeBSD amd64 convention: `exec_setregs` sets
    `%rdi` to the stack);
  - libkernel zeroes `%rbp` itself.
- The first call is **599**. If it returns an error, libkernel ends the process with a trap `int $0x44`.
  In the VM this gives SIGBUS (MEASURED).
- 0x29780 reads from the stack:
  - `argc` from `ap[0]` and `argv` = `ap + 8`;
  - `envp` = `ap + 8 × (argc + 2)`; it stores it in the global 0x8e420 (`environ`);
  - after the zero that ends `envp` come the auxv pairs. It collects the entries of types 0–23 into
    a table on the stack.
- **It uses only `AT_ENTRY` (9) from auxv.** Zero or missing ends the process (`int $0x44`). It does
  not read other auxv fields (READ: the only read of the table is at 0x299f7). `AT_PAGESZ`/`AT_PAGESIZES`
  are read later by libc and `getpagesize` (S07).
- At the end libkernel zeroes the registers (MMX, AVX, general) and jumps to `AT_ENTRY` with:
  - `%rdi` = the same `ap`;
  - `%rsi` = pointer to the cleanup function 0x2a540 (libkernel's `atexit` procedure).

  This matches the orbsdk crt: the entry gets `rdi = ap`, `rsi = cleanup`.
- **procparam:** `sceKernelGetProcParam` (598) and `sceKernelGetCompiledSdkVersion` (598, SDK version
  into the global 0x617a0) are read by libkernel. libc later uses the procparam fields, through a pointer
  to `_sceLibcParam` (READ `libSceLibcInternal` 0x28210, 0xaf020). orbsdk describes the layout: 0x50 B,
  magic "ORBI", `sdk_version` and the pointers `libc_param`, `mem_param`, `fs_param`.
  The kernel returns in 598 the address of the `PT_SCE_PROCPARAM` of the executable (S04, MEASURED in the VM).

## 2. Order of libkernel steps (READ, 0x286c8 → 0x29780)

Syscall numbers from S06. "Class" is the class from S06. Steps in square brackets are conditional.

| # | Step (address) | Kernel calls | Expected result | Class |
|---|---|---|---|---|
| 1 | entry 0x286d2 | **599** `dynlib_process_needed_and_relocate` | 0; the kernel loads and relocates the dependencies (`libSceLibcInternal`, `libSceGnmDriver`, …) | sony |
| 2 | 0xee40 | **202** sysctl `{CTL_KERN, 37}` (`kern.arandom`), 64 B | exactly 64 B, otherwise `abort` | freebsd |
| 3 | 0x29780: stack, `environ`, auxv | — | `AT_ENTRY` ≠ 0 | — |
| 4 | `sceKernelGetCompiledSdkVersion` (0x1a920) | **598** | procparam of the executable | sony |
| 5 | 0x2f640 | 20 `getpid`, 4 `write` (log) | — | freebsd |
| 6 | 0x2afc0, module list | **592** `dynlib_get_list`, **608** `get_info_ex` | handles in the `DT_INIT` order | sony |
| 7 | `sceKernelGetAppInfo` (0x1e060) | **202** sysctl `{CTL_KERN, KERN_PROC, 35, pid}`, 0x48 B | app info structure into 0x8e488 (bit 0x2 at +4 changes the address hint in `mmap`, S02) | adapter: in FreeBSD 35 is `KERN_PROC_ENV` |
| 8 | `sceKernelTitleWorkaroundIsEnabled` | (sysctl/app info) | — | — |
| 9 | `_malloc_init` (import from libc) | libc calls | — | — |
| 10 | `sceKernelIsInSandbox`, `sceKernelGetFsSandboxRandomWord` | **585** `is_in_sandbox`, **602** `randomized_path` | path `/%s/common/lib/libSceSysmodule.sprx` or `/system/common/lib/libSceSysmodule.sprx` | sony |
| 11 | 0x332c0, loading libSceSysmodule | **594** `dynlib_load_prx`, **591** `dlsym`, 5/6 open/close, 54 ioctl, 588 `mname` | module loaded | sony/freebsd |
| 12 | 0x29b77, `get_module_info_list` | **592**, **608** | — | sony |
| 13 | `_rtld_allocate_tls_for_primary_thread` (0x2b6d0, 0x292b0) | 477 `mmap` (TLS), **165** `sysarch(AMD64_SET_FSBASE)` | TCB under `%fs:0` (S04) | adapter/freebsd |
| 14 | 0x33770 | 340 `sigprocmask`, 416 `sigaction`, 454 `_umtx_op` | signals and the first thread | freebsd/undecided |
| 15 | `call_preloaded_init` (0x2a440) | **591**, **649** `get_obj_member`, **652** | `DT_INIT` and `module_start` of the modules loaded by 599 | sony |
| 16 | 0x1d50 | **596** `dynlib_do_copy_relocations` | 0 | sony |
| 17 | `sceKernelGetProcParam` | **598** | — | sony |
| 18 | `sceKernelSetProcessName`, `scePthreadSelf/SetName/Setprio` | **464** `thr_set_name`, **466** `rtprio_thread` | — | freebsd |
| 19 | `__sys_workaround8849` | **605** | 0 sets the flag 0x71274 | sony |
| 20 | 0x29fe8 | **202** sysctl `{CTL_KERN, KERN_PROC, 41}`, 4 B | 32-bit value (meaning unknown; in FreeBSD 41 is `KERN_PROC_SIGTRAMP` with a pid) | adapter |
| 21 | [sandbox] | **585**, **602** | path `libSceDbgUBSanitizer.sprx` (conditional) | sony |
| 22 | `sceKernelLoadStartModuleForSysmodule` ×2 | **594**, 591, `module_start` | system modules | sony |
| 23 | `sceSysmoduleIsCameraPreloaded` (dlsym, call) | 591 | — | sony |
| 24 | `sceKernelGetDirectMemorySize` | **586**(−1), open `/dev/dmem0..2`, ioctl 0x4008800a, **653** `blockpool_open` (S02) | pool size; an error = `exit(1)` | sony |
| 25 | `sceKernelAvailableDirectMemorySize` | ioctl 0xc0208016 | — | sony |
| 26 | 0x360e0 | **532** `regmgr_call` | — | sony |
| 27 | `sceSysmodulePreloadModuleForLibkernel` (dlsym, call) | 591; modules from sysmodule | — | sony |
| 28 | `sceKernelIsNeoMode`, 0x1e590, 0x1f510 | **587** `get_authinfo` | — | sony |
| 29 | [`sceKernelReserveSystemDirectMemory`] | ioctl 0x4008800a, 0xc010801a | — | sony |
| 30 | jump to `AT_ENTRY` | — | `rdi = ap`, `rsi = 0x2a540` | — |

Sysctls used by the initialization:

| MIB / name | Where | Expected |
|---|---|---|
| `{1, 37}` kern.arandom | step 2 | 64 B |
| `{1, 14, 35, pid}` | step 7 | 0x48 B app info (Sony) |
| `{1, 14, 41}` | step 20 | 4 B (Sony) |
| `vm.ps4dev.trcmem_total`, `vm.ps4dev.trcmem_avail` | dmem initialization (S02) | MIB; absence is not an error |
| `hw.pagesize` | libc, `getpagesize` (S07) | 16384 |
| `vm.budgets.mlock_*`, `kern.dmem.game_budget_limit` | memory exports (S02) | budgets |

Files and devices:

| Path | Step |
|---|---|
| `/system/common/lib/libSceLibcInternal.sprx`, `libSceGnmDriver.sprx` (DT_NEEDED of libkernel), `libkernel.sprx` | 599 |
| `/system/common/lib/libSceSysmodule.sprx` or `/<randomized>/common/lib/…` | 10–11 |
| `/system/common/lib/libSceDbgUBSanitizer.sprx` (conditional) | 21 |
| `/dev/dmem0`, `/dev/dmem1`, `/dev/dmem2` | 24 (S02) |
| `/dev/dipsw` | `EnableDmemAliasing` (S02), not in the initialization |

Libkernel globals set along the way (READ):

- 0x8e420 `environ`;
- 0x617a0 SDK version;
- 0x8e488 app info;
- 0x8e418 module list;
- 0x71274 workaround 8849 flag;
- 0x71278 / 0x7127c start stages;
- 0x5803c / 0x58038 container and dmem fd (S02);
- 0x580b0 blockpool fd.

## 3. Initialization of libc (`libSceLibcInternal.sprx`, READ)

`libSceLibcInternal` is the libc loaded into every process (orbsdk doc-19). 599 loads it as the
DT_NEEDED of libkernel. The homebrew orbsdk has its own static libc (MEASURED: `empty.oelf` needs
only `libkernel.prx`). Step 15 of libkernel runs the initialization:

1. `_init` (address 0) runs the table from 0x145ff8. Entry 0x940 creates the `Atexit` mutex, reads
   procparam (`_sceLibcParam`) and sets the `std::execution` mutexes.
2. Constructors, from the end of the table: 0x4baf0, 0x48130 (locales: `setlocale`, facets), 0x83260
   (main thread attributes and affinity), 0x829f0.
3. `module_start` (third argument of `_init`, S04).

Kernel calls from libc go through libkernel:

- mutexes and `scePthread*` conditions (454 `_umtx_op`);
- affinity (487 `cpuset_getaffinity`);
- procparam (598);
- SDK version (598).

Without `_sceLibcParam` libc does not initialize (orbsdk doc-19).

## 4. Prototype on the branch: real libkernel in the VM

Branch `spike/s05`, not merged into `main`.

Changes in the prototype:

- `imgact_sce.c`: with `debug.sce_exec_libkernel=1` exec loads
  `/system/common/lib/libkernel.sprx` through the S04 loader. It starts at the libkernel entry, and
  in `AT_ENTRY` it gives the entry of the executable; `AT_BASE` = base of libkernel.
- `sce_dynlib*.c`:
  - 599 loads the dependencies of every loaded object;
  - an unbound import binds to 0 and goes to the log.
- Orbis table:
  - FreeBSD (NOPROTO): 3, 20, 121, 232, 240, 331, 340, 416, 431, 432, 433, 454, 455, 464, 466,
    478;
  - Sony stubs (`sce_s05.c`, values ASSUMED): 585 → 0, 605 → 0, 557 → next id,
    558 → 0, 588 → 0;
  - sysctls 35/41 return zeros.
- Taken from `spike/s02` (cherry-pick `ca4d8c1`): `/dev/dmem0..2`, 5, 54, 75, 572, 586, 643
  and the translation of the 477 bits.
- `tests/orbis/run_s05.py`:
  - VM image with the local 11.00 libraries (`IMAGE_EXTRA`, outside the repository);
  - DTrace on all `syscall:orbis`, with `copyinstr` for `open`/`dynlib_load_prx` and sysctl names;
  - successive iterations pass the kernel modules from a FAT disk, so the image is built once.

Run of the iterations (each one stopped at the next missing element):

| Iteration | Where it stopped | What I added |
|---|---|---|
| 1 | 599: `libkernel: cannot bind ZT4ODD2Ts9o` (`Need_sceLibcInternal`) | 599 loads the dependencies of libkernel |
| 2 | 599: `libSceLibcInternal: cannot bind fork` | unbound import → 0 |
| 3 | `getpid` ENOSYS → sysctl app info with pid −1 → `int $0x44` (SIGBUS) | 20, 340 and others from FreeBSD; sysctl 35/41 |
| 4 | 557 ENOSYS → SIGBUS | 557/558 |
| 5 | `mmap(0x880000000, 16 MiB, RW, MAP_ANON \| MAP_SYSTEM)` EINVAL → `mdbg_service(3)` → SIGILL | 0x2000 removed |
| 6 | 588 ENOSYS → SIGILL | 588 |
| 7 | `open` ENOSYS on `/dev/dmem*` → "failed to choose direct memory pool" → `exit(1)` | S02: dmem, 5, 54, 586 |
| 8 | **`main` called, code 7** | — |

Order from the last run (MEASURED; summary, full log in `obj/s05-r4/s05.txt`):

1. 599 → sysctl `kern.arandom` (64 B) → 598 → 340 → 592 → 608 ×10;
2. 20 + sysctl `{1, 14, 35, pid}` ×2 → 598, 610, 532, 587;
3. 557 + `mmap(0x880000000, 16 MiB, MAP_SYSTEM)` + 588 (libc heap in system memory);
4. 585 → sysctl `kern.smp.cpus` and `{6, 7}` `hw.pagesize` → 432 `thr_self` → `mmap` of the stack
   (16 KiB) → 466 → 165 `sysarch` (fsbase) → 416 → 340 ×3;
5. 591 `module_start` for each module (ESRCH, no effect), sysctl `kern.proc.ptc` (ENOENT),
   `open /dev/console`;
6. 557 ×12 (libc mutexes) → sysctl `kern.sched.cpusetsize` → 487;
7. `open /dev/gc` (ENOENT) and ioctl `/dev/gc` (`Gnm Initialize() error:0`), that is
   `libSceGnmDriver`, DT_NEEDED of libkernel;
8. sysctl `vm.ps4dev.trcmem_total` (ENOENT) → 586(−1) → open `/dev/dmem0..2` → ioctl 0x4008800a
   → 653 (ENOSYS, "failed to initialize blockpool");
9. ioctl 0xc0288001 (allocation) → `mmap(0xfe0000000, 64 KiB, prot 0x13, …)` + 588 + `mprotect`
   (0x10, GPU-R);
10. 594 `libSceSysmodule.sprx`, then 26 preloaded modules. Each opens `/dev/dipsw`; some
    open `/app0/sce_discmap*.plt`, `/dev/notification0/1`, `/dev/camera`, `/dev/rng`;
    `libSceNpCommon` needs `libSceDipsw` (missing from the `common/lib` dump);
11. orbsdk crt: `/data/*-env.txt`;
12. `main` → `_exit(7)`.

## 5. List for the kernel (M2/M3 checklist)

What the kernel must provide for the original libkernel with libc to reach `main`. Classes from S06.
✔ marks an element that is already on `main`.

| # | Element | Class | Bead |
|---|---|---|---|
| 1 | exec: libkernel from `/system/common/lib`, start at its entry, `AT_ENTRY`, `AT_BASE`, `rdi` = stack | personality | op-s98.1 |
| 2 | 599: dependencies of all objects, including libkernel (`libSceLibcInternal`, `libSceGnmDriver` + their dependencies, 10 modules) | sony | op-s98.2 |
| 3 | Binding of an import without an export: console behaviour unknown (prototype: 0) | sony | **new** (S04 continues) |
| 4 | 592, 608, 598, 591, 649, 594, 596 (dynlib from S04) | sony | ✔ S04 / op-s98.2 |
| 5 | 202: `kern.arandom` 64 B, `hw.pagesize`, `{1, 14, 35, pid}` app info 0x48 B, `{1, 14, 41}` 4 B, `kern.smp.cpus`, `kern.sched.cpusetsize`, `machdep.tsc_freq`, `kern.proc.ptc`, `vm.ps4dev.trcmem_*` | adapter | op-gf6.5 (35), **new** (41, ptc, trcmem) |
| 6 | 557/558 | sony | op-gf6.6 |
| 7 | 588 `mname` | sony | op-gf6.8 |
| 8 | 477 with `MAP_SYSTEM`, GPU `prot`, dmem; 73/74; 586; `/dev/dmem0..2`; ioctl S02 | adapter/sony | op-gf6.7 |
| 9 | 653 `blockpool_open` (without it libkernel writes an error and goes on) | sony | op-gf6.8 |
| 10 | FreeBSD: 3, 4, 5, 6, 20, 54, 121, 165, 232, 240, 331, 340, 416, 431, 432, 433, 454, 455, 464, 466, 478 | freebsd | **new** (M3.1: table from S06) |
| 11 | 585 `is_in_sandbox` (0), 605 `workaround8849` (0) | sony | **new** |
| 12 | 587, 610 (authinfo, ptype) | sony | op-gf6.5 |
| 13 | 532 `regmgr_call`, 612, 593, 602 | sony | **new** (M3 services) |
| 14 | 487 `cpuset_getaffinity`, 482 `shm_open` (COMPAT12), 253 `issetugid` | freebsd | **new** (together with 10) |
| 15 | Devices whose absence does not block: `/dev/gc` (M5), `/dev/dipsw`, `/dev/notification0/1`, `/dev/camera`, `/dev/rng`, `/dev/console` | — | **new** (`dipsw` + `console` for M3) |
| 16 | Files: `/app0/sce_discmap*.plt` (mounting `/app0`) | — | op-gf6.3 |

## 6. Experiments on the console

`s05_init_values.c` (E1; builds with the ps4-abi rules, MEASURED 12 184 B). The payload runs after
initialization, so it asks the same questions again:

- V1: `kern.arandom` 64 B;
- V2: app info `{1, 14, 35, pid}` (0x48 B, raw);
- V3: `{1, 14, 41}`;
- V4: process auxv through `{1, 14, 36, pid}`;
- V5: 598, procparam (10 qwords), SDK version;
- V6: 585, 602, 586(−1), 612, 605.

## 7. Open questions

1. The content of app info (35) and the values of `{1, 14, 41}` (E1 V2, V3).
2. How the console binds an import without an export (`fork` in `libSceLibcInternal`; libkernel does
   not export it). The prototype binds it to 0.
3. Which modules `sceSysmodulePreloadModuleForLibkernel` loads.
4. Whether `libSceGnmDriver` (DT_NEEDED of libkernel) is loaded in every process, and with which
   dependencies.

## Steps on the Legion

`ACCEL=kvm python3 tests/orbis/run_s05.py --exe <empty.oelf>` (only the `spike/s05` branch; libraries
from the local 11.00 dump, never in the repository).

## Time

About 5 hours (static 1.5 h, prototype and 10 VM runs 3.5 h) against a limit of 4 days.
