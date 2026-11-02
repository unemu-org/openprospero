# ADR-013 — Sony process state across fork and exec

Status: accepted (owner decision 2026-10-21)

## Context

All Sony per-process state lives in one `struct sce_proc` (`p_emuldata`, one `sx` lock). FreeBSD's
`fork` does not copy `p_emuldata` (`kern_fork.c`, outside the copy and zero ranges), so a child of an
Orbis process has the Orbis sysvec but no Sony state. M1 decided (D2, chapter 03) to copy the
dynlib table in an `EVENTHANDLER(process_fork)` and to reject `rfork(RFMEM)` with a named error
until a Sony caller was known.

That caller is now known. SysCore spawns ShellCore and fs_cleaner through `sceKernelSpawn`, which
calls `rfork_thread` with flags `0x1030` = `RFPROC | RFMEM | RFCFDG` (READ in S23 section 3,
MEASURED in S24 r15, `docs/research/t2-fork-exec-wait.md`). The child shares the parent's address
space until it calls `execve`; the parent waits on a semaphore and on `EVFILT_PROC`.

A copy of the dynlib table is wrong for a shared address space: if the parent loads or unloads a
module while the child still runs, the child's table describes memory that no longer matches.
Other fields of `sce_proc` describe the process, not its memory, and must not be shared.

## Decision

Sony per-process state is split by what it describes, and each class follows its own rule on
`fork` and `exec`. No per-caller exceptions.

1. **Address-space state** (`sce_aspace`, a separate reference-counted object with its own lock):
   the dynlib objects and handles, the TLS layout, the start-up state, the mmap attributes, the
   direct-memory process domain with its mapping context, and the memory pool (bpool).
   - `fork` with `RFMEM`: the child takes a reference to the parent's `sce_aspace` (shared, like the
     shared `vmspace`).
   - `fork` without `RFMEM`: the child gets a deep copy, consistent with `vmspace_fork`.
   - `exec` and `exit`: the process drops its reference; the last reference frees the object.
2. **Process identity** (stays in `sce_proc`): authinfo, process type, 612 flag word, title
   profile, appinfo, budget membership. Every `fork` copies it to the child; `exec` recomputes it
   from the policy as today. A child's writes (appinfo, budget before `exec`) never reach the
   parent.
3. **Kernel-object handles** (stay in `sce_proc`): event flags, semaphores, IPMI, named objects,
   the Sony event knlist, the P2P seed. A child starts with empty tables. ASSUMED, by analogy with
   `RFCFDG`; to be measured on a console.
4. **Copying fork with live memory accounting.** A `fork` without `RFMEM` from a process that holds
   direct memory or a pool reservation returns a named error, because after `vmspace_fork` those
   pages are shared and Sony's accounting rule for that case is unknown. A process without them
   forks normally; the child's `vm_ssize` for the fixed Sony stack is set in the fork handler.
5. **Syscalls.** 2 `fork`, 7 `wait4`, 59 `execve` and 251 `rfork` become live. `rfork` accepts the
   flag combinations Sony uses (`RFPROC` with `RFMEM`, `RFCFDG` or `RFFDG`); other combinations
   return a named error until orbdata shows a caller.

This replaces the M1 D2 rule "`rfork(RFMEM)` is a named error".

## Consequences

- One mechanism (`EVENTHANDLER(process_fork)` plus the existing exec and exit hooks) handles every
  fork flavour (ADR-010); no adapters per syscall.
- The refactor of `sce_proc` touches dynlib, dmem, bpool and the mmap attributes and changes the
  lock order. It lands first as a separate step without a change in behaviour, under the full gate.
- Tests: an Orbis parent forks and the child execs a FreeBSD program (P4b); reference counts and
  no leaks across share, copy, exec, exit and signal death (P5); wait and signal across ABIs
  (P6b); a parent that loads a module while an `RFMEM` child lives, seen by the child; the named
  errors of points 4 and 5.
- Open console questions: the handle tables of a spawned child (point 3) and Sony's accounting of
  direct memory after a copying fork (point 4).

## Sources

- `docs/research/t2-fork-exec-wait.md` (op-s98.9), `docs/research/m1-parallel-abi.md` (G1, G2, D2).
- `docs/research/s23-syscore-boot.md` section 3, `docs/research/t1-memory.md` (fork gap),
  `docs/research/s07-16k-boundaries.md` (`vm_ssize`).
