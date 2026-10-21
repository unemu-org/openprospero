# S06: Orbis syscall numbers and FreeBSD semantics

Spike `op-5ry.10`. Date: 2026-10-17. Mac, no console. Branch `spike/s06` from `4ba72af`.

Labels:

- **MEASURED**: measurement in orbdata (arity, ABI-5), summary ATL-88 or a VM run from earlier
  spikes.
- **READ**: read in FreeBSD `syscalls.master`, in the local disassembly of `libkernel.sprx` 11.00,
  or in the notes of S02/S03/S04/S07.
- **ASSUMED**: a conclusion that has not been checked.

## Summary

**369 numbers: freebsd 215, adapter 10, sony 139, undecided 5.**

Sources of the numbers:

- 349 numbers are those reached by the exports of 22 PS4 11.00 libraries according to ATL-88 stage 1
  (`kernel-syscalls.csv`, MEASURED);
- 20 further ones are syscall stubs in `libkernel.sprx` that ATL-88 does not reach through any export,
  because internal code calls them, for example `thr_new` (455) or 586, 596 and 599 (READ).

The hypothesis is confirmed. Numbers up to 531 are mostly FreeBSD 9/11 with the same name and a matching
arity (195 of the 215 freebsd-class entries have a measured arity ≤ the FreeBSD 11 prototype). The exceptions are
in four groups:

1. **Sony uses the old 4.3BSD `COMPAT` slots:** 99, 101, 102, 113, 114, 125 (Sony network) and 141
   (`kqueueex`).
2. **Sony has its own range from 532 upwards.** FreeBSD 10/11 used these numbers for other calls
   (`wait6`, `cap_*`, `bindat`… up to `fdatasync`), and stable/15 for further ones (`setcred`, `pdwait`…).
   The personality table is separate, so this is not a conflict, but these numbers must never pass to
   native `sys_*`.
3. **Adapters resulting from the Sony model:**
   - 16 KiB pages: 65, 73, 74, 78, 477;
   - sysctl: 202;
   - `kevent` with Sony filters: 363;
   - Sony clock identifiers ≥ 15: 232, 234, 235.
4. **Unresolved:** `_umtx_op` (454) and the `ucontext` layout (417, 421–423). Experiments E1/E2 will settle them.

No changes in `contracts/` (spike rule). Task M1 `op-5xv.2` will move the table from point 5
into records.

## 1. Method

1. Numbers and exports from `~/src/orbkit-dev/obj/atl88-summary/orbis/kernel-syscalls.csv` (orbdata
   `e003052`, 1116 rows). Export names from NIDs through ps4libdoc.
2. Arity from `orbdata/measured/*.json` (`syscalls[].kernel_arity`) compared with the number of arguments
   of the prototype in FreeBSD 11 `syscalls.master`. An arity less than or equal to the prototype is a compatible shape.
   A greater one would be a contradiction; there are no such cases.
3. Names from three `syscalls.master` files:
   - FreeBSD 9.0 (orbatlas pin `4e26149e5c0c`);
   - FreeBSD 11 (pin `5ed7eb0d97ba`);
   - stable/15 (`03d26200a599`).
4. Sony names from two sources:
   - export names of the syscall stubs in libkernel (e.g. `__sys_namedobj_create`, READ);
   - the community list from `unemups4/data/wiki_syscalls.txt`, marked ASSUMED when it is the only
     source.
5. Class rules, in order:
   - a fact from an earlier spike (S02, S03, S04, S07, F3);
   - no native FreeBSD 9 and 11 call under the number (or an old `COMPAT` slot) → `sony`;
   - a Sony name different from FreeBSD → `sony`;
   - names matching in 9/11/15 (natively or through `COMPATn`, which GENERIC has from 4 to 14) and a matching arity → `freebsd`;
   - a semantic reason from the reading (16 KiB page, clock identifiers, structure) → `adapter`
     or `undecided`.
6. libkernel initialization: static reachability from the entry 0x286c8 through direct calls
   (READ). This is both the upper and the lower bound. Indirect calls (e.g. `pthread_once`
   with a dmem function) are not visible; that is why I added 586 and 653 from S02. The "init" column in the table.

## 2. Differences between FreeBSD 9 / 11 / stable/15

Numbers that stable/15 supports only through `COMPAT_FREEBSDn` (`ino64` structures, the old `kevent`
and others). All of them are in GENERIC, from which `OPENPROSPERO` inherits:

| nr | call | stable/15 |
|---|---|---|
| 42 | `pipe` | COMPAT10 (`freebsd10_pipe`) |
| 79, 80 | `getgroups`, `setgroups` | COMPAT14 |
| 188, 189, 190 | `stat`, `fstat`, `lstat` | COMPAT11 |
| 196, 272 | `getdirentries`, `getdents` | COMPAT11 |
| 363 | `kevent` | COMPAT11 (Sony gets it through the S03 adapter anyway) |
| 395, 396, 397 | `getfsstat`, `statfs`, `fstatfs` | COMPAT11 |
| 434, 435 | `_umtx_lock`, `_umtx_unlock` | COMPAT10; removed in FreeBSD 11 |
| 482 | `shm_open` | COMPAT12 |
| 493 | `fstatat` | COMPAT11 |

Other version differences:

- **`mcontext_t`:** 800 B everywhere. Spare fields: 9 has `mc_spare[6]`; 11 has `mc_flags`,
  `mc_xfpustate` and `mc_xfpustate_len`; 15 adds `mc_tlsbase`. Concerns 417 and 421–423 and
  signal delivery (S05).
- **Clocks:** FreeBSD 9 knows identifiers 0–14. stable/15 adds 15 `PROCESS_CPUTIME_ID` and 16
  `TAI`. libkernel uses 15 as the clock for counting down a timeout in `sceKernelWaitEqueue` (READ
  0x1acf0), so in a different meaning.
- **Name:** 1 is `exit` in 9/11 and `_exit` in 15; it is the same call.

## 3. Numbers to which Sony gave a different meaning

- **Old `COMPAT` slots (4.3BSD), not supported natively:** 99 `netcontrol`, 101 `netabort`,
  102 `netgetsockinfo`, 113 `socketex`, 114 `socketclose`, 125 `netgetiflist`, 141 `kqueueex`
  (names from the community list; 141 also READ).
- **Range 532–550, occupied in FreeBSD 10/11 by other calls:**
  - 532 `regmgr_call` (FreeBSD: `wait6`);
  - 533/534 `jitshm_*` (`cap_rights_limit`, `cap_ioctls_limit`);
  - 535/536 `dl_get_*` (`cap_ioctls_get`, `cap_fcntls_limit`);
  - 538–546 `evf_*` (`bindat` … `futimens`);
  - 547 `query_memory_protection` (`utimensat`);
  - 548 `batch_map`, 549/550 `osem_*` (550 is `fdatasync` in FreeBSD; Sony has `fdatasync` at 658).
- **Range 551–679** does not exist in FreeBSD 11, and in stable/15 it is partly occupied: 591
  `setcred`, 592 `exterrctl`, 595/596 `getgroups`/`setgroups`, 601 `pdwait`… (the full list
  is in the table, stable/15 column).
- **Same name, different behaviour, or uncertain:**
  - 454 `_umtx_op`: orbsdk could not call the raw 454 from outside the libkernel text (doc-8);
    the Sony operation numbering is unknown;
  - 232/234/235: clock identifiers.

## 4. libkernel initialization numbers (for S05)

Statically reachable from the entry 0x286c8 (READ, without indirect calls), plus 586 and 653 from S02:

> 4, 5, 6, 20, 50, 54, 56, 121, 147, 165, 202, 232, 240, 331, 340, 416, 417, 421, 422, 431,
> 432, 433, 434, 435, 443, 444, 454, 464, 466, 475, 476, 477, 478, 479, 480, 481, 532, 547, 585,
> 586, 587, 588, 591, 592, 594, 595, 596, 598, 599, 601, 602, 605, 608, 616, 617, 649, 652, 653

Of these:

- **unresolved:** 454, 417, 421, 422;
- **adapters:** 202, 232, 477;
- **sony:** 532, 547, 585–608, 616, 617, 649, 652, 653.

