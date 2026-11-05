# 03 — Personality ABI

## Goal

A Sony process gets its own `sysentvec` at `exec`: its own syscall table, its own types, its own
error codes and its own process start layout. The native FreeBSD ABI stays untouched. The
personality is a thin adapter: it translates arguments and results, and the work is done by FreeBSD
code.

## Decisions

- **Syscall table from measured numbers, not from assumptions.** ATL-88 knows 349 syscall numbers
  called by PS4 11.00 libraries (374 for PS5 7.00). The personality table contains exactly the
  numbers that are needed; the rest return `ENOSYS` with a diagnostic entry.
- **A number does not mean FreeBSD semantics.** Sony renumbered some calls: raw `_umtx_op` 454
  returns `ENOSYS`, and only the libkernel export works (orbsdk `abi/orbis_abi.h`). Every number has
  a state in `contracts/`: *FreeBSD-identical* (confirmed by measurement), *adapter* or *Sony-own*.
  ABI-146 from ps4-abi showed that 127 thin wrappers use numbers shared by FreeBSD 9 and 11.
- **Classification of 369 PS4 11.00 numbers (S06 (`op-5ry.10`), table in
  `docs/research/s06-syscalls-orbis.md`):** 215 `freebsd`, 10 `adapter`, 139 `sony`, 5 undecided
  (454 `_umtx_op` and 417, 421–423, where it is not known which `mcontext_t` layout Sony fills). Two
  groups of numbers that Sony used differently from FreeBSD and that **must never** reach native
  `sys_*`: the old COMPAT 4.3BSD slots (99, 101, 102, 113, 114, 125 — Sony networking; 141
  `kqueueex`) and the whole range from 532 up (FreeBSD 10/11 gave 532–550 to other calls, and
  `stable/15` uses a large part from 551 on, e.g. 591 `setcred`, 601 `pdwait`).
- **Contracts and table (op-5xv.2, `docs/research/m1-syscall-table.md`):** each of the 364 classified
  numbers has a record in `contracts/orbis/syscalls.toml` with a fact from orbdata; the 5 undecided
  numbers are on the `undecided` list and have no record. Only `partial` and `implemented` records
  give a live table entry, each with a test `path#name` whose pass is checked by
  `tests/orbis/run.py`; a `missing` record stays `UNIMPL` (`ENOSYS` with a diagnostic entry), so
  adding a record does not change the behavior of a Sony process. A number used by a test as an
  `ENOSYS` probe (`ENOSYS_PROBE_*`) cannot be live. Entries that are `COMPATn` in `stable/15` (15
  numbers, e.g. 188 `stat`) become live as `COMPATn|NOPROTO` only with `compat_set="native"` and the
  `COMPAT_FREEBSDn` option in the effective kernel configuration (without it the macro silently
  gives `nosys`). The contracts check evaluates the effective options for both amd64
  (`OPENPROSPERO`) and arm64 (`OPENPROSPERO_ARM64`). The arm64 configuration explicitly adds
  `COMPAT_FREEBSD10` for 42, 434 and 435; without it these slots silently become `nosys`.
  `NOSTD` entries from modules (`ksem` 400–408, 441; `kmq` 457–462) require
  `requires_module` and `MODULE_DEPEND(orbis, …)`, like the linux layer.
- **libkernel start syscalls (op-gf6.10, `docs/research/m3-start-syscalls.md`):** FreeBSD numbers
  that the real libkernel 11.00 uses at start (3, 20, 121, 240, 253, 331, 340, 416, 431–435, 455,
  464, 466, 478, 482, 487) are live: native `sys_*`, 434/435 through COMPAT10, 482 through COMPAT12,
  and 433 and 464 through adapters only for Sony processes in cases where the PS4 measurement
  differs from FreeBSD. The layout of the structures these calls take is checked by assertions in
  `orbis_start_layout.h`. 454 (`_umtx_op`) has a partial Orbis adapter for libkernel's operation
  family 2–23. It refuses priority-protect mutexes, SET_CEILING and ROBUST (op-mol.21,
  `docs/research/t2-umtx.md`). 417 and 421–423 stay `UNIMPL`.
