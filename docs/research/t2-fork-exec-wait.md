# T2 — fork, exec and wait from Orbis (op-s98.9)

2026-10-21, branch `t2/fork-exec-wait`, based on `main` `0f0dc5b`.
**Status: ADR-013 accepted; step 1 split implemented; step 2 (fork gate, live 2/7/59/66/251)
implemented and measured in the VM gate below; S24 re-run r16 recorded below.** Sections 1–6 retain the
earlier investigation history.
Labels follow [T2 process type flags](t2-proc-type-flags.md): **MEASURED** means observed in a
VM run of this task, **READ** means source or an earlier static reading, and **ASSUMED** means
unverified. No VM was run for this task. No Sony binary, bytes, disassembly or decompiled code
are included; firmware was not read and no console was contacted.

## 1. Question

Which flags do SysCore's two rfork calls pass, and how does the child exec? Can the accepted
non-shared-VM fork design unblock ShellCore and fs_cleaner?

[S24 section 10](s24-syscore-blockers.md#10-re-run-2026-10-21-op-mol10-ipmi-op-0x10) records
two missing 251 calls and a missing wait4 in r14. Its printed zero arguments are not evidence
that the caller passed zero flags.

## 2. Method and evidence

**READ, tracer:** `syscalls.master` leaves 251 unimplemented, and generated
`orbis_systrace_args.c` has no case for it (the default reports zero decoded arguments).
`syscore_guest.sh` previously saved the provider's `arg0..arg5`, rather than user registers.
Consequently the r14 lines cannot establish flags. The two calls occur near 2364 and 2368 ms
in `$MAKEOBJDIRPREFIX/s24/runs/r14-op10-decode/trace.txt`.

**READ, orbdata:** read through git at the lock in `contracts/orbdata.lock`,
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`. Relevant facts (referenced, not duplicated):

- `measured/ps4/libkernel/core.json#functions.bSDxEpGzmUE`: the rfork_thread wrapper;
  libkernel_sys+0x470, syscall site +0x483. This is not a thin rfork wrapper.
- `measured/ps4/libkernel/core.json#functions.qIjSKZfWk5I`: sceKernelSpawn;
  libkernel_sys+0x35f00, rfork_thread call +0x35f7e. The recorded analysis ends with
  `budget_exhausted`; it does not establish the full child path or the flags of both r14 calls.
- `measured/ps4/libkernel/core.json#functions.kdguLiAheLI`: the execve syscall wrapper.

**READ, earlier static analysis:** [S23 section 3](s23-syscore-boot.md#3-mechanisms-and-file-tree-with-error-tolerance),
the ShellCore spawn row, identifies SysCore+0x1f26 and child exec at SysCore+0x23db. That row
already identifies a flag word containing RFMEM. This is earlier static evidence, not a new
measurement of the r14 registers. The FreeBSD flag definitions used for comparison are
`sys/sys/unistd.h` at `tools/pins` commit `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`.

**Result:** the existing evidence triggers the requested stop condition: SysCore's ShellCore
spawn uses shared VM, outside the approved implementation scope. Its child path is reported
as ordinary execve 59 by S23; the fs_cleaner flags and child path remain unestablished.
Do not implement a guessed flag translation or silently substitute a copying fork.

The S24 guest driver now records 251's six raw argument registers, low 32-bit flags, thread ID
and instruction pointer, matching both the missing and future live syscall names. It also
records 59's registers and path at entry, including while 59 is missing. Existing process
create/exec/exit probes remain available for child correlation. `syscore_explore.py` stages
this guest script; no change to its Python orchestration is needed.

## 3. Decisions retained and work deferred

The accepted G1 mechanism remains an SCE `process_fork` event handler, gated on the parent's
Sony sysvec; D3 remains a freestanding native FreeBSD fixture. The existing decision to reject
RFMEM has not been changed. No new named errno is selected before the scope is resolved.

The following implementation decisions remain deferred, rather than claimed as tested:

- **Pool reservations:** [T1 memory](t1-memory.md#known-gap-fork-for-op-s989) requires preserving
  metadata/accounting with shared objects or refusing fork while a reservation exists. Dropping
  records alone would let child mprotect expose uncommitted pool pages. No policy was selected.
- **Direct memory:** [dmem design](m3-dmem-design.md#flexible-budget-separate-reservation-from-charging)
  has a prerequisite immediately before its flexible-budget section: shared direct domains need
  cross-vmspace revocation, stable membership and locking before fork is enabled. This must be
  reviewed together with shared VM support; copying only dynlib state is insufficient.
- **Stack accounting:** [S07](s07-16k-boundaries.md#vm_ssize-after-fork) records that copying VM
  loses `vm_ssize` accounting for the fixed Sony stack. The layout survives, but stack accounting
  needs handling at the proper fork stage. No correction or Sony inheritance rule is claimed.

**ASSUMED:** neither r14 call is identified solely from its timestamp. The first is plausibly
ShellCore and the second fs_cleaner; supervisor tracing must confirm the flags and correlate
the sites. No additional Sony ABI behaviour is assumed by this change.

The sandbox worker did not run `bd`, as instructed. The requested `bd show op-s98.9` notes
were unavailable through that interface; the linked pool and stack research notes supplied
the recorded gaps. The supervisor must reconcile any additional bead notes before resuming.

## 4. Validation and deferred tests

Host validation (Python 3.14.7):

- `python3 tools/contracts/contracts.py check`: PASS (364 syscalls, 28 structs).
- `python3 -W error -m unittest discover -s tools/contracts -p 'test_*.py'`:
  98 tests, OK. Existing subprocess/file cleanup emitted ignored `ResourceWarning` exceptions.
- `python3 -W error -m unittest discover -s tests/orbis -p 'test_*.py'`:
  320 tests, OK, 3 skipped. Existing build/runner file cleanup emitted ignored
  `ResourceWarning` exceptions. This does not exercise the new DTrace clauses.
- `sh -n tests/orbis/syscore_guest.sh` and `git diff --check`: PASS.

DTrace compilation and the VM remain supervisor work. No kernel was built.

After the design gate is resolved, the implementation must supply:

- P4b: Orbis parent forks, child verifies inherited dynlib state and execs a native FreeBSD ELF.
- P5: independent parent/child dynlib ownership and refcounts across exit, failed exec, successful
  exec and signal death; allocator usage returns to baseline, with no use-after-free.
- P6b: wait and signal between an Orbis parent and its native child, including actual wait status.
- rfork success for the supported flags and the agreed named error for unsupported shared VM.
- Pool/direct-memory ownership and stack accounting cases for the selected policy.
- Live contract anchors for 2, 7, 59 and 251; 20 is already live in this checkout and needs
  reconciliation with its existing start-syscall test.

No contracts were changed or regenerated, and no new guest fixture is represented as passing.

## 5. S24 re-run r15 (supervisor)

MEASURED, run `r15-rfork-args` (image source `0f0dc5b` plus the diagnostic clause of this branch;
`$MAKEOBJDIRPREFIX/s24/runs/r15-rfork-args`). Both 251 calls come from SysCore's main thread
(tid 100089) through the same syscall site (libkernel_sys rfork_thread wrapper, rip
`0x800000485`), about 2 ms apart, and both pass **flags `0x1030`** (`RFPROC | RFMEM | RFCFDG`).
The other argument registers differ only in the second one (`0x88008ac00`, `0x88008ba00`,
ASSUMED the child stacks given to rfork_thread; FreeBSD's rfork takes only the flags). Both calls
still return `ENOSYS` (errno 78), no execve 59 is reached, and SysCore ends with status 138
(SIGBUS), as in r14. No DTrace errors or drops were reported.

So the fs_cleaner spawn uses the same flags as the ShellCore spawn of S23 (ASSUMED that the
two calls are ShellCore and fs_cleaner in this order, from r14's error messages).

## 6. Suggested architecture follow-up

Supervisor only: chapters 03 and 06 should reconcile the RFMEM rejection with the S23 caller
evidence; chapter 04 should describe eventual dynlib fork ownership; chapter 05 should document
the selected pool/direct-memory and stack accounting policy; chapter 12 should list P4b/P5/P6b
once implemented and measured. No architecture or ADR file was changed here.

## Step 1: sce_aspace split

2026-10-21, op-s98.9.1. Implements only ADR-013 point 1's structural split; fork, syscall
contracts, error codes, diagnostic messages and mapping behaviour are unchanged. No new Sony
ABI behaviour is assumed. `sce_vm.c` keeps its name.

| Owner | Fields |
|---|---|
| `sce_aspace` dynlib | `objs`, `next_handle` |
| `sce_aspace` TLS | `next_tls_index`, `static_tls_size`, `static_tls_align` |
| `sce_aspace` startup | `startup_error`, `startup_done` |
| `sce_aspace` memory | `mmap_attrs`, `dmem[]`, `bpool` |
| `sce_aspace` synchronous 477 context | `dmem_mapper`, `dmem_map_len`, `dmem_map_offset`, `dmem_map_flags`, `dmem_map_direct`, `dmem_map_pool` |
| `sce_proc` identity/diagnostics | `authinfo`, `ptype`, `proc_type_flags`, `title`, `appinfo`, `clock_logged` |
| `sce_proc` kernel-object handles | `evf`, `sema`, `ipmi`, `namedobjs`, `events`, `net_p2p_seed`, `net_p2p_seed_set` |
| Lifetime infrastructure | Both have their own `lock` and refcount(9) `refs`; `sce_proc` owns an immutable `aspace` pointer |

A fresh `sce_proc` allocates an aspace with one owning reference before publishing it in
`p_emuldata`. Existing exec/exit hooks still detach process state; its last process reference
now drops the aspace reference. The last aspace reference destroys the same dmem ownership,
dynlib objects and mmap metadata previously destroyed by `sce_proc_release`. VM mappings keep
their own backing-object references. A losing lazy-initialization allocation releases both
objects. Nothing shares an aspace in production yet.

Access rule: the current process borrows `sp->aspace` through `sce_proc_get`; an external reader
uses `sce_proc_hold` under `PROC_LOCK`, drops `PROC_LOCK`, then uses the pointer. That process
reference pins the immutable pointer. To retain the aspace beyond the process reference, call
`sce_aspace_hold` before releasing the process reference, then `sce_aspace_release` when done.

Lock order: `sce_proc.lock` **before** `sce_aspace.lock` when both are needed (the exec load and
identity-policy path), before vnode/VM/object locks. Dynlib, dmem, bpool and mmap paths now use
only the aspace lock; identity and handle paths retain the process lock. Sony events retain
knlist locking and clock logging retains atomics. Synchronous 477 callbacks check the aspace
lock and mapper thread without reacquiring it. Final destruction holds neither object's sx.
Debugger readers still hold a process reference and try-lock the aspace under `allproc_lock`.

Fields needing classification care: `clock_logged` tracks diagnostics for a process, not pages,
so stays; `net_p2p_seed_set` follows the process's P2P seed. The transient mapper thread and
`dmem_map_*` describe admission to a mapping transaction and move together with its lock and
memory domain, as explicitly required by ADR-013. `dmem` remains called a process domain in
the existing interfaces, but its page accounting belongs to the aspace. No field remains
unresolved, and no additional design decision was needed. Budget membership has no standalone
field in the current structure; this split does not introduce one.

Host validation (Python 3.14.7; kernel and full VM/WITNESS gate are supervisor work):

- `python3 tools/contracts/contracts.py check`: PASS (364 syscalls, 28 structs).
- `python3 -m unittest discover -s tools/contracts -p 'test_*.py'`: 98 tests, OK.
- `python3 -m unittest discover -s tests/orbis -p 'test_*.py'`: 324 tests, OK, 3 skipped.
- New lifetime coverage executes production allocation/hold/release/destruction with host
  primitives: initial state, several holds, final release of dynlib/metadata/dmem, process-reader
  and independent aspace holds across detach/new image, concurrent refcount churn, and surviving
  VM-object ownership. `host/aspace_lifetime.c` repeats the lifetime under ASan/UBSan with no
  use-after-free or undefined-behaviour report; allocation counts return to zero each cycle.
- `git diff --check`: PASS. Existing subprocess/file cleanup ResourceWarnings remain in the
  host suites. No kernel or VM run, console contact, `bd`, commit or push was performed.

## Step 2: fork gate and live fork, exec and wait

2026-10-21, op-s98.9.2, branch `t2/fork-step2`, based on `cfaaa47` (the ADR-013 amendment).
Implements ADR-013 points 1–5 with the fork gate of its 2026-10-21 amendment. The READ evidence
that led to the amendment is kept below the description of what was built.

### What was built (READ: the code of this branch)

- **Fork gate** (`sce_aspace.fork_copies`, under the aspace lock). Every path that changes
  address-space state takes the exclusive lock through `sce_aspace_xlock()` (`sce_fork.c`):
  `sx_xlock_sig`, then `sx_sleep(..., PCATCH, "scefork")` while the gate is closed. An
  interrupted acquisition or wait returns the errno of `sx_xlock_sig`/`sx_sleep` (`EINTR`, or
  `ERESTART` when the handler has `SA_RESTART`, as for any FreeBSD interruptible sleep) without
  the lock and before any change. Copying forks have priority: a mutator waits while any copying
  fork is in progress, so back-to-back copying forks can delay mutators indefinitely (accepted;
  the measured Sony callers fork with `RFMEM`). Callers: 477 mmap (whole synchronous dmem/pool mapping), 73 munmap,
  74 mprotect, 379 mtypeprotect, 588 mname, dmem and pool ioctls (`/dev/dmem*`, 653 fd),
  654/655 pool map/unmap, 594 load, 595 unload, 599 process-needed-and-relocate. Each keeps the
  lock across its VM change. Readers (591, 592, 593, 608, 649, debugger) keep the shared lock
  and do not wait for the gate. The exec image activator locks a fresh, unshared aspace
  directly.
- **Adapters** 2 `fork`, 66 `vfork`, 251 `rfork` (`sce_fork()`). Without `RFMEM`: take the lock
  interruptibly, refuse with the named error (below), increment the gate counter, drop the lock,
  call `fork1`, then retake the lock (uninterruptibly; no holder waits on anything the forker
  holds), decrement and `wakeup` at zero. Every `fork1` result, error or not, reopens the gate.
  With `RFMEM` (66, and 251 with `RFMEM`): `fork1` directly. 251 accepts `RFPROC` plus any of
  `RFMEM`, `RFCFDG`, `RFFDG` and nothing else (`RFFDG|RFCFDG` together is refused, as in
  `fork1`); any other value logs `rfork: unsupported flags` through `sce_unsupported` and
  returns `EINVAL`.
- **Named error, ADR-013 point 4.** A copying fork while any direct-memory allocation exists in
  the aspace (a pool expand is such an allocation) or any pool reservation mapping exists logs
  `fork: copy with live dmem or pool reservation` and returns `EBUSY` before `fork1`; no child
  is created. The errno is a project choice (ASSUMED), not a measured Sony value.
- **`process_fork` handler** (`sce_process_fork`, only for parents on the Sony sysvec). It
  allocates the child's `sce_proc`, copies identity (authinfo, process type, 612 flags, title
  profile, appinfo) under the parent's process lock in shared mode, drops it, then either takes
  a new reference on the parent's aspace (`RFMEM`) or deep-copies it under the aspace lock in
  shared mode (objects with their dynlib-data copy and all pointers into it rebased, TLS and
  start-up state, mmap attributes; direct-memory domains empty with their capacities; the
  synchronous 477 context and the gate start empty). It asserts that the gate is closed for a
  copy and that the memory pool is empty (`bpool.total` and `committed` zero, tied to the
  named-error check). Handle tables (evf, sema, IPMI, named objects, Sony event knlist, P2P seed) start empty.
  For a copy it sets the child's `vm_ssize` to the parent's, read under the parent's map read
  lock (`vm_map_growstack` changes it under the map lock), because `vmspace_fork` counts only
  grow-down entries and the fixed Sony stack has none (S07). The child state is published in
  `p_emuldata` under the child's process lock, unconditionally: the field lies outside `fork1`'s
  zero and copy ranges, so it holds whatever the `proc_zone` item last held; exit hooks clear it
  and no other `process_fork` handler acts on a Sony parent, so that value is never owned state.
  The handler cannot fail.
- **Live records:** 2, 66, 251 adapters; 7 `wait4` and 59 `execve` pass through to FreeBSD.
  37 `kill` stays missing: the op-gf6.21 check keeps it unavailable until Sony signal return
  (416/417) exists, and ADR-013 point 5 does not list it, so P6b uses a signal from the native
  child instead (below). Exec and exit drop the process's aspace reference through the existing
  hooks.

Lock order is unchanged (process → aspace → vnode/VM). `fork1` may single-thread the parent
(`SINGLE_BOUNDARY`) while it holds no Sony lock; a sibling blocked at the gate sleeps with
`PCATCH` and is reached by the boundary.

### READ: the accepted handler cannot reject a copying fork

The local FreeBSD checkout matches `tools/pins`, commit
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`. Its flow is:

1. `sys_fork` and `sys_rfork` call `fork1` (`sys/kern/kern_fork.c`).
2. `fork1` can return errors and unwind the unpublished process and VM at `fail2`.
   For a copying fork it calls `vmspace_fork` at line 1112. Later resource checks can
   still fail. It calls `do_fork` at line 1163 only after those checks succeed.
3. `do_fork` returns `void`, publishes the child in process lists, attaches its VM with
   `vm_forkproc`, then invokes `process_fork` at line 783. The nearby comment explicitly
   places this after fork can no longer fail. `forklist_fn` also returns `void`
   (`sys/sys/eventhandler.h`). Setting a child error or killing it here would not return
   the required named error to the parent and would expose a child that should not exist.
4. Neither `struct fork_req` nor `struct sysentvec` provides a fallible callback around
   the VM copy. `sv_set_fork_retval` changes the child's register result, not fork admission.
   ADR-011's register and `tools/pins` have no fork admission/snapshot hook.

### READ: a syscall precheck alone is insufficient

Dmem allocation/release, pool operations, dynlib changes and mmap metadata use
`sce_aspace.lock`. Checking that there is no live dmem or pool reservation, releasing that
lock, and calling native fork leaves a window for another parent thread or an existing
RFMEM peer to create one before `vmspace_fork`. Checking only in `process_fork` is too late
to return an error. Independently, cloning metadata in the handler after the VM copy lets
a concurrent load/unload or mapping operation produce metadata from a different instant
than the child's mappings. Single-threading the parent alone does not stop an RFMEM peer.

Carrying the existing Sony locks across the entire `fork1` is not an established safe
alternative. `fork1` can call `thread_single(SINGLE_BOUNDARY)` when it cannot immediately
acquire `pg_killsx` (lines 1040–1052). A sibling blocked on a Sony `sx_xlock` held by the
forking thread cannot reach that boundary; `thread_single` waits for siblings, and
`weed_inhib` can abort only interruptible sleeps (`sys/kern/kern_thread.c`). Also, taking
the process identity lock in the handler while already holding the aspace lock would
violate the documented identity-before-aspace order. This worker did not introduce a
new quiescing or lock-handoff protocol to work around these constraints.

The missing boundary must both permit refusal before child publication and synchronize
the Sony metadata snapshot with `vmspace_fork`, with cleanup on every failure path and
without holding Sony locks while waiting for siblings to reach a syscall boundary.
A generic FreeBSD prepare/finish hook around VM duplication is a candidate for supervisor
review and registration in ADR-011, not an accepted or implemented design. Alternatively,
the owner can approve a reviewed `sys/compat` synchronization design. The existing
`process_fork` handler can remain the final child-state publication mechanism. No new
FreeBSD hook is authorized by this note; architecture and ADR files are unchanged.

The amendment of 2026-10-21 resolved this design gate inside `sys/compat` (no FreeBSD hook);
the section above is what was built.

### Tests

Host (Python 3.14.7, clang with ASan/UBSan), MEASURED on this branch:

- `tests/orbis/test_fork.py` compiles the production `sce_fork.c`, aspace lifetime, dmem
  init/destroy and named-object code against kernel doubles and runs 100 cycles: copy (deep
  pointer rebasing, independent appinfo and dynlib data, `vm_ssize`), share (`RFMEM` reference,
  exec drops it), empty handle tables, `fork1` failure reopens the gate, `EINVAL` for unsupported
  flags, `EBUSY` with a dmem allocation or pool reservation and no `fork1` call, interrupted lock
  and gate wait return the sleep's own errno (`EINTR` and `ERESTART` both tested) without the
  lock, and a mutator blocked at the gate while the
  handler copies (parent sees the mutation, child does not); allocation counts return to zero.
- `test_mmap_bits.py`, `test_dmem.py`: an interrupted gate changes neither VM nor metadata.
- `test_fork_guest.py`: the guest oracles reject absent, partial, failed or timed-out output.
- `python3 tools/contracts/contracts.py gen` (no change) and `check`: 364 syscalls, 28 structs, ok.
  `tools/contracts`: 98 tests OK. `tests/orbis`: 333 tests OK, 3 skipped.

Guest (`tests/orbis/fork_guest.py`, group `fork`; fixtures `fork_orbis.c`, `fork_child.S`,
`fork_native.c`, `fork_driver.c`), MEASURED in the VM of the full gate below. A missing line,
a `FAIL`, a non-zero exit or a timeout fails the check; every `check()` name in `fork_orbis.c`
is required.

- **P4b:** an Orbis parent loads its own module twice; `fork` (2) and `rfork` with its own child
  stack (`0x1030`, a local `rfork_thread`-style wrapper) create children that list modules with
  592, resolve and call a symbol through 591 in every listed module, see the parent's private
  page, fail an exec of a missing path with `ENOENT` keeping their state, then exec a
  freestanding FreeBSD ELF (D3) that proves the native table (591 is `setcred` there) and exits
  23. The parent reads the copy child's appinfo before its exec (its Sony identity was published
  by the fork handler). The copy child's `ki_ssize` equals the parent's and is not zero
  (removing the handler's `vm_ssize` line makes this fail with status 76, MEASURED).
- **P5:** the copy child unloads a module (its 608 count drops) while the parent's count stays 2;
  the fixture runs once to prime, three more times, then the stress run; `vmstat -m` `sce_dynlib`
  InUse is equal before and after (copy, share, exec, exit, signal death of a Sony child).
- **P6b:** `wait4` returns `23 << 8` for native exits. In the signal case the Orbis parent blocks
  `SIGUSR1` (340); its native child (after `NOTE_EXEC`) sends `SIGUSR1` to the parent with native
  37 and then `SIGTERM` to itself; the parent sees `NOTE_EXEC` and `NOTE_EXIT`, `wait4` gives
  status 15, and 345 `sigtimedwait` consumes signal 30 with the child's pid in siginfo.
  `NOTE_EXEC` and `NOTE_EXIT` are required for every spawn; `wait4(WNOHANG)` then reports
  `ECHILD`. Sony children (copy and `0x1030`) that `SIGTERM` themselves (432/433) give status 15
  and leave the parent's modules usable.
- **Shared aspace:** the parent loads a module after the `0x1030` child exists; the child finds
  it through 592/591 before its exec.
- **Handle tables:** every child gets `ESRCH` for the parent's event flag (544); the parent's
  flag keeps working.
- **Named errors:** 251 with `0`, `RFPROC`, `RFMEM`, `RFPROC|RFFDG|RFCFDG`, `RFPROC|0x4000`
  returns `EINVAL` and no child exists; `fork` with a live 16 KiB dmem allocation, and with
  a pool reservation (653 + 477), returns `EBUSY` and no child exists. 251 with `RFPROC|RFFDG`,
  `RFPROC|RFCFDG`, `RFPROC|RFMEM`, `RFPROC|RFMEM|RFFDG` and 66 `vfork` succeed.
- **Gate under load:** a native driver puts `fork_orbis stress` in its own process group and
  sends `SIGCONT` to the group in a loop; inside, a second thread (455) loops 594/595 while the
  main thread makes copying forks whose children check every listed module's symbol is mapped
  executable in their copy. The first 32 rounds load fresh module objects; later rounds hold a
  reference, so load/unload only count references and the object table stays bounded. Rounds
  continue until DTrace (fbt) has shown both a `scefork` sleep with `PCATCH`
  (`FORK-GATE-WAIT 256`) and `fork1`'s `thread_single(..., SINGLE_BOUNDARY)` (`FORK-SINGLE 2`) in
  that process; the runner then creates a stop file. The fixture stops by itself after 60 s,
  the driver is bounded at 90 s. The runner prints both counts and fails with a message naming
  the event it did not see. Neither event can be forced deterministically from user space:
  `FORK-SINGLE 2` needs `fork1`'s `sx_try_slock(pg_killsx)` to lose to the driver's group kill,
  and the gate sleep needs the mutator to arrive while a copy is in progress; the loop makes
  them likely, not certain. MEASURED in the full gate run `20261021-232418`: 62 rounds, 38 gate
  sleeps, 23 boundary single-threadings.

Full gate, MEASURED: `OP_PS4_FW=… OP_TITLE_APP=… OP_TITLE_REQUIRED=1 tools/check.sh all` from
this worktree (build and image from the same tree), run `20261021-230748` and, after the review fixes, run `20261021-232418`: exit 0, 217 orbis
checks passed (213 before; four new fork checks), contracts: 202 named live-record checks
passed. No panic or hang. The gate kernel (`kernel/conf/OPENPROSPERO`, GENERIC of stable/15)
has neither WITNESS nor INVARIANTS: the lock order and the handler's closed-gate KASSERT were
not checked at run time (READ only).

**ASSUMED / not measured:** Sony's own handle-table inheritance for a spawned child and its
accounting of direct memory after a copying fork (ADR-013 open questions); the `EBUSY` and
`EINVAL` values; that a guest without a writer for appinfo (no `sceKernelSetAppInfo` path is
implemented) cannot observe a child's appinfo write, so appinfo independence is covered by the
host test only.

### S24 re-run r16 (supervisor)

MEASURED, run `r16-fork` (kernel and image built from `bcfeb47`,
`$MAKEOBJDIRPREFIX/s24/runs/r16-fork`, `--wait 60`).

- Both 251 calls (flags `0x1030`, as in r15) now succeed: SysCore's main thread creates
  children 1296 and 1297, about 4 ms apart.
- Each child, still in the shared address space, first writes its own appinfo through
  `sysctl` `kern.proc.appinfo.<own pid>` (MIB 1.14.35.pid, 4 levels, a write) and gets `EPERM`:
  `sce_sysctl.c` serves this node read-only. It then opens `/dev/deci_stdin`, gets `ENOENT`, and
  exits (`proc exit reason 1`). No child reaches `execve` 59. S23 section 3 (READ) says a failed
  console or deci open aborts the spawn; whether a retail console opens the deci devices at all
  is not established here.
- SysCore's `wait4(-1, …, 0)` then returns `ECHILD`. ASSUMED: the children were already reaped
  because of SysCore's `SIGCHLD` disposition; not checked.
- SysCore continues to the IPMI server start (op 0x10 as before), then a `SIGBUS` (signal 10)
  in its main thread ends it with a core, as in r14 (op-mol.15). The spawn failures and the
  SIGBUS are not shown to be related.
- No DTrace errors or drops reported. Other missing calls on the way: 22 `unmount`, 454, 609
  budgets, 378, 85, 122 (all as in r14 or withheld).

Next blockers for the spawn, filed as beads: the appinfo write through `kern.proc.appinfo`, and
the deci/console devices the child opens before `execve`.