S05 must confirm them by a run. Experiment E1 checks the errors of all numbers of the `freebsd` class from this list.

## 5. Table

Columns:

- "FreeBSD 9/11": the name in that version, or `compat`/`unimpl`/`obsol` for a slot without a native
  call;
- "stable/15": the name, with `(COMPATn)` when it is only in compatibility;
- "Sony": the name from libkernel or from the community list;
- "init": the number from point 4;
- "exports": up to three exports that reach it, and the number of the others.

| nr | FreeBSD 9 | FreeBSD 11 | stable/15 | Sony | class | evidence | needed | init | exports (example) |
|---|---|---|---|---|---|---|---|---|---|
| 1 | exit | exit | _exit |  | freebsd | MEASURED VM F3 (`syscalls.c`) | M1 |  | _exit, system |
| 2 | fork | fork | fork |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | system, fork |
| 3 | read | read | read |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | read, sceKernelRead, _read |
| 4 | write | write | write |  | freebsd | MEASURED VM F3 | M1 | yes | sceKernelQueryTraceMemory, sceKernelInternalMapNamedDirectMemory, scePthreadOnce (+75) |
| 5 | open | open | open |  | freebsd | MEASURED VM S02 (`dmem.c`) | S02/M3 | yes | sceKernelSwitchToNeoMode, sceKernelHwHasWlanBt, sceKernelIccReadPowerBootMessage (+42) |
| 6 | close | close | close |  | freebsd | MEASURED VM S03 (`events.c`) | S03/M3 | yes | sceKernelSwitchToNeoMode, sceKernelHwHasWlanBt, sceKernelIccReadPowerBootMessage (+42) |
| 7 | wait4 | wait4 | wait4 |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | wait3, _wait4, wait4 (+2) |
| 9 | link | link | link |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | link |
| 10 | unlink | unlink | unlink |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | sceKernelUnlink, sem_unlink, unlink |
| 12 | chdir | chdir | chdir |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | chdir |
| 13 | fchdir | fchdir | fchdir |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | fchdir |
| 15 | chmod | chmod | chmod |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | sceKernelChmod, chmod |
| 16 | chown | chown | chown |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | chown |
| 20 | getpid | getpid | getpid |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | sceKernelQueryTraceMemory, sceKernelInternalMemoryGetModuleSegmentInfo, sceKernelInternalMapNamedDirectMemory (+83) |
| 21 | mount | mount | mount |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | ? |  | mount |
| 22 | unmount | unmount | unmount |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | unmount |
| 23 | setuid | setuid | setuid |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M1/M3 (system) |  | setuid |
| 24 | getuid | getuid | getuid |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | M1/M3 (system) |  | getuid |
| 25 | geteuid | geteuid | geteuid |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | M1/M3 (system) |  | geteuid |
| 26 | ptrace | ptrace | ptrace |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | ptrace |
| 27 | recvmsg | recvmsg | recvmsg |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | later (network) |  | _recvmsg, recvmsg |
| 28 | sendmsg | sendmsg | sendmsg |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | later (network) |  | _sendmsg, sendmsg |
| 29 | recvfrom | recvfrom | recvfrom |  | freebsd | MEASURED arity [6] ≤ 6; READ: same name in 9/11/15 | later (network) |  | recv, _recvfrom, recvfrom |
| 30 | accept | accept | accept |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | later (network) |  | accept, _accept |
| 31 | getpeername | getpeername | getpeername |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | later (network) |  | _getpeername, getpeername |
| 32 | getsockname | getsockname | getsockname |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | later (network) |  | _getsockname, getsockname |
| 33 | access | access | access |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | access |
| 34 | chflags | chflags | chflags |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | chflags |
| 35 | fchflags | fchflags | fchflags |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | fchflags |
| 36 | sync | sync | sync |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | ? |  | sync, sceKernelSync |
| 37 | kill | kill | kill |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | kill |
| 39 | getppid | getppid | getppid |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | ? |  | getppid |
| 41 | dup | dup | dup |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | dup |
| 42 | pipe | pipe | pipe (COMPAT10) |  | freebsd | MEASURED arity [0] ≤ 0; READ; stable/15: COMPAT10 | M3 (files, chapter 07) |  | pipe |
| 43 | getegid | getegid | getegid |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | M1/M3 (system) |  | getegid |
| 44 | profil | profil | profil |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | ? |  | profil |
| 45 | ktrace | ktrace | ktrace |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | ? |  | ktrace |
| 47 | getgid | getgid | getgid |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | M1/M3 (system) |  | getgid |
| 49 | getlogin | getlogin | getlogin |  | freebsd | READ: same name in 9/11/15 | M1/M3 (system) |  | only a libkernel stub @0x28d0 (none in ATL-88) |
| 50 | setlogin | setlogin | setlogin |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? | yes | setlogin |
| 53 | sigaltstack | sigaltstack | sigaltstack |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sigaltstack |
| 54 | ioctl | ioctl | ioctl |  | freebsd | MEASURED VM S02; ioctl of devices belongs to drivers | S01/S02 | yes | sceKernelQueryTraceMemory, sceKernelSwitchToNeoMode, sceKernelIccReadPowerBootMessage (+84) |
| 55 | reboot | reboot | reboot |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | sceKernelReboot, reboot, 2wKjID0iGVM |
| 56 | revoke | revoke | revoke |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? | yes | revoke |
| 57 | symlink | symlink | symlink |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | symlink |
| 58 | readlink | readlink | readlink |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | readlink |
| 59 | execve | execve | execve |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | _execve, execvp, system (+3) |
| 60 | umask | umask | umask |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | umask |
| 61 | chroot | chroot | chroot |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | chroot |
| 65 | msync | msync | msync |  | adapter | READ: `msync` rejects an address not aligned to the page; 16 KiB page (rule S07) | S07 |  | sceKernelMsync, msync |
| 66 | vfork | vfork | vfork |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | vfork |
| 73 | munmap | munmap | munmap |  | adapter | MEASURED VM S07: 16 KiB pages | S07 |  | munmap, sceKernelMunmap |
| 74 | mprotect | mprotect | mprotect |  | adapter | MEASURED VM S07/S02: 16 KiB, GPU bits in `prot` | S07/S02 |  | mprotect, sceKernelMprotect |
| 75 | madvise | madvise | madvise |  | freebsd | MEASURED VM S02 (`MADV_FREE`); budget return ASSUMED | S02 |  | madvise, sceKernelReleaseFlexibleMemory |
| 78 | mincore | mincore | mincore |  | adapter | READ: `mincore` gives one byte per page; 16 KiB page (rule S07) | S07 |  | mincore |
| 79 | getgroups | getgroups | getgroups (COMPAT14) |  | freebsd | MEASURED arity [2] ≤ 2; READ; stable/15: COMPAT14 | M1/M3 (system) |  | getgroups |
| 80 | setgroups | setgroups | setgroups (COMPAT14) |  | freebsd | MEASURED arity [2] ≤ 2; READ; stable/15: COMPAT14 | ? |  | setgroups |
| 82 | setpgid | setpgid | setpgid |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | setpgid |
| 83 | setitimer | setitimer | setitimer |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M1/M3 (system) |  | setitimer |
| 85 | swapon | swapon | swapon |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | swapon |
| 86 | getitimer | getitimer | getitimer |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | getitimer |
| 89 | getdtablesize | getdtablesize | getdtablesize |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | M1/M3 (system) |  | getdtablesize |
| 90 | dup2 | dup2 | dup2 |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | _dup2, dup2 |
| 92 | fcntl | fcntl | fcntl |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | fcntl, sceKernelFcntl, _fcntl |
| 93 | select | select | select |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | select, tcsendbreak |
| 95 | fsync | fsync | fsync |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | sceKernelFsync, fsync |
| 96 | setpriority | setpriority | setpriority |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M1/M3 (system) |  | setpriority |
| 97 | socket | socket | socket |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | later (network) |  | socket |
| 98 | connect | connect | connect |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | later (network) |  | _connect, connect |
| 99 | compat accept | compat accept | accept (COMPAT) | netcontrol | sony | READ: no native FreeBSD 9/11 call; name from the community list `netcontrol` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_netcontrol | later (network) |  | __sys_netcontrol |
| 100 | getpriority | getpriority | getpriority |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | getpriority |
| 101 | compat send | compat send | send (COMPAT) | netabort | sony | READ: no native FreeBSD 9/11 call; name from the community list `netabort` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_netabort | later (network) |  | __sys_netabort |
| 102 | compat recv | compat recv | recv (COMPAT) | netgetsockinfo | sony | READ: no native FreeBSD 9/11 call; name from the community list `netgetsockinfo` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_netgetsockinfo | later (network) |  | __sys_netgetsockinfo |
| 104 | bind | bind | bind |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | later (network) |  | _bind, bind |
| 105 | setsockopt | setsockopt | setsockopt |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | later (network) |  | _setsockopt, setsockopt |
| 106 | listen | listen | listen |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | later (network) |  | _listen, listen |
| 113 | compat recvmsg | compat recvmsg | recvmsg (COMPAT) | socketex | sony | READ: no native FreeBSD 9/11 call; name from the community list `socketex` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_socketex | later (network) |  | __sys_socketex |
| 114 | compat sendmsg | compat sendmsg | sendmsg (COMPAT) | socketclose | sony | READ: no native FreeBSD 9/11 call; name from the community list `socketclose` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_socketclose | later (network) |  | __sys_socketclose |
| 116 | gettimeofday | gettimeofday | gettimeofday |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | sceKernelGettimeofday, sceKernelGettimezone, gettimeofday |
| 117 | getrusage | getrusage | getrusage |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | getrusage |
| 118 | getsockopt | getsockopt | getsockopt |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | later (network) |  | getsockopt, _getsockopt |
| 120 | readv | readv | readv |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | _readv, readv, sceKernelReadv |
| 121 | writev | writev | writev |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) | yes | _writev, writev, sceKernelWritev |
| 122 | settimeofday | settimeofday | settimeofday |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | sceKernelSettimeofday, settimeofday |
| 123 | fchown | fchown | fchown |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | fchown |
| 124 | fchmod | fchmod | fchmod |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | sceKernelFchmod, fchmod |
| 125 | compat recvfrom | compat recvfrom | recvfrom (COMPAT) | netgetiflist | sony | READ: no native FreeBSD 9/11 call; name from the community list `netgetiflist` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_netgetiflist | later (network) |  | __sys_netgetiflist |
| 126 | setreuid | setreuid | setreuid |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | setreuid |
| 127 | setregid | setregid | setregid |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | setregid |
| 128 | rename | rename | rename |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | sceKernelRename, rename |
| 131 | flock | flock | flock |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | flock, sceKernelFlock |
| 133 | sendto | sendto | sendto |  | freebsd | MEASURED arity [6] ≤ 6; READ: same name in 9/11/15 | later (network) |  | send, _sendto, sendto |
| 134 | shutdown | shutdown | shutdown |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | later (network) |  | shutdown |
| 135 | socketpair | socketpair | socketpair |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | later (network) |  | socketpair |
| 136 | mkdir | mkdir | mkdir |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | sceKernelMkdir, mkdir |
| 137 | rmdir | rmdir | rmdir |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | rmdir, sceKernelRmdir |
| 138 | utimes | utimes | utimes |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | sceKernelUtimes, utimes |
| 140 | adjtime | adjtime | adjtime |  | freebsd | READ: same name in 9/11/15 | ? |  | only a libkernel stub @0xe90 (none in ATL-88) |
| 141 | compat getpeername | compat getpeername | getpeername (COMPAT) | kqueueex | sony | READ S03 (`__sys_kqueueex` @0xeb0); in FreeBSD 9/11 an old COMPAT slot `getpeername` | S03 |  | __sys_kqueueex |
| 147 | setsid | setsid | setsid |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | M1/M3 (system) | yes | setsid |
| 165 | sysarch | sysarch | sysarch |  | freebsd | MEASURED VM S04 (`AMD64_SET_FSBASE`) | S04 | yes | amd64_set_fsbase, sysarch |
| 182 | setegid | setegid | setegid |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | setegid |
| 183 | seteuid | seteuid | seteuid |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | seteuid |
| 188 | stat | stat | stat (COMPAT11) |  | freebsd | MEASURED arity [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | execvp, stat, _execvpe (+1) |
| 189 | fstat | fstat | fstat (COMPAT11) |  | freebsd | MEASURED arity [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | _fstat, sceKernelFstat, fstat |
| 190 | lstat | lstat | lstat (COMPAT11) |  | freebsd | MEASURED arity [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | lstat |
| 191 | pathconf | pathconf | pathconf |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | pathconf |
| 192 | fpathconf | fpathconf | fpathconf |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | fpathconf, _fpathconf |
| 194 | getrlimit | getrlimit | getrlimit |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | getrlimit |
| 195 | setrlimit | setrlimit | setrlimit |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | setrlimit |
| 196 | getdirentries | getdirentries | getdirentries (COMPAT11) |  | freebsd | MEASURED arity [4] ≤ 4; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | getdirentries, _getdirentries, sceKernelGetdirentries |
| 202 | __sysctl | __sysctl | __sysctl |  | adapter | MEASURED VM S07: `hw.pagesize`; Sony names `vm.budgets.*`, `kern.dmem.*` (S02) | S07/S02 | yes | sceKernelSwitchToNeoMode, sceKernelGetUtokenNpEnvSwitchingForRcmgr, sceKernelInternalMemoryGetModuleSegmentInfo (+103) |
| 203 | mlock | mlock | mlock |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S02/S07 (memory) |  | sceKernelMlock, mlock |
| 204 | munlock | munlock | munlock |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S02/S07 (memory) |  | munlock, sceKernelMunlock |
| 206 | futimes | futimes | futimes |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | futimes, sceKernelFutimes |
| 209 | poll | poll | poll |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | poll |
| 232 | clock_gettime | clock_gettime | clock_gettime |  | adapter | READ: `sceKernelWaitEqueue` (0x1acf0) measures time with clock 15; FreeBSD 9 has clocks 0–14, stable/15: 15 = `CLOCK_PROCESS_CPUTIME_ID`. Sony identifiers ≥ 15 must be translated | S05/M3 | yes | sceKernelGetProcessTime, sceKernelClockGettime, sceKernelNotifySystemSuspendResumeProgress (+1) |
| 233 | clock_settime | clock_settime | clock_settime |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | clock_settime, sceKernelNotifySystemSuspendStart |
| 234 | clock_getres | clock_getres | clock_getres |  | adapter | READ: the same clock identifiers as 232 | S05/M3 |  | clock_getres, sceKernelClockGetres |
| 235 | ktimer_create | ktimer_create | ktimer_create |  | adapter | READ: `ktimer_create` takes a clock identifier (see 232) | S05/M3 |  | ktimer_create |
| 236 | ktimer_delete | ktimer_delete | ktimer_delete |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M1/M3 (system) |  | ktimer_delete |
| 237 | ktimer_settime | ktimer_settime | ktimer_settime |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M1/M3 (system) |  | ktimer_settime |
| 238 | ktimer_gettime | ktimer_gettime | ktimer_gettime |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | ktimer_gettime |
| 239 | ktimer_getoverrun | ktimer_getoverrun | ktimer_getoverrun |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M1/M3 (system) |  | ktimer_getoverrun |
| 240 | nanosleep | nanosleep | nanosleep |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) | yes | sceKernelSleep, sleep, sceKernelUsleep (+6) |
| 251 | rfork | rfork | rfork |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | rfork_thread, sceKernelSpawn |
| 253 | issetugid | issetugid | issetugid |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | M1/M3 (system) |  | issetugid |
| 254 | lchown | lchown | lchown |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | lchown |
| 255 | aio_read | aio_read | aio_read |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | aio_read |
| 256 | aio_write | aio_write | aio_write |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | aio_write |
| 272 | getdents | getdents | getdents (COMPAT11) |  | freebsd | MEASURED arity [3] ≤ 3; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | getdents, sceKernelGetdents |
| 274 | lchmod | lchmod | lchmod |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | lchmod |
| 276 | lutimes | lutimes | lutimes |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | lutimes |
| 289 | preadv | preadv | preadv |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | preadv, sceKernelPreadv |
| 290 | pwritev | pwritev | pwritev |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | pwritev, sceKernelPwritev |
| 304 | kldload | kldload | kldload |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M1/M3 (system) |  | kldload |
| 305 | kldunload | kldunload | kldunload |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | kldunload |
| 306 | kldfind | kldfind | kldfind |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M1/M3 (system) |  | kldfind |
| 307 | kldnext | kldnext | kldnext |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | kldnext |
| 308 | kldstat | kldstat | kldstat |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | kldstat |
| 309 | kldfirstmod | kldfirstmod | kldfirstmod |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | kldfirstmod |
| 310 | getsid | getsid | getsid |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M1/M3 (system) |  | tcsetsid, getsid |
| 314 | aio_return | aio_return | aio_return |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | aio_return |
| 315 | aio_suspend | aio_suspend | aio_suspend |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | aio_suspend |
| 316 | aio_cancel | aio_cancel | aio_cancel |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | aio_cancel |
| 317 | aio_error | aio_error | aio_error |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | aio_error |
| 324 | mlockall | mlockall | mlockall |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S02/S07 (memory) |  | sceKernelMlockall, mlockall |
| 325 | munlockall | munlockall | munlockall |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | S02/S07 (memory) |  | munlockall, sceKernelMunlockall |
| 326 | __getcwd | __getcwd | __getcwd |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | __getcwd |
| 327 | sched_setparam | sched_setparam | sched_setparam |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sched_setparam |
| 328 | sched_getparam | sched_getparam | sched_getparam |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sched_getparam |
| 329 | sched_setscheduler | sched_setscheduler | sched_setscheduler |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sched_setscheduler |
| 330 | sched_getscheduler | sched_getscheduler | sched_getscheduler |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sched_getscheduler |
| 331 | sched_yield | sched_yield | sched_yield |  | freebsd | MEASURED arity [0] ≤ 0; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | sched_yield, pthread_yield, scePthreadYield |
| 332 | sched_get_priority_max | sched_get_priority_max | sched_get_priority_max |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sched_get_priority_max |
| 333 | sched_get_priority_min | sched_get_priority_min | sched_get_priority_min |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sched_get_priority_min |
| 334 | sched_rr_get_interval | sched_rr_get_interval | sched_rr_get_interval |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sched_rr_get_interval |
| 335 | utrace | utrace | utrace |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | utrace |
| 337 | kldsym | kldsym | kldsym |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | ? |  | kldsym |
| 340 | sigprocmask | sigprocmask | sigprocmask |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | _sigprocmask, pause, pthread_sigmask (+7) |
| 341 | sigsuspend | sigsuspend | sigsuspend |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | _sigsuspend, pause, sigsuspend |
| 343 | sigpending | sigpending | sigpending |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | sigpending |
| 345 | sigtimedwait | sigtimedwait | sigtimedwait |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sigtimedwait |
| 346 | sigwaitinfo | sigwaitinfo | sigwaitinfo |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sigwaitinfo |
| 359 | aio_waitcomplete | aio_waitcomplete | aio_waitcomplete |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | aio_waitcomplete |
| 362 | kqueue | kqueue | kqueue |  | freebsd | MEASURED VM S03 | S03 |  | sceKernelCreateEqueue, kqueue, sceKernelSpawn |
| 363 | kevent | kevent | kevent (COMPAT11) |  | adapter | MEASURED VM S03: 32-byte `kevent`, Sony filters −13…−23 | S03 |  | sceKernelAddUserEvent, sceKernelAddTimerEvent, sceKernelDeleteGpuExceptionEvent (+17) |
| 378 | nmount | nmount | nmount |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | ? |  | nmount |
| 379 | unimpl | unimpl | obsol | mtypeprotect | sony | READ S02 (`sceKernelMtypeprotect`) | S02 |  | sceKernelMtypeprotect |
| 390 | kenv | kenv | kenv |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M1/M3 (system) |  | kenv |
| 391 | lchflags | lchflags | lchflags |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | lchflags |
| 392 | uuidgen | uuidgen | uuidgen |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M1/M3 (system) |  | uuidgen, sceKernelUuidCreate |
| 393 | sendfile | sendfile | sendfile |  | freebsd | MEASURED arity [7] ≤ 7; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | sendfile |
| 395 | getfsstat | getfsstat | getfsstat (COMPAT11) |  | freebsd | MEASURED arity [3] ≤ 3; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | getfsstat |
| 396 | statfs | statfs | statfs (COMPAT11) |  | freebsd | MEASURED arity [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | statfs |
| 397 | fstatfs | fstatfs | fstatfs (COMPAT11) |  | freebsd | MEASURED arity [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | fstatfs, _fstatfs |
| 400 | ksem_close | ksem_close | ksem_close |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | ksem_close |
| 401 | ksem_post | ksem_post | ksem_post |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | ksem_post |
| 402 | ksem_wait | ksem_wait | ksem_wait |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | ksem_wait |
| 403 | ksem_trywait | ksem_trywait | ksem_trywait |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | ksem_trywait |
| 404 | ksem_init | ksem_init | ksem_init |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | ksem_init |
| 405 | ksem_open | ksem_open | ksem_open |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | ksem_open |
| 406 | ksem_unlink | ksem_unlink | ksem_unlink |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | ksem_unlink |
| 407 | ksem_getvalue | ksem_getvalue | ksem_getvalue |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | ksem_getvalue |
| 408 | ksem_destroy | ksem_destroy | ksem_destroy |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | ? |  | ksem_destroy |
| 416 | sigaction | sigaction | sigaction |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | system, sigaction, _sigaction |
| 417 | sigreturn | sigreturn | sigreturn |  | undecided | READ: `mcontext_t` is 800 B in 9, 11 and 15, but the spare fields changed (9: `mc_spare[6]`; 11: `mc_flags`, `mc_xfpustate`; 15: `mc_tlsbase`). It is not known which layout Sony's userspace fills | S05/M3 | yes | sigreturn |
| 421 | getcontext | getcontext | getcontext |  | undecided | READ: `ucontext` layout, see 417 | S05/M3 | yes | getcontext |
| 422 | setcontext | setcontext | setcontext |  | undecided | READ: `ucontext` layout, see 417 | S05/M3 | yes | setcontext |
| 423 | swapcontext | swapcontext | swapcontext |  | undecided | READ: `ucontext` layout, see 417 | S05/M3 |  | swapcontext |
| 429 | sigwait | sigwait | sigwait |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sigwait |
| 430 | thr_create | thr_create | thr_create |  | freebsd | READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | only a libkernel stub @0x1550 (none in ATL-88) |
| 431 | thr_exit | thr_exit | thr_exit |  | freebsd | READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | only a libkernel stub @0x1570 (none in ATL-88) |
| 432 | thr_self | thr_self | thr_self |  | freebsd | READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | only a libkernel stub @0x1590 (none in ATL-88) |
| 433 | thr_kill | thr_kill | thr_kill |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | raise, pthread_single_np, scePthreadSuspendAll (+2) |
| 434 | _umtx_lock | unimpl | _umtx_lock (COMPAT10) |  | freebsd | READ: FreeBSD 9 `_umtx_lock`; removed in 11; stable/15 keeps it under COMPAT10; libkernel stub @0x15d0 | S05/M3 | yes | only a libkernel stub @0x15d0 (none in ATL-88) |
| 435 | _umtx_unlock | unimpl | _umtx_unlock (COMPAT10) |  | freebsd | READ: as 434 (`_umtx_unlock`, COMPAT10); stub @0x15f0 | S05/M3 | yes | only a libkernel stub @0x15f0 (none in ATL-88) |
| 441 | ksem_timedwait | ksem_timedwait | ksem_timedwait |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | ksem_timedwait |
| 442 | thr_suspend | thr_suspend | thr_suspend |  | freebsd | READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | only a libkernel stub @0x1630 (none in ATL-88) |
| 443 | thr_wake | thr_wake | thr_wake |  | freebsd | READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | only a libkernel stub @0x1650 (none in ATL-88) |
| 444 | kldunloadf | kldunloadf | kldunloadf |  | freebsd | READ: same name in 9/11/15 | ? | yes | only a libkernel stub @0x1670 (none in ATL-88) |
| 454 | _umtx_op | _umtx_op | _umtx_op |  | undecided | READ: name `_umtx_op` in libkernel; a raw call from outside the libkernel text could not be made (orbsdk doc-8); Sony operation numbers unknown | S05/M3 | yes | _umtx_op |
| 455 | thr_new | thr_new | thr_new |  | freebsd | READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | only a libkernel stub @0x16b0 (none in ATL-88) |
| 456 | sigqueue | sigqueue | sigqueue |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | sigqueue |
| 457 | kmq_open | kmq_open | kmq_open |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | kmq_open |
| 458 | kmq_setattr | kmq_setattr | kmq_setattr |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | ? |  | kmq_setattr |
| 459 | kmq_timedreceive | kmq_timedreceive | kmq_timedreceive |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | ? |  | kmq_timedreceive |
| 460 | kmq_timedsend | kmq_timedsend | kmq_timedsend |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | later (network) |  | kmq_timedsend |
| 461 | kmq_notify | kmq_notify | kmq_notify |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | ? |  | kmq_notify |
| 462 | kmq_unlink | kmq_unlink | kmq_unlink |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | kmq_unlink |
| 464 | thr_set_name | thr_set_name | thr_set_name |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | sceKernelSetProcessName |
| 465 | aio_fsync | aio_fsync | aio_fsync |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | aio_fsync |
| 466 | rtprio_thread | rtprio_thread | rtprio_thread |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | rtprio_thread, sceKernelSetBesteffort |
| 475 | pread | pread | pread |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M3 (files, chapter 07) | yes | sceKernelHwHasWlanBt, sceKernelPread, pread |
| 476 | pwrite | pwrite | pwrite |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M3 (files, chapter 07) | yes | pwrite, sceKernelPwrite |
| 477 | mmap | mmap | mmap |  | adapter | MEASURED VM S07/S02: 16 KiB, Sony flag/`prot` bits, fd dmem | S07/S02 | yes | mmap, sceKernelMmap, sceKernelJitMapSharedMemory |
| 478 | lseek | lseek | lseek |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) | yes | lseek, sceKernelLseek |
| 479 | truncate | truncate | truncate |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) | yes | sceKernelTruncate, truncate |
| 480 | ftruncate | ftruncate | ftruncate |  | freebsd | MEASURED arity [2] ≤ 2; READ: same name in 9/11/15 | M3 (files, chapter 07) | yes | sceKernelFtruncate, ftruncate |
| 481 | thr_kill2 | thr_kill2 | thr_kill2 |  | freebsd | READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) | yes | only a libkernel stub @0x1730 (none in ATL-88) |
| 482 | shm_open | shm_open | shm_open (COMPAT12) |  | freebsd | MEASURED arity [3] ≤ 3; READ; stable/15: COMPAT12 | M3 (files, chapter 07) |  | shm_open |
| 483 | shm_unlink | shm_unlink | shm_unlink |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | shm_unlink |
| 484 | cpuset | cpuset | cpuset |  | freebsd | MEASURED arity [1] ≤ 1; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | cpuset |
| 485 | cpuset_setid | cpuset_setid | cpuset_setid |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | cpuset_setid |
| 486 | cpuset_getid | cpuset_getid | cpuset_getid |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | cpuset_getid |
| 487 | cpuset_getaffinity | cpuset_getaffinity | cpuset_getaffinity |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | pthread_getaffinity_np, cpuset_getaffinity |
| 488 | cpuset_setaffinity | cpuset_setaffinity | cpuset_setaffinity |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | S05/M3 (threads, signals, processes) |  | cpuset_setaffinity, pthread_setaffinity_np |
| 490 | fchmodat | fchmodat | fchmodat |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | fchmodat |
| 491 | fchownat | fchownat | fchownat |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | fchownat |
| 493 | fstatat | fstatat | fstatat (COMPAT11) |  | freebsd | MEASURED arity [4] ≤ 4; READ; stable/15: COMPAT11 | M3 (files, chapter 07) |  | fstatat |
| 494 | futimesat | futimesat | futimesat |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | futimesat |
| 495 | linkat | linkat | linkat |  | freebsd | MEASURED arity [5] ≤ 5; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | linkat |
| 496 | mkdirat | mkdirat | mkdirat |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | mkdirat |
| 499 | openat | openat | openat |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | openat, _openat |
| 501 | renameat | renameat | renameat |  | freebsd | MEASURED arity [4] ≤ 4; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | renameat |
| 502 | symlinkat | symlinkat | symlinkat |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | symlinkat |
| 503 | unlinkat | unlinkat | unlinkat |  | freebsd | MEASURED arity [3] ≤ 3; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | unlinkat |
| 522 | pselect | pselect | pselect |  | freebsd | MEASURED arity [6] ≤ 6; READ: same name in 9/11/15 | M3 (files, chapter 07) |  | pselect |
| 532 | — | wait6 | wait6 | regmgr_call | sony | READ: name from the community list `regmgr_call` ≠ FreeBSD `wait6` (ASSUMED) | M3 (services) | yes | sceKernelSetDataTransferMode, sceKernelGetGPI, __sys_regmgr_call (+4) |
| 533 | — | cap_rights_limit | cap_rights_limit | jitshm_create | sony | READ S02 (`sceKernelJitCreateSharedMemory`) | chapter 05/M3 |  | sceKernelJitCreateSharedMemory |
| 534 | — | cap_ioctls_limit | cap_ioctls_limit | jitshm_alias | sony | READ S02 | chapter 05/M3 |  | sceKernelJitCreateAliasOfSharedMemory |
| 535 | — | cap_ioctls_get | cap_ioctls_get | dl_get_list | sony | READ: name from the community list `dl_get_list` ≠ FreeBSD `cap_ioctls_get` (ASSUMED) | S04/M2 |  | __sys_dl_get_list |
| 536 | — | cap_fcntls_limit | cap_fcntls_limit | dl_get_info | sony | READ: name from the community list `dl_get_info` ≠ FreeBSD `cap_fcntls_limit` (ASSUMED) | S04/M2 |  | __sys_dl_get_info |
| 538 | — | bindat | bindat | evf_create | sony | READ: name from the community list `evf_create` ≠ FreeBSD `bindat` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelCreateEventFlag |
| 539 | — | connectat | connectat | evf_delete | sony | READ: name from the community list `evf_delete` ≠ FreeBSD `connectat` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelDeleteEventFlag |
| 540 | — | chflagsat | chflagsat | evf_open | sony | READ: name from the community list `evf_open` ≠ FreeBSD `chflagsat` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelOpenEventFlag |
| 541 | — | accept4 | accept4 | evf_close | sony | READ: name from the community list `evf_close` ≠ FreeBSD `accept4` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelCloseEventFlag |
| 542 | — | pipe2 | pipe2 | evf_wait | sony | READ: name from the community list `evf_wait` ≠ FreeBSD `pipe2` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelWaitEventFlag |
| 543 | — | aio_mlock | aio_mlock | evf_trywait | sony | READ: name from the community list `evf_trywait` ≠ FreeBSD `aio_mlock` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelPollEventFlag |
| 544 | — | procctl | procctl | evf_set | sony | READ: name from the community list `evf_set` ≠ FreeBSD `procctl` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelSetEventFlag |
| 545 | — | ppoll | ppoll | evf_clear | sony | READ: name from the community list `evf_clear` ≠ FreeBSD `ppoll` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelClearEventFlag |
| 546 | — | futimens | futimens | evf_cancel | sony | READ: name from the community list `evf_cancel` ≠ FreeBSD `futimens` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelCancelEventFlag |
| 547 | — | utimensat | utimensat | query_memory_protection | sony | READ S02 | S02 | yes | sceKernelQueryMemoryProtection, _is_signal_return, sceKernelIsStack |
| 548 | — | numa_getaffinity | obsol | batch_map | sony | READ S02 | S02 |  | sceKernelBatchMap, sceKernelBatchMap2 |
| 549 | — | numa_setaffinity | obsol | osem_create | sony | READ: name from the community list `osem_create` ≠ FreeBSD `numa_setaffinity` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelCreateSema |
| 550 | — | fdatasync | fdatasync | osem_delete | sony | READ: name from the community list `osem_delete` ≠ FreeBSD `fdatasync` (ASSUMED) | S05/M3 (threads, processes) |  | sceKernelDeleteSema |
| 551 | — | — | fstat | osem_open | sony | READ: no native FreeBSD 9/11 call; name from the community list `osem_open` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_osem_open | S05/M3 (threads, processes) |  | sceKernelOpenSema, __sys_osem_open |
| 552 | — | — | fstatat | osem_close | sony | READ: no native FreeBSD 9/11 call; name from the community list `osem_close` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_osem_close | S05/M3 (threads, processes) |  | sceKernelCloseSema, __sys_osem_close |
| 553 | — | — | fhstat | osem_wait | sony | READ: no native FreeBSD 9/11 call; name from the community list `osem_wait` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | sceKernelWaitSema |
| 554 | — | — | getdirentries | osem_trywait | sony | READ: no native FreeBSD 9/11 call; name from the community list `osem_trywait` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | sceKernelPollSema |
| 555 | — | — | statfs | osem_post | sony | READ: no native FreeBSD 9/11 call; name from the community list `osem_post` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | sceKernelSignalSema |
| 556 | — | — | fstatfs | osem_cancel | sony | READ: no native FreeBSD 9/11 call; name from the community list `osem_cancel` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | sceKernelCancelSema |
| 557 | — | — | getfsstat | namedobj_create | sony | READ S03 (`sceKernelCreateEqueue`) | S03/M3 |  | scePthreadCondInit, __sys_namedobj_create, scePthreadBarrierInit (+7) |
| 558 | — | — | fhstatfs | namedobj_delete | sony | READ S03 | S03/M3 |  | pthread_rwlock_destroy, __sys_namedobj_delete, pthread_cond_setname_np (+5) |
| 559 | — | — | mknodat | set_vm_container | sony | READ: no native FreeBSD 9/11 call; name from the community list `set_vm_container` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelSetVmContainer |
| 560 | — | — | kevent | debug_init | sony | READ: no native FreeBSD 9/11 call; name from the community list `debug_init` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_debug_init | M1 (diagnostics, chapter 10) |  | __sys_debug_init |
| 561 | — | — | cpuset_getdomain | suspend_process | sony | READ: no native FreeBSD 9/11 call; name from the community list `suspend_process` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | __sys_suspend_process, sceKernelSuspendProcess |
| 562 | — | — | cpuset_setdomain | resume_process | sony | READ: no native FreeBSD 9/11 call; name from the community list `resume_process` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | __sys_resume_process, sceKernelResumeProcess |
| 563 | — | — | getrandom | opmc_enable | sony | READ: no native FreeBSD 9/11 call; name from the community list `opmc_enable` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_opmc_enable | M1 (diagnostics, chapter 10) |  | __sys_opmc_enable |
| 564 | — | — | getfhat | opmc_disable | sony | READ: no native FreeBSD 9/11 call; name from the community list `opmc_disable` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_opmc_disable | M1 (diagnostics, chapter 10) |  | __sys_opmc_disable |
| 565 | — | — | fhlink | opmc_set_ctl | sony | READ: no native FreeBSD 9/11 call; name from the community list `opmc_set_ctl` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_opmc_set_ctl | M1 (diagnostics, chapter 10) |  | __sys_opmc_set_ctl |
| 566 | — | — | fhlinkat | opmc_set_ctr | sony | READ: no native FreeBSD 9/11 call; name from the community list `opmc_set_ctr` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_opmc_set_ctr | M1 (diagnostics, chapter 10) |  | __sys_opmc_set_ctr |
| 567 | — | — | fhreadlink | opmc_get_ctr | sony | READ: no native FreeBSD 9/11 call; name from the community list `opmc_get_ctr` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_opmc_get_ctr | M1 (diagnostics, chapter 10) |  | __sys_opmc_get_ctr |
| 568 | — | — | funlinkat | budget_create | sony | READ: no native FreeBSD 9/11 call; name from the community list `budget_create` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelCreateBudget |
| 569 | — | — | copy_file_range | budget_delete | sony | READ: no native FreeBSD 9/11 call; name from the community list `budget_delete` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelDeleteBudget |
| 570 | — | — | __sysctlbyname | budget_get | sony | READ: no native FreeBSD 9/11 call; name from the community list `budget_get` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelGetResource, sceKernelGetResourceLimit, sceKernelGetResourceOne |
| 571 | — | — | shm_open2 | budget_set | sony | READ: no native FreeBSD 9/11 call; name from the community list `budget_set` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelSetBudget |
| 572 | — | — | shm_rename | virtual_query | sony | READ S02; MEASURED VM (`dmem.c`) | S02 |  | sceKernelVirtualQuery |
| 573 | — | — | sigfastblock | mdbg_call | sony | READ: no native FreeBSD 9/11 call; name from the community list `mdbg_call` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelDebugInjectProcessEvent, mdbg_call, sceKernelDebugGetSdkLogText (+4) |
| 585 | — | — | timerfd_create | is_in_sandbox | sony | READ: no native FreeBSD 9/11 call; name from the community list `is_in_sandbox` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub is_in_sandbox | M3 (services) | yes | is_in_sandbox, sceKernelIsInSandbox |
| 586 | — | — | timerfd_gettime | dmem_container | sony | READ S02 (libkernel dmem initialization); MEASURED VM | S02/S05 | yes | only a libkernel stub @0x1c50 (none in ATL-88) |
| 587 | — | — | timerfd_settime | get_authinfo | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_authinfo` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub get_authinfo | M3 (services) | yes | scePthreadMutexSetspinloops, pthread_mutex_setspinloops_np, scePthreadMutexGetyieldloops (+12) |
| 588 | — | — | kcmp | mname | sony | READ S02 (`Map*Named*`) | S02 | yes | sceKernelInternalMapNamedDirectMemory, sceKernelSetVirtualRangeName, sceKernelMapNamedDirectMemory (+2) |
| 591 | — | — | setcred | dynlib_dlsym | sony | MEASURED VM S04 | S04 | yes | sceKernelDlsym |
| 592 | — | — | exterrctl | dynlib_get_list | sony | MEASURED VM S04; console (orbsdk) | S04/S05 | yes | sceKernelGetModuleList, sceKernelGetModuleListInternal |
| 593 | — | — | inotify_add_watch_at | dynlib_get_info | sony | READ: no native FreeBSD 9/11 call; name from the community list `dynlib_get_info` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S04/M2 |  | only a libkernel stub @0x1cf0 (none in ATL-88) |
| 594 | — | — | inotify_rm_watch | dynlib_load_prx | sony | MEASURED VM S04 | S04 | yes | __sys_dynlib_load_prx |
| 595 | — | — | getgroups | dynlib_unload_prx | sony | MEASURED VM S04 | S04 | yes | sceKernelStopUnloadModule, GQli4UAXTfQ |
| 596 | — | — | setgroups | dynlib_do_copy_relocations | sony | MEASURED VM S04 | S04/S05 | yes | only a libkernel stub @0x1d50 (none in ATL-88) |
| 598 | — | — | jail_remove_jd | dynlib_get_proc_param | sony | MEASURED VM S04 | S04/S05 | yes | scePthreadMutexSetspinloops, pthread_mutex_setspinloops_np, sceKernelGetProcParam (+13) |
| 599 | — | — | unimpl | dynlib_process_needed_and_relocate | sony | MEASURED VM S04 | S04/S05 | yes | only a libkernel stub @0x1d90 (none in ATL-88) |
| 600 | — | — | pdrfork | sandbox_path | sony | READ: no native FreeBSD 9/11 call; name from the community list `sandbox_path` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (services) |  | sceKernelSandboxPath |
| 601 | — | — | pdwait | mdbg_service | sony | MEASURED console (op 7) and VM F3 | F3 | yes | sceKernelQueryTraceMemory, sceKernelDebugGpuPaDebugIsInProgress, sceKernelSetProcessProperty (+84) |
| 602 | — | — | renameat2 | randomized_path | sony | READ: no native FreeBSD 9/11 call; name from the community list `randomized_path` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_randomized_path | M3 (services) | yes | sceKernelGetFsSandboxRandomWord, __sys_randomized_path, sceKernelRandomizedPath |
| 603 | — | — | pdopenpid | rdup | sony | READ: no native FreeBSD 9/11 call; name from the community list `rdup` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_rdup | M3 (services) |  | __sys_rdup, sceKernelRdup |
| 604 | — | — | pddupfd | dl_get_metadata | sony | READ: no native FreeBSD 9/11 call; name from the community list `dl_get_metadata` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_dl_get_metadata | S04/M2 |  | __sys_dl_get_metadata |
| 605 | — | — | pdptrace | workaround8849 | sony | READ: no native FreeBSD 9/11 call; name from the community list `workaround8849` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_workaround8849 | M3 (services) | yes | __sys_workaround8849 |
| 606 | — | — | — | is_development_mode | sony | READ: no native FreeBSD 9/11 call; name from the community list `is_development_mode` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_is_development_mode | M3 (services) |  | __sys_is_development_mode |
| 607 | — | — | — | get_self_auth_info | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_self_auth_info` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub get_self_auth_info | M3 (services) |  | get_self_auth_info |
| 608 | — | — | — | dynlib_get_info_ex | sony | MEASURED VM S04 | S04/S05 | yes | sceKernelGetModuleInfoInternal |
| 609 | — | — | — | budget_getid | sony | READ: no native FreeBSD 9/11 call; name from the community list `budget_getid` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelGetBudget |
| 610 | — | — | — | budget_get_ptype | sony | READ: no native FreeBSD 9/11 call; name from the community list `budget_get_ptype` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelGetProcessType |
| 611 | — | — | — | get_paging_stats_of_all_threads | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_paging_stats_of_all_threads` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelGetPagingStatsOfAllThreads |
| 612 | — | — | — | get_proc_type_info | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_proc_type_info` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_get_proc_type_info | S05/M3 (threads, processes) |  | __sys_get_proc_type_info |
| 613 | — | — | — | get_resident_count | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_resident_count` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelGetResidentCount |
| 614 | — | — | — | prepare_to_suspend_process | sony | READ: no native FreeBSD 9/11 call; name from the community list `prepare_to_suspend_process` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | sceKernelPrepareToSuspendProcess |
| 615 | — | — | — | get_resident_fmem_count | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_resident_fmem_count` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelGetResidentFmemCount |
| 616 | — | — | — | thr_get_name | sony | READ: no native FreeBSD 9/11 call; name from the community list `thr_get_name` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) | yes | sceKernelGetThreadName, pthread_getname_np, sceKernelGetProcessName |
| 617 | — | — | — | set_gpo | sony | READ: no native FreeBSD 9/11 call; name from the community list `set_gpo` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (services) | yes | sceKernelSetGPO |
| 618 | — | — | — | get_paging_stats_of_all_objects | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_paging_stats_of_all_objects` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelGetPagingStatsOfAllObjects |
| 619 | — | — | — | test_debug_rwmem | sony | READ: no native FreeBSD 9/11 call; name from the community list `test_debug_rwmem` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_test_debug_rwmem | M1 (diagnostics, chapter 10) |  | __sys_test_debug_rwmem |
| 620 | — | — | — | free_stack | sony | READ: no native FreeBSD 9/11 call; name from the community list `free_stack` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | -PNB3tfnD8c |
| 621 | — | — | — | suspend_system | sony | READ: no native FreeBSD 9/11 call; name from the community list `suspend_system` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | sceKernelSuspendSystem |
| 622 | — | — | — | ipmimgr_call | sony | READ: no native FreeBSD 9/11 call; name from the community list `ipmimgr_call` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub ipmimgr_call | M3 (services) |  | ipmimgr_call |
| 623 | — | — | — | get_gpo | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_gpo` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (services) |  | sceKernelGetGPO |
| 624 | — | — | — | get_vm_map_timestamp | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_vm_map_timestamp` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub get_vm_map_timestamp | M1 (diagnostics, chapter 10) |  | get_vm_map_timestamp |
| 625 | — | — | — | opmc_set_hw | sony | READ: no native FreeBSD 9/11 call; name from the community list `opmc_set_hw` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_opmc_set_hw | M1 (diagnostics, chapter 10) |  | __sys_opmc_set_hw |
| 626 | — | — | — | opmc_get_hw | sony | READ: no native FreeBSD 9/11 call; name from the community list `opmc_get_hw` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_opmc_get_hw | M1 (diagnostics, chapter 10) |  | __sys_opmc_get_hw |
| 627 | — | — | — | get_cpu_usage_all | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_cpu_usage_all` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelGetCpuUsageAll, sceKernelGetCpuUsage |
| 628 | — | — | — | mmap_dmem | sony | READ S02 (`sceKernelMapDirectMemory2`) | S02 |  | sceKernelMapDirectMemory2 |
| 629 | — | — | — | physhm_open | sony | READ: no native FreeBSD 9/11 call; name from the community list `physhm_open` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub physhm_open | S02/M3 (memory) |  | physhm_open |
| 630 | — | — | — | physhm_unlink | sony | READ: no native FreeBSD 9/11 call; name from the community list `physhm_unlink` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub physhm_unlink | S02/M3 (memory) |  | physhm_unlink |
| 631 | — | — | — | resume_internal_hdd | sony | READ: no native FreeBSD 9/11 call; name from the community list `resume_internal_hdd` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | __sys_resume_internal_hdd |
| 632 | — | — | — | thr_suspend_ucontext | sony | READ: no native FreeBSD 9/11 call; name from the community list `thr_suspend_ucontext` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | pthread_suspend_user_context_np |
| 633 | — | — | — | thr_resume_ucontext | sony | READ: no native FreeBSD 9/11 call; name from the community list `thr_resume_ucontext` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | pthread_resume_user_context_np |
| 634 | — | — | — | thr_get_ucontext | sony | READ: no native FreeBSD 9/11 call; name from the community list `thr_get_ucontext` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | pthread_get_user_context_np |
| 635 | — | — | — | thr_set_ucontext | sony | READ: no native FreeBSD 9/11 call; name from the community list `thr_set_ucontext` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | pthread_set_user_context_np |
| 636 | — | — | — | set_timezone_info | sony | READ: no native FreeBSD 9/11 call; name from the community list `set_timezone_info` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (services) |  | sceKernelSetTimezoneInfo |
| 637 | — | — | — | set_phys_fmem_limit | sony | READ: no native FreeBSD 9/11 call; name from the community list `set_phys_fmem_limit` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub set_phys_fmem_limit | S02/M3 (memory) |  | sceKernelSetPhysFmemLimit, set_phys_fmem_limit |
| 638 | — | — | — | utc_to_localtime | sony | READ: no native FreeBSD 9/11 call; name from the community list `utc_to_localtime` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (services) |  | sceKernelConvertUtcToLocaltime |
| 639 | — | — | — | localtime_to_utc | sony | READ: no native FreeBSD 9/11 call; name from the community list `localtime_to_utc` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (services) |  | sceKernelConvertLocaltimeToUtc |
| 640 | — | — | — | set_uevt | sony | READ: no native FreeBSD 9/11 call; name from the community list `set_uevt` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_set_uevt | M3 (services) |  | __sys_set_uevt |
| 641 | — | — | — | get_cpu_usage_proc | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_cpu_usage_proc` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelGetCpuUsageProc2, sceKernelGetCpuUsageProc, sceKernelGetCpuUsageThread |
| 642 | — | — | — | get_map_statistics | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_map_statistics` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelInternalGetMapStatistics |
| 643 | — | — | — | enable_dmem_aliasing | sony | READ S02; MEASURED VM | S02 |  | sceKernelEnableDmemAliasing, sceKernelEnableDmemAliasing2, RbhD-epf6c0 (+1) |
| 646 | — | — | — | get_kernel_mem_statistics | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_kernel_mem_statistics` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelInternalGetKmemStatistics |
| 647 | — | — | — | get_sdk_compiled_version | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_sdk_compiled_version` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub get_sdk_compiled_version | M3 (services) |  | get_sdk_compiled_version, sceKernelGetCompiledSdkVersionByPath |
| 648 | — | — | — | app_state_change | sony | READ: no native FreeBSD 9/11 call; name from the community list `app_state_change` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | only a libkernel stub @0x22f0 (none in ATL-88) |
| 649 | — | — | — | dynlib_get_obj_member | sony | MEASURED VM S04 | S04/S05 | yes | dynlib_get_obj_member, sceKernelStopUnloadModule |
| 650 | — | — | — | budget_get_ptype_of_budget | sony | READ: no native FreeBSD 9/11 call; name from the community list `budget_get_ptype_of_budget` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelGetProcessTypeOfBudget |
| 651 | — | — | — | prepare_to_resume_process | sony | READ: no native FreeBSD 9/11 call; name from the community list `prepare_to_resume_process` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | sceKernelPrepareToResumeProcess |
| 652 | — | — | — | process_terminate | sony | READ: no native FreeBSD 9/11 call; name from the community list `process_terminate` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) | yes | sceKernelTerminateProcess |
| 653 | — | — | — | blockpool_open | sony | READ S02 (dmem initialisation) | S02/S05 | yes | blockpool_open |
| 654 | — | — | — | blockpool_map | sony | READ S02 | S02 |  | blockpool_map, sceKernelMemoryPoolCommit |
| 655 | — | — | — | blockpool_unmap | sony | READ S02 | S02 |  | blockpool_unmap, sceKernelMemoryPoolDecommit |
| 656 | — | — | — | dynlib_get_info_for_libdbg | sony | READ: no native FreeBSD 9/11 call; name from the community list `dynlib_get_info_for_libdbg` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_dynlib_get_info_for_libdbg | S04/M2 |  | __sys_dynlib_get_info_for_libdbg |
| 657 | — | — | — | blockpool_batch | sony | READ S02 | S02 |  | blockpool_batch, sceKernelMemoryPoolBatch |
| 658 | — | — | — | fdatasync | sony | READ: no native FreeBSD 9/11 call; name from the community list `fdatasync` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub fdatasync | ? |  | sceKernelFdatasync, fdatasync |
| 659 | — | — | — | dynlib_get_list2 | sony | MEASURED VM S04 | S04 |  | sceKernelGetModuleList, __sys_dynlib_get_list2 |
| 660 | — | — | — | dynlib_get_info2 | sony | READ: no native FreeBSD 9/11 call; name from the community list `dynlib_get_info2` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_dynlib_get_info2 | S04/M2 |  | __sys_dynlib_get_info2 |
| 661 | — | — | — | aio_submit | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_submit` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | only a libkernel stub @0x2450 (none in ATL-88) |
| 662 | — | — | — | aio_multi_delete | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_multi_delete` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | sceKernelAioDeleteRequest, sceKernelAioDeleteRequests |
| 663 | — | — | — | aio_multi_wait | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_multi_wait` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | sceKernelAioWaitRequest |
| 664 | — | — | — | aio_multi_poll | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_multi_poll` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | sceKernelAioPollRequest, sceKernelAioPollRequests |
| 665 | — | — | — | aio_get_data | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_get_data` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | only a libkernel stub @0x24d0 (none in ATL-88) |
| 666 | — | — | — | aio_multi_cancel | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_multi_cancel` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | sceKernelAioCancelRequests, sceKernelAioCancelRequest |
| 667 | — | — | — | get_bio_usage_all | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_bio_usage_all` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostics, chapter 10) |  | sceKernelGetBioUsageAll |
| 668 | — | — | — | aio_create | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_create` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | only a libkernel stub @0x2530 (none in ATL-88) |
| 669 | — | — | — | aio_submit_cmd | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_submit_cmd` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | sceKernelAioSubmitReadCommands, sceKernelAioSubmitWriteCommands, sceKernelAioSubmitReadCommandsMultiple (+1) |
| 670 | — | — | — | aio_init | sony | READ: no native FreeBSD 9/11 call; name from the community list `aio_init` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (files) |  | sceKernelAioInitializeImpl |
| 671 | — | — | — | get_page_table_stats | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_page_table_stats` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub get_page_table_stats | M1 (diagnostics, chapter 10) |  | get_page_table_stats, sceKernelGetPageTableStats |
| 672 | — | — | — | dynlib_get_list_for_libdbg | sony | READ: no native FreeBSD 9/11 call; name from the community list `dynlib_get_list_for_libdbg` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); libkernel stub __sys_dynlib_get_list_for_libdbg | S04/M2 |  | __sys_dynlib_get_list_for_libdbg |
| 673 | — | — | — | blockpool_move | sony | READ S02 | S02 |  | sceKernelMemoryPoolMove |
| 674 | — | — | — | virtual_query_all | sony | READ S02 | S02 |  | sceKernelVirtualQueryAll |
| 675 | — | — | — | reserve_2mb_page | sony | READ: no native FreeBSD 9/11 call; name from the community list `reserve_2mb_page` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelReserve2mbPage |
| 676 | — | — | — | cpumode_yield | sony | READ: no native FreeBSD 9/11 call; name from the community list `cpumode_yield` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (threads, processes) |  | sceKernelYieldCpumode |
| 677 | — | — | — | get_phys_page_size | sony | READ: no native FreeBSD 9/11 call; name from the community list `get_phys_page_size` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (memory) |  | sceKernelGetPhysPageSize |
| 678 | — | — | — |  | sony | READ: no native FreeBSD 9/11 call | ? |  | uepHNAxXJ6s |
| 679 | — | — | — |  | sony | READ: no native FreeBSD 9/11 call | ? |  | iWe19fLnD0Y |

