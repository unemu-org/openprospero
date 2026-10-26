# 06 — Processes, threads, signals, events

## Goal

Sony processes and threads are plain FreeBSD `proc` and `thread`. The personality adds only what
Sony semantics differ in: syscall numbering, process attributes, event queues with Sony filters, and
the pthreads extensions that libkernel expects.

## Decisions

- **Threads are FreeBSD kernel threads** (`thr_new`), with no scheduler of their own. Sony priorities
  and affinity map to `rtprio`/`cpuset` where the semantics match *(priorities: recorded, not enforced;
  see the 2026-10-22 amendment)*.
- **umtx:** syscall 454 adapts libkernel's operation family 2–23 through FreeBSD's own umtx
  dispatcher, with a small exported entry hook (ADR-011). Priority-protect mutexes, SET_CEILING and
  ROBUST stay unsupported. Counted condition signalling and the Sony extension flags are ASSUMED until
  measured on the console (op-mol.21, `docs/research/t2-umtx.md`).
- **Event queues (equeue) are kqueue** (S03 (`op-5ry.7`), confirmed by reading libkernel 11.00).
  `sceKernelCreateEqueue` = `kqueue` (362) + `namedobj_create` (557); the equeue handle is a u64: the
  kqueue fd in the lower 32 bits, the named object id in the upper ones. `DeleteEqueue` = 558 +
  `close`. Each Add/Delete/Trigger is one change through `kevent` (363) with the 32-byte FreeBSD 11
  `kevent` and FreeBSD `EV_*` values; `WaitEqueue` computes the limit in microseconds. **Without
  557/558 equeue does not work**: libkernel closes the kqueue when `namedobj_create` fails.
- **Named objects 557/558 (op-gf6.6, `docs/research/m3-namedobj.md`):** only for Sony processes, a
  table per process in `sce_namedobj.c`, freed on `exec` and `exit`. IDs are in the range 1–0xffff and
  are reused from the smallest free one, because libkernel packs the id as `id | 0x1010000` and reads
  16 bits when deleting. The limit of 1024 objects, names up to 255 bytes and the error codes are
  assumptions; the note describes a console experiment that will measure them.
- **Sony filters:** −11 user (FreeBSD), −7 timer (FreeBSD), −13 display (VideoOut; the type sits in
  bits 63:48 of the ident: 6 flip, 7 vblank), −14 graphics (`sceGnmAddEqEvent`; ident = event id),
  −15 high-resolution timer, −20 GPU exception, −23 cpumode. Registration goes only through `kevent`
  with (filter, ident), without ioctl and without a device fd; the `gc` and `dce` drivers report
  events through `sce_event_post()`. −13, −14 and −15 collide with `EVFILT_EMPTY`, `EVFILT_JAIL` and
  `EVFILT_JAILDESC` of FreeBSD 15, and −20 and −23 lie outside the filter table.
- **Implementation (no changes in the FreeBSD tree; decision ADR-011 after hardening `op-5xv.6`):**
  adapter 363 translates Sony filters into one free slot (−12, `EVFILT_SENDFILE`, unused in
  `stable/15`) and folds the filter into the top byte of the ident: `ident ^ (t << 56)`, with t = 12,
  13, 14, 19, 22 for −13, −14, −15, −20, −23. The filter and ident come back from `ext[]` on read.
  The folding is one-to-one, because the adapter rejects with `EINVAL` any ident outside the proven
  range (`docs/research/harden-personality.md`):
  - filters raised by the kernel require a top byte of 0;
  - −15 (HR timer) requires an ident that is an int32 sign-extended value.
  All known Sony idents fit these conditions (GNM ids, display `type << 48 | port << 40`, GPU
  exception 0, int timers). We do not make a hook in `kern_event.c`. We come back to it only when
  Prospero needs more filters or when FreeBSD starts using `EVFILT_SENDFILE`.
- **Signals:** numbering and the `ucontext` layout as in FreeBSD amd64, until a measurement shows a
  difference. `mcontext_t` is 800 B in 9, 11 and 15, but the free fields changed meaning (11:
  `mc_flags`, `mc_xfpustate`; 15: `mc_tlsbase`); which layout Sony fills is decided by the experiment
  `s06_umtx_ctx` (S06). `sigprocmask` (340) is among the first ten syscalls.