- **Signal limitation (op-gf6.22, lifted for returning handlers by the 2026-11-01 amendment):** a
  signal handler that returns cannot resume an Orbis process until the Orbis signal frame and 417
  `sigreturn` exist. This is a gap of the whole process with no
  effect on the kernel or other processes, so syscalls that can generate signals are not gated one
  by one; only 37 `kill`, 456 `sigqueue` and signal notification in 461 `kmq_notify` wait for
  op-gf6.22 (see `docs/research/m3-freebsd-class.md`).
- **Two ABIs at once (op-5xv.4, `docs/research/m1-parallel-abi.md`):** an Orbis process and a
  FreeBSD process run in one kernel at the same time, each blocked in a syscall of its own table
  (`ps -o emul`: "Orbis ELF64" and "FreeBSD ELF64"), and the same numbers give the semantics of their
  own ABI (591: `setcred` EINVAL versus dynlib ESRCH; 304: ENOENT versus ENOSYS without a signal). An
  Orbis process does not get SIGSYS for an unknown number (`SV_SIGSYS` disabled). Test:
  `tests/orbis/parallel.sh` in the `orbis` step of `tools/check.sh`. Fork, exec and wait from an
  Orbis process are in `op-s98.9`; the rule for Sony state across them is ADR-013 (amendment
  below).
- **Clock identifiers (op-5xv.7, `docs/research/m1-clocks.md`, PS4 11.00 measurement 2026-10-19):**
  232 and 234 are adapters for Sony processes only. IDs 0–2, 4, 5, 7–14 go to FreeBSD (the same
  clock type as on the console). ID 15 is the time since process start (uptime minus `p_start`; the
  start event, fork or exec, is ASSUMED), because `sceKernelGetProcessTime` counts it that way; in
  `stable/15`, 15 is `CLOCK_PROCESS_CPUTIME_ID`. IDs 16–19 give `EIO` as on the console (libSceRtc
  calls them), 3, 6, 20 and the rest give `EINVAL`. `clock_getres` returns console values (81 ns,
  1 ms, 1 s, 1000 ns). A rejected ID is logged once per process. Timers 235–239 and `sigevent`:
  `op-s98.12`.