- [03 Personality](../architecture/03-personality.md).

## Amendments

- **Fork gate (2026-10-21, op-s98.9.2).** The `process_fork` handler runs after `vmspace_fork`
  and cannot fail (`kern_fork.c`, `do_fork`), so it cannot raise point 4's named error, and a
  copy taken there can differ from the copied VM if another thread (or an `RFMEM` peer sharing
  the same `sce_aspace`) changes the address space in between. Holding the aspace lock across
  `fork1` is not allowed: `fork1` may call `thread_single(SINGLE_BOUNDARY)`, which cannot stop a
  sibling sleeping uninterruptibly on that lock. Decision, inside `sys/compat` (no FreeBSD hook):
  - `sce_aspace` gets a fork gate, a counter of copying forks in progress, under its lock.
  - Every path that changes address-space state takes the exclusive lock through one helper that
    waits while the gate is closed, in an interruptible sleep (`PCATCH`); an interrupted wait
    returns the error so the syscall restarts. Such a path keeps the lock for the whole change,
    the VM change included.
  - The Orbis adapters for 2 `fork`, 66 `vfork` and 251 `rfork` handle a copying fork (no
    `RFMEM`): take the lock, check point 4 and return its named error, close the gate, drop the
    lock, call `fork1`, then reopen the gate and wake the waiters. With `RFMEM` they call `fork1`
    directly.
  - The `process_fork` handler stays the one place that builds the child's state: identity under
    the process lock, then the copy under the aspace lock in shared mode (or the new reference for
    `RFMEM`). The gate guarantees that the copy matches the state at `vmspace_fork`.


- **2026-10-22 (owner decision, op-mol.13): budget membership set before `exec` survives `exec`.**
  - **Evidence (READ, `docs/research/t2-budgets.md`).** SysCore's spawn path calls budget set (571) in the child between `rfork` and `execve`. The launched service is meant to run in that budget.
  - **Measured on a retail PS4 11.00.** 609 returns the caller's budget id in `rax`, and the budget tables (570) are per budget, not per image.
  - **What changes.** Point 2 said `exec` recomputes budget membership from the policy. That stays the default only for a process that has never been assigned a budget. Membership set explicitly through 571 is identity, not address-space state: it is kept across `exec` like appinfo's owner, and it is copied on fork like the rest of identity.
  - **What does not change.** A child's other pre-`exec` writes stay local to it. The rest of the identity recomputation at `exec` is unchanged.

## Amendment 2026-10-24 (owner decision, op-mol.56)

The firmware launch identity, meaning the sandbox word set through syscall 602 by a system child before chroot and exec, is the one identity field that is not recomputed at Sony exec. Both fork types copy it independently, Sony exec keeps it, and native exec or exit discards it. The image's authinfo and profile are still recomputed at exec, and the syscall-600 preparation is cleared. Details: chapter 07, amendment 2026-10-24 (firmware application launch).

## Amendment 2026-10-25 (userspace evidence, op-mol.70)

Appinfo is also launch identity: SysCore writes the child's 72-byte record before Sony exec,
and ShellCore subsequently reads its first u32 as the application's id. Preserve the opaque
record across Sony-to-Sony exec, independently of image state; native activation starts empty.
Authinfo/profile recomputation and native exec/exit cleanup remain as above. Evidence and
validation: [t2-appinfo-id](../research/t2-appinfo-id.md).

## Amendment 2026-11-02 (owner decision, op-gf6.7, T4 memory profile)

The memory profile (SERVICE or TITLE) and the flexible-memory ledger are class-1 address-space
state in `sce_aspace`: an `RFMEM` child shares them, a copying fork copies them, and exec builds a
fresh address space whose profile is chosen once from the new image's class-2 title identity
(`sp->title`, recomputed at Sony exec). A copying fork copies the parent's flexible charge to the
child (retail behaviour unknown; accepted deviation, chapter 05 amendment of the same date); live
direct memory and pool reservations still refuse a copying fork as before. Design and evidence:
[m3-dmem-design](../research/m3-dmem-design.md) "T4 memory profile design".