- **FPU state (op-5ry.35, MEASURED by `t1_mxcsr`, `docs/research/t1-mxcsr.md`):** a PS4 11.00
  title starts with MXCSR 0x9fc0 (FreeBSD's 0x1f80 with FTZ and DAZ) and x87 control word 0x037f, in
  the main thread and in threads from `scePthreadCreate` and `pthread_create`. The same libkernel
  shows 0x1f80 under FreeBSD's rules, so the console kernel sets it. The Orbis sysentvec seeds that
  state where FreeBSD loads its initial one: `sv_setregs` (exec) and `sv_sendsig` (a handler starts
  with a fresh state; the value inside a handler is ASSUMED). New threads (`thr_new`) and fork
  children copy their creator's state, as in FreeBSD (`copy_thread()`); native processes keep
  0x1f80. Without it `strtod` of libSceLibcInternal returns subnormals where the console returns 0.
- **TLS and `fsbase`:** `amd64_set_fsbase` through `sysarch` (165), as in FreeBSD. Needed from the
  first Sony process with TLS, because libkernel sets up TLS (chapter 04, S04).
- **Logging from userspace:** syscall 601 (`mdbg_service`, `rdi = 7`) is the channel through which
  processes write to klog; it feeds into tracing (chapter 10).

## Elements

| Element | Location |
|---|---|
| `sce_event.c`: Sony kqueue filters | `sys/compat/sce` |
| `sce_thread.c`: thread extensions | `sys/compat/sce` |
| `sce_mdbg.c`: syscall 601 | `sys/compat/sce` |
| `sce_umtx.c`, `sce_evf.c`, `sce_sema.c`: Sony umtx, event flags, semaphores | `kernel/sys/compat/sce` |
| `sce_thread_suspend.c`: syscalls 632/633/634 | `kernel/sys/compat/sce` |

## Interfaces

- To the GPU and VideoOut runtime: triggering kqueue events (EOP, flip) from the kernel after a
  completion message (chapter 09).
- To the supervisor (planned, ADR-010 amendment): plain `procctl`, `wait6`, kqueue `EVFILT_PROC`.

## What we do not do

- We do not write our own scheduler or our own synchronization primitives in the kernel.
- We do not emulate the cores reserved for the system on the console; any CPU limits are `cpuset`.

## Unknowns

- Equeue and Sony filters: S03 (`op-5ry.7`).
- Thread syscalls and umtx: S06 (`op-5ry.10`).


## Amendments

- **2026-10-22, CPU sets (op-mol.15, owner decision).**
  - **What SysCore does.** It calls `cpuset_getid` on its own set, then `cpuset_setaffinity` with the system mask `0xc0` (`0xe0` in expand mode). It aborts if that fails.
  - **Retail (MEASURED, `tests/experiments/t2_cpusets.expected`).** The root set is `0xff`. System processes live in set 2, which is `0xc0`. Budget kind 4 gives game processes `0x3f`.
  - **Our implementation.**
    - Each Orbis exec moves the process from the jail's root set into a jail-local child set, using native `cpuset(2)` semantics. Administrator-assigned children and 485 assignments are kept across exec.
    - Set ids are the native ids visible in the jail, so `getid` output can be passed straight to `setaffinity`.
    - Orbis `setaffinity` intersects the mask with the jail's CPUs and performs a native update. Empty intersections, protected roots and missing privileges keep their native errors.
    - No privilege is relaxed and no FreeBSD patch is needed.
  - **8 vCPUs.** Every VM that runs Sony code has 8 vCPUs, like the PS4, and the gate and S24 refuse fewer.
  - **Not yet done.** Remapping the PS4's 8 logical cores onto hosts with fewer CPUs is a separate bead.
  - Research: `docs/research/t2-cpuset.md`.

- **2026-10-22, Sony thread priorities (op-mol.12, owner decision: option B).**
  - **The problem.** SysCore creates threads with Sony FIFO or RR classes at priorities 256–767. In a jail, native `thr_new` refuses them, because `PRIV_SCHED_SETPOLICY` is denied to every jailed process.
  - **The adapter.** Syscalls 455 (`thr_new`) and 466 (`rtprio_thread`) run these threads as normal timeshare threads. The Sony class and priority are recorded per thread for readback, and the thread name passed in `thr_param.spare[0]` is applied before userspace starts.
  - **This is an approximation.** Sony priorities are recorded, not enforced. A native process that changes the scheduling of a Sony thread can leave a stale readback; that limitation is documented.
  - **Not done here.** Real FIFO/RR would need an `allow.sched_rt` hook (ADR-011). It is a separate bead, prioritised by whether this approximation is enough.
  - Research: `docs/research/t2-thr-new.md`.

- **2026-10-26, Sony thread suspend, resume and context (op-mol.81).**
  - **What uses it.** Mono's stop-the-world in ShellUI suspends every managed thread with syscall 632, reads its registers with 634 and resumes it with 633.
  - **Retail (MEASURED, `tests/experiments/t2_thread_suspend.expected`).** Suspending a thread blocked in a syscall returns at once and does not interrupt its wait; a spinning thread is stopped in about 1 ms. A signalled object does not wake a suspended thread before 633. A nested suspend and a resume of a thread that is not suspended return EINVAL; suspending yourself returns EDEADLK.
  - **Our implementation.** `kernel/sys/compat/sce/sce_thread_suspend.c` parks the target at its next return to user space through an AST. A thread asleep in a syscall counts as suspended immediately, and 634 returns the context published at syscall entry. A wait that ends while the thread is suspended does not return to user space before 633.
  - **S24.** r98 runs to the end with no ShellUI thread left in `scesusp`.
  - Research: `docs/research/t2-thread-suspend.md`.

## Sources

- orbsdk `abi/orbis_abi.h`; orbis-compat README §2 (Sony pthreads: attributes as 8-byte pointers).
- ps4-abi-console-run `abi-core/runtime/ps4abi.c` (syscall 601).
- `.research/kernel-interfaces-survey.md` (frequency of the numbers).