- **Privileged calls (op-5xv.8, `docs/research/m1-privileged.md`; jail since op-gf6.24,
  `docs/research/m3-sony-jail.md`, owner decision 2026-10-21):** 18 numbers are `withheld` in the
  contract and cannot become live: `kld*` (304–309, 337, 444), `mount`, `unmount`, `nmount` (21, 22,
  378), `reboot` (55), `swapon` (85), `chroot` (61), `ktrace` (45), `kenv` (390), `setlogin` (50),
  `ptrace` (26). They stay `UNIMPL` (`ENOSYS`); PS4 11.00 also answers `ENOSYS` to `kld*`
  (MEASURED). Setting the time (122, 233, 140) is not withheld, because libSceRtc calls it. **The
  privileges that live calls reach are limited by a FreeBSD jail**, not by a MAC hook and not by
  per-call adapters: `imgact_sce` refuses to exec a Sony image in prison0 (`EPERM`, one log line a
  second), so every Sony process is a jailed process, and the jail (`tools/build/jail.conf`) gives
  `prison_priv_check`, process visibility only inside the jail and sysctl writes only for
  `CTLFLAG_PRISON`. This closed the 202 sysctl-write gap (op-s98.11). 165 `sysarch` keeps its
  adapter (only FSBASE; `I386_SET_IOPERM` `EPERM`) as a contract on the operations, no longer as a
  privilege guard. Step 1b (op-gf6.27) gives the jail a distinct nullfs root and a separate filtered
  devfs (chapter 07): memory, I/O ports and raw disks are hidden. Host file contents remain shared
  and writable until op-gf6.20 (the supervisor's full tree, `/system` read-only) and op-gf6.25
  (title uid). `fork`, `vfork`, `rfork` with personality data: `op-s98.9`. Known gap: a jailed
  process can name a prison0 process in its session as SIGIO owner (`fsetown` checks only the
  session, `pgsigio` has no prison check; fcntl, ioctl and accept inheritance). Jail escapes are
  not a goal now (owner decision 2026-10-21); P4 bead op-gf6.29, details in
  `docs/research/m3-sony-jail.md` section 9.
- **Audit of the remaining FreeBSD records (op-gf6.21, `docs/research/m3-freebsd-class.md`):** the
  audit of the 189 missing freebsd-class records separates number compatibility from compatibility
  of structures, flags and behaviour. 129 records are `partial` with their own guest-test anchor;
  10 of them use COMPAT10/11/14, and the NOSTD records depend on `sem` and `mqueuefs`. The
  assertions in `orbis_freebsd_class_layout.h` freeze the FreeBSD side. Inheriting unmeasured
  fields and Sony extensions stays an explicit assumption; missing adapters and calls without a
  success test stay `UNIMPL`. The rule for making a record live does not change. Kept out with
  reasons: 395 `getfsstat` (COMPAT11 handler sizes its capacity with the wrong struct), 80
  `setgroups` (credential race in `kern_setgroups`), and the signal senders below.
- **FreeBSD 9 lineage.** Orbis descends from the FreeBSD 9 line with backports. Structures from
  before ino64 (`stat`, `dirent`, `kevent` 32 B) are identical in 9 and 11, so `COMPAT_FREEBSD11`
  covers them.
- **ABI recognition at `exec`:** Sony `e_type` (`ET_SCE_EXEC` 0xFE00, `ET_SCE_EXEC_ASLR` 0xFE10,
  `ET_SCE_DYNAMIC` 0xFE18) plus the presence of `PT_SCE_PROCPARAM`. The platform (Orbis or Prospero)
  is told apart by the module format (chapter 14), not by a flag in the configuration. It is
  recognized by the own activator `imgact_sce`, registered through `EXEC_SET`, because `imgact_elf.c`
  rejects Sony `e_type` (S17).
- **The own activator carries everything `imgact_elf` gives for free:** `sv_coredump` (because
  `elf64_coredump` assumes ELF brandinfo) and the UNIMPL slots of the table as `SY_THR_STATIC`, so
  that an unknown number reaches the personality handler and not the native `nosys` (S17).
- **Start stack and auxv (S05 (`op-5ry.9`)):** libkernel gets the address of `argc` in `rdi`, collects
  auxv types 0–23, but uses only `AT_ENTRY` (0 or missing is a trap). Procparam is read through 598,
  not from auxv. To enter the program it jumps with `rdi` = stack pointer and `rsi` = cleanup
  function.
- **Sony sysctl in adapter 202 (S05):** `{CTL_KERN, KERN_PROC, 35, pid}` is application information
  in Sony (0x48 B), and `KERN_PROC_ENV` in FreeBSD; `{CTL_KERN, KERN_PROC, 41}` (4 B) also has a Sony
  meaning. Start also calls by name `kern.proc.ptc`, `vm.ps4dev.trcmem_total` and `machdep.tsc_freq`.
  Adapter 202 translates these names and numbers before the sysctl reaches FreeBSD. State (op-gf6.9,
  `docs/research/m3-sysctl-sony.md`, `sce_sysctl.c`): only for Sony processes, appinfo is a 0x48 B
  blob per process, initially zero and copied across Sony exec (op-mol.70;
  `docs/research/t2-appinfo-id.md`; appId is the first u32),
  read for a visible Sony process (`p_cansee`, otherwise `ESRCH`); `{1,14,41}` gives 4 B of zeros
  (measured); `{1,14,36,pid}` gives the target's 4-byte ProcParam SDK version (op-mol.73, never FreeBSD's AUXV leaf; `docs/research/t2-sdkver-fscleaner.md`); `kern.sdk_version` gives `0x11008001`; `kern.proc.ptc` and `vm.ps4dev.trcmem_*` give
  `ENOENT` with an entry in the log, because their values are not measured; `kern.rng_pseudo`
(op-mol.4; READ: every 11.00 `sceRandomGetRandomNumber` copy, including libSceSsl2's start,
reads 64 bytes by name) gives fresh `arc4random` bytes, at most 64 per read. The metadata of these
  OIDs (`{0,1}`, `{0,2}`, `{0,4}`, description) is consistent with the adapter. Appinfo writes follow
  the system-profile rule below. Other writes through 202 reach FreeBSD's sysctl, which a jailed Sony process may
  use only for `CTLFLAG_PRISON` and `CTLFLAG_ANYBODY` OIDs (op-gf6.24; op-s98.11 closed).