## 6. Console experiments (`tests/experiments/`, expected results empty)

They are built with ps4-abi rules (`build_payload` from `tests/orbis/build.py`; MEASURED: 13 736 and 10 952 B,
with no relocations and no writable bytes).

- `s06_edge.c` (E1): each number of class `freebsd` from libkernel initialization, with an edge input
  (bad fd, NULL, bad code). The FreeBSD 11.4 answer is on every line. In addition `clock_gettime`
  for clocks 0–20 and `clock_getres` for 13–20. A different errno moves the number to `adapter`.
- `s06_umtx_ctx.c` (E2):
  - U1: `_umtx_op` through a libkernel export, only operations that cannot block (0, 1, 2,
    3, 11, 15, 16 and the unknown 27, 40, 100), plus raw 454 from the payload;
  - U2: `getcontext` through a libkernel export and a dump of `mcontext`, from which it is visible which layout
    (9, 11 or 15) Sony fills.

## 7. Numbers

| class | from ATL-88 (349) | libkernel stub only (20) | total |
|---|---|---|---|
| freebsd | 203 | 12 | 215 |
| adapter | 10 | 0 | 10 |
| sony | 131 | 8 | 139 |
| undecided | 5 | 0 | 5 |

Caveats:

- **Class `freebsd` is a compatible shape in 195 cases (MEASURED arity), not behaviour.**
  Behaviour is checked by E1, and only for the initialization numbers.
- Some `freebsd` numbers need a policy, not a translation:
  - `kld*` (304–309, 337, 444), `mount` (21, 22, 378), `reboot` (55), `swapon` (85), `chroot`
    (61) and `ktrace` (45): the Sony process should get a refusal (decision for chapter 03,
    ASSUMED);
  - `fork`/`vfork`/`rfork` (2, 66, 251) must copy or zero the personality's `p_emuldata`.
- 3 `sony` numbers have no name: 678 and 679 are reached through exports without a name (NID
  `uepHNAxXJ6s`, `iWe19fLnD0Y`); 677 is `get_phys_page_size`.

## Steps on the Legion

None.

## Time

About 2.5 hours against a limit of 5 days.
