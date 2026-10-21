# T2 — fork, exec and wait from Orbis (op-s98.9)

2026-10-21, branch `t2/fork-exec-wait`, based on `main` `0f0dc5b`.
**Status: ADR-013 accepted; step 1 split implemented, host checks passed; kernel/full VM gate
pending supervisor.** Sections 1–6 retain the earlier investigation and design-gate history.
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