- **Start-path calls without kernel state (op-gf6.11, `docs/research/t1-start-stubs.md`):** 532
  `regmgr_call`, 605 `workaround8849` and 612 `get_proc_type_info` are live for Sony processes
  (`sce_start.c`) and give the answer that sends the 11.00 caller down the path a title without
  that state takes. 532 is the kernel registry (libSceRegMgr, Sysmodule, libc and libkernel call it
  directly). Since op-mol.26 (2026-10-23) its reads answer from the measured registry policy
  (chapter 08); a few unimplemented operations still fail `ENOENT`, every other unsupported one
  fails with an explicit `NOTSUPPORTED` status (`docs/research/t2-regmgr.md`). 605 fails `EINVAL`
  (measured for id 0), which leaves libkernel's workaround flag clear. 612 answers its 16-byte
  `{size 0x10, u32, u32 flags}` with the profile's `proc_type_flags` from the authinfo policy (0
  for titles; `0x20` for the listed system processes, chosen by experiment in op-mol.8) and rejects
  other sizes with `EINVAL` (measured for 0x40). All three are `partial` and provisional; the console questions are in the note. A
  registry with values comes only with measured values or the original registry files.
- **Types as generated code.** Every structure passed through the ABI has `_Static_assert`s in the
  personality header for size, alignment and field offsets. The first set comes from orbsdk
  assertions, measured on the console.
- **Error codes:** FreeBSD errno in the kernel; mapping to `SCE_KERNEL_ERROR_*` codes is done by
  libkernel in userspace (orbatlas decision-17). The kernel does not know Sony codes.

## Elements

On arm64, no Orbis sysentvec is published before XI (M4), so `imgact_sce` returns `ENOEXEC`
(M7a-1). Guest ABI constants `SCE_SUPERPAGE_*` (2 MiB, shift 21), `SCE_TRAP_PROTFLT` (9) and
`SCE_SYSARCH_*` name Sony/x86 values. They are distinct from host machine names; amd64 asserts
that the values match its native definitions. Full XI behaviour stays with M4.

| Element | File | Content |
|---|---|---|
| `orbis_syscalls.master` | `sys/compat/orbis` | Numbers, signatures, link to a fact in orbdata |
| `orbis_sysvec.c` | `sys/compat/orbis` | `sysentvec`, brand, start stack layout, `sv_fixup` |
| `orbis_misc.c` etc. | `sys/compat/orbis` | Adapters for Sony's own syscalls |
| `orbis_types.h` | generated | ABI types with layout assertions |

## Interfaces

- Input: syscall number and arguments in registers according to the FreeBSD amd64 convention
  (`syscall`, number in `rax`, arguments in `rdi, rsi, rdx, r10, r8, r9`). The convention is the same
  as FreeBSD; ps4-abi-console-run confirmed that `syscall` clobbers `r8`, `r9` and `r10`.
- Process start: `sv_fixup` builds the stack and auxv the way Sony's crt expects them. orbsdk measured
  that the entry point of the executable gets `rdi = ap`, `rsi = cleanup` (like `_start` of FreeBSD
  rtld).
- Output: FreeBSD errno in `rax` with the carry flag, as in the native ABI.

## What we do not do

- We do not copy the whole FreeBSD 9 syscall table "just in case".
- We do not fake success for an unknown number.
- We do not map Sony error codes in the kernel.

## Unknowns

- Which numbers have FreeBSD semantics and which have their own: S06 (`op-5ry.10`).

- **2026-10-22, Sony budgets (op-mol.13).**
  - **Where they live.** Budget objects live in a jail-tree OSD domain. Descendant jails share it, and separate jail trees are independent.
  - **What T2 reports.** The system budget 0 and the four process-type limit tables measured on a PS4 11.00 (`tests/experiments/t2_budget.expected`). They are seeded from `runtime/policies/budgets.toml`, and the contracts check them against that console fixture.
  - **Not yet implemented.** Resource enforcement and live usage accounting. Reported system usage is an assumed snapshot.
  - **Membership.** It is process identity in `sce_proc`: fork copies it, and membership set by 571 survives Sony exec (ADR-013 amendment, 2026-10-22). An exec with no assignment takes the authinfo policy default.
  - **Syscalls.**
    - 609 returns the budget id in `rax`.
    - 570 returns the tables, truncated to the requested count. Id -1 gives ESRCH, and ids -2..-5 give the limit tables.
    - 610 and 650 report process types.
    - 571 may only join the inherited budget; other moves get named errors.
    - 568 and 569 (create and delete) return a named EOPNOTSUPP until T3.
  - Research: `docs/research/t2-budgets.md`.

- **2026-10-22, syscall 603 `rdup` (op-mol.29).**
  - **What it does.** `rdup(source_pid, source_fd)` copies an open file from the source process into the caller's lowest free descriptor slot and returns the new descriptor. SysCore and mini-syscore children use it after a shared-VM `rfork` with an empty descriptor table, to get back transports their parent owns before `execve`.
  - **Our rules (provisional, not measured retail policy).** The two processes must be in the same jail and pass `p_candebug`. Capability and resolve-beneath restrictions are kept, CLOEXEC and CLOFORK are cleared, and native errors are passed through.
  - Native FreeBSD 603 stays `pdopenpid`.
  - Research: `docs/research/t2-rdup.md`.

## Amendments

- **2026-10-23, boot-mode sysctls (op-mol.45).** Orbis syscall 202 also supplies `kern.backup_restore_mode`, `kern.init_safe_mode` and `machdep.curr_manumode`.
  - **Reads:** each returns a four-byte integer 0, the normal retail boot. The width and value were measured read-only on a retail 11.00 console (2026-10-24).
  - **MIB numbers:** private to the adapter. Metadata and iteration use the same table.
  - **Writes:** they fail with a logged EOPNOTSUPP until authorization, state ownership, persistence and reboot effects have a clean-room contract.
  - **No new privilege:** no native sysctl and no jail privilege are added.
  - **Why:** ShellCore's DataTransfer initializer needs these names. Without them it latches a safe-mode reboot (S24 r45).

  Research: `docs/research/t2-bootmode.md`.

- **2026-10-24, process suspend and resume (op-mol.47).** These calls let SysCore suspend an application, for example during the reboot ShellCore requests.
  - **Behaviour measured on a retail 11.00 console** (an owned child): 614 and 651 (prepare) validate the target and leave it running. 561 stops all of its threads and 562 continues them. A duplicate suspend, or a resume of a running target, fails with EBUSY. A missing target gives ESRCH.
  - **Implementation:** native all-thread signal stops, without a FreeBSD change. Real process exit events are preserved.
  - **Stop ownership:** each process tracks who owns a stop, under its native process lock, with a generation that survives exec. Native continue, kill and ptrace attach revoke ownership. Cleanup releases only a stop it still owns.
  - **ASSUMED:** authorization (listed system processes, ptype 2) and the overlap policy with native stops. Retail only showed a full-caps caller succeed.

  Research: `docs/research/t2-process-suspend.md`.

- **2026-10-24, file authinfo query 607 (op-mol.51).** Syscall 607 (`get_self_auth_info`) returns the 0x88-byte authinfo of the file at a path. The values come from the existing authinfo policy for the target vnode.
  - **Why it matters:** ShellCore reads the FS sandbox type from byte +0x38 before it launches an application (READ).
  - **Retail (MEASURED):** a read-only run from a GoldHEN payload host got success and an all-zero reply for `/system_ex/app/NPXS20001/eboot.bin`, so the type is 0, as implemented.
  - **OPEN:** whether a privileged ShellCore caller sees non-zero fields.
  - **Refused:** unrelated callers and paths, with logged errors.
  - **S24 r54:** ShellUI launch passes this step.

  Research: `docs/research/t2-fs-sandbox-type.md`.

## Sources

- orbatlas ATL-88, `.research/kernel-interfaces-survey.md`.
- orbsdk `abi/orbis_abi.h`, `runtime/crt/start.S`.
- ps4-abi ABI-146, orbatlas decision-4, decision-17, decision-20.
- **Sony state across fork and exec (2026-10-21, op-s98.9, ADR-013):** replaces the M1 D2 rule
  that `rfork(RFMEM)` is a named error. SysCore spawns with `rfork_thread` flags `0x1030`
  (`RFPROC | RFMEM | RFCFDG`, MEASURED in S24 r15). `sce_proc` is split: address-space state
  (dynlib, TLS, mmap attributes, dmem domain, bpool) moves to a reference-counted `sce_aspace` that is
  shared on `RFMEM` and deep-copied otherwise; identity (authinfo, type, flags, appinfo, budget)
  is copied; kernel-object handle tables start empty in the child (ASSUMED). A copying fork with
  live direct memory or a pool reservation is a named error. Details:
  `docs/research/t2-fork-exec-wait.md`.
- **Ownership of `p_emuldata` (2026-10-21, op-c1b.6, `docs/research/c1b6-emuldata-ownership.md`):**
  FreeBSD never initialises `p_emuldata` (not in `proc_init`, outside fork's zero and copy ranges),
  so the field is a Sony `sce_proc` only while `p_sysent` is the Sony sysvec. A Sony exec decides
  from the previous sysvec: from a Sony image the old state is detached as before; from a FreeBSD
  image the old value is ignored and a fresh state installed. A Sony exec from another emulated
  ABI (Linux) fails with `ENOEXEC` before anything changes, because that ABI frees its own
  `p_emuldata` after the exec. Readers outside the process trust the field only for the Sony
  sysvec (`sce_proc_hold`).
- **appinfo write (2026-10-22, op-mol.16, `docs/research/t2-appinfo-write.md`):** `kern.proc.appinfo.<pid>`
  accepts a write of exactly 0x48 bytes from a process with a system profile, to itself or another
  visible Orbis process; a title gets `EPERM`, also for its own pid (ASSUMED: in orbdata only
  SceSysCore imports `sceKernelSetAppInfo`; console question open). SysCore's spawn children
  inherit the system profile through fork (ADR-013).


- **Amendment 2026-10-27 (T3 service syscalls, `docs/research/t3-service-syscalls.md`).** Syscalls
  615 (resident fmem counts; native RSS/mapped size in 16 KiB frames, an approximation), 616
  (process and thread names) and 638/639 (UTC/local time conversion) answer with the semantics of
  read-only retail probes on the payload's own objects (`tests/experiments/t3_service_*.expected`).
  Time zones follow the console's existing boundary: ShellCore selects the zone (registry key
  `0x05010000`), expands the firmware data in userspace and installs transition records through
  636; the kernel keeps them as bounded state of the caller's jail (survives chroot, exec and
  installer exit) and never parses time-zone files (ADR-010). Before installation 638/639 return
  ENXIO (ASSUMED). 573 (debugger transport), 627 (system-wide thread census) and 671 stay
  unimplemented pending an owner decision.

**Amendment 2026-10-30 (op-hdt.8, `tests/experiments/s27_authinfo_daemons.expected`):** the authinfo
policy has measured profiles for eleven first-boot daemons, read on a retail 11.00 console through 587,
610 and `kern.proc.appinfo` (the appinfo title id maps each record to its image path). Capability words,
attributes and authid are MEASURED (AV Capture's bit 62 is what ShellCore checks before it admits the
daemon's registration); ptype 2 is measured, `proc_type_flags` 0 stays ASSUMED as for the other
services. Titles not in the record keep the default title profile.

**Amendment 2026-11-01 (op-gf6.22, op-hdt.30, `docs/research/s28-signal-frame.md`,
`tests/experiments/s28_signal_frame.c`):** Orbis processes get their own signal frame and 417
`sigreturn`; native processes keep the native ones. The ucontext layout was measured on a retail
11.00 console in an own payload (three runs): the native register block shifted by 0x30 (RIP +0xe0,
RSP +0xf8), length 0x480, a standard XSAVE image inline at +0x140 (no out-of-frame extended state),
fsbase at +0x480, the native `uc_link`/`uc_stack` tail at +0x4c0 and siginfo at +0x500. Libkernel's
sigaction wrapper copies the edited context and calls 417 itself (READ). 417 applies the native
`sigreturn` checks (RFLAGS, selectors, privileged CS, FPU/XSAVE validation) to that layout. Why it
matters: Mono turns a null dereference into `NullReferenceException` by editing the saved context
and returning, and the original ShellUI relies on it at every title launch. The 32 bytes at +0x120,
gsbase at +0x488 and hosts with state beyond AVX remain OPEN or ASSUMED. 37 `kill`, 456 `sigqueue`
and signal notification in 461 stay disabled until their own semantics are established.
