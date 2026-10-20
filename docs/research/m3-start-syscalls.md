# M3: libkernel 11.00 start syscalls (op-gf6.10)

2026-10-20, branch `m3/start-syscalls`. Sources: architecture chapter 03,
[S05](s05-init-libkernel.md), [S06](s06-syscalls-orbis.md),
[S98.17 section 11](s98-17-eboot-blockers.md#11-część-b-przebieg-3),
`tests/experiments/s06_edge.{c,expected}`, the contracts' pinned orbdata
`f35563c2bf5f`, and FreeBSD `03d26200a599` in `tools/pins`.

**READ** means source/static inspection; **MEASURED** refers to the existing
PS4/VM captures, not a new run; **ASSUMED** identifies extrapolation. No VM,
console, network, `tools/check.sh`, commit or remote operation was run here.
No architecture document was changed. Sony files were inspected in place
outside the repository; no binary, disassembly or decompiled code was added.

## Decisions by number

Nineteen `missing` records become `partial`. Every record retains its existing
orbdata stub fact and gets a literal `tests/orbis/images/start_syscalls.c#name`
anchor. `partial` describes the tested startup subset; neither complete Sony
parity nor a successful libkernel-to-main run is claimed. S06's classification
is retained except for the two measured thread-call exceptions below.

| Number | Name | Decision / guest coverage |
|---|---|---|
| 3 | read | Native `sys_read`; known stdin bytes, bad fd → EBADF. |
| 20 | getpid | Native `sys_getpid`; equals the PID of the shell that execs the image. No error case exists. |
| 121 | writev | Native `sys_writev`; two vectors and byte count, runner compares all emitted bytes, bad fd → EBADF. |
| 232 | clock_gettime | Already live, unchanged Sony clock adapter and `clocks.c` anchor from op-5xv.7. Never replace this with native handling of Sony clock 15. |
| 240 | nanosleep | Native `sys_nanosleep`; zero duration, NULL → EFAULT. |
| 253 | issetugid | Native `sys_issetugid`; zero for the ordinary executable. No error case exists. |
| 331 | sched_yield | Native `sys_sched_yield`; success. No error case exists. |
| 340 | sigprocmask | Native `sys_sigprocmask`; save/block/query/restore; how 99 with NULL set succeeds; with a set → EINVAL. |
| 416 | sigaction | Native `sys_sigaction`; install/query/restore SIG_IGN, signals 0/200 → EINVAL. Signal delivery is outside this change. |
| 431 | thr_exit | Native `sys_thr_exit`; a thread made by 455 writes its completion word and its positive TID becomes unfindable through 433. Returning from thr_exit fails. |
| 432 | thr_self | Native `sys_thr_self`; positive TID, NULL → EFAULT. |
| 433 | thr_kill | Orbis adapter over `sys_thr_kill`; self/signal 0 succeeds; translate ESRCH only for id −1, signal 0; invalid signal on self → EINVAL. |
| 434 | _umtx_lock | Native `freebsd10__umtx_lock`, `COMPAT10\|NOPROTO`; owner word becomes the current TID, NULL → EFAULT. |
| 435 | _umtx_unlock | Native `freebsd10__umtx_unlock`, `COMPAT10\|NOPROTO`; clears that word, NULL → EFAULT. |
| 454 | _umtx_op | **Unchanged, undecided, UNIMPL/ENOSYS**; no record. Supervisor proposal below. |
| 455 | thr_new | Native `sys_thr_new`; creates a thread with matching parent/child TIDs; NULL → EFAULT, excessive parameter size → EINVAL. |
| 464 | thr_set_name | Orbis adapter over `sys_thr_set_name`; name self; translate ESRCH only for id −1 after native name validation; bad pointer on self → EFAULT. |
| 466 | rtprio_thread | Native `sys_rtprio_thread`; look up normal priority, function 99 → EINVAL. |
| 478 | lseek | Native `sys_lseek`; rewind regular stdin and read it again, bad fd → EBADF. |
| 482 | shm_open | Native `freebsd12_shm_open`, `COMPAT12\|NOPROTO`; new fd with kernel type SHM, close succeeds and second close → EBADF, NULL path → EFAULT. |
| 487 | cpuset_getaffinity | Native `sys_cpuset_getaffinity`; nonempty current-thread CPU set, bad mask pointer → EFAULT. |

434/435 are additional to the short S05 prototype list in the task: S06 section
4 explicitly includes them in the start-reachable set and E1 measured EFAULT.
The old FreeBSD compatibility handlers supply that behavior without a Sony
adapter. `compat_set="native"` is needed by the FreeBSD generator for these and
482. The contract checker validates `COMPAT_FREEBSD10` and `COMPAT_FREEBSD12`
against the effective OPENPROSPERO/GENERIC configuration. The local object
check also verified the table references those handlers, rather than `nosys`.

## What the error measurements establish

- **340 (MEASURED/READ):** the E1 input was `(99, NULL, NULL)`. FreeBSD checks
  `how` only when `set != NULL`, so success needs no adapter. This measurement
  does not justify accepting arbitrary `how` with a non-NULL set.
- **433 (MEASURED/READ):** E1's "bad id" was −1, signal 0. FreeBSD treats −1
  as every *other* thread, returning ESRCH when there are none. The adapter
  first calls FreeBSD, then converts only this measured ESRCH case to success.
  It retains broadcasting when other threads exist. No claim is made about
  Sony's behavior for arbitrary missing positive TIDs or nonzero signals.
- **464 (MEASURED/READ):** E1 used −1 and the valid name `"x"`. Only ESRCH
  for −1 is converted; native name copying and other errors run first. Extending
  this result to other valid names for −1 is **ASSUMED**. Arbitrary positive
  missing TIDs retain ESRCH until measured.
- **434/435 (MEASURED/READ):** NULL → EFAULT agrees with stable/15's COMPAT10
  handlers. Comparing only FreeBSD 11's obsolete slot would wrongly suggest
  an adapter was necessary.

The new adapters live in `orbis_misc.c` and are referenced only by the Orbis
table. No FreeBSD source or native table was edited. The native test image runs
the same syscall checks, expecting ESRCH for 433/464 instead of Sony success.
Host tests compile the production adapters with substituted native calls and
check delegation, argument preservation, the measured exceptions, other TIDs,
signals, success, and EFAULT/EINVAL/EPERM preservation.

## Undecided calls and the smallest supervisor decision for 454

**454 stays off.** S06 could not establish Sony's operation numbering/objects;
orbsdk reported difficulty issuing raw 454 outside libkernel's text. There are
two distinct libkernel stubs (0x1690 exported, 0x2ba0 internal). S05's prototype
enabled native 454, but that experiment is not evidence that the entire native
operation ABI is correct. `s06_umtx_ctx.expected` is empty: the prepared E2
operation/context experiment has no recorded result here. Static reachability
from initialization is not proof that a given operation executes on the
uncontended successful path.

Proposed supervisor decision: retain UNIMPL until the first required operation
and its object/timeout layouts are established. Then authorize a **partial
Orbis adapter restricted to that operation**, with a contract fact selecting
the relevant stub and an operation-specific guest test. If it agrees with
FreeBSD, delegate only that operation; refuse every other operation with ENOSYS
and a diagnostic. Do not expose all of stable/15's operation set or fake success.
The prepared E2 probes nonblocking inputs for 0/1, 2/3, 11, 15/16 and unknown
operations; its results can validate candidates, but do not alone cover mutex,
condition-variable, rwlock or semaphore layouts. No particular operation is
authorized or newly classified by this patch.

417 `sigreturn`, 421 `getcontext`, 422 `setcontext`, and 423 `swapcontext` also
stay off: an equal 800-byte `mcontext_t` size does not settle the FreeBSD 9/11/15
field meanings, extended FPU state, or TLS fields. Installing/querying signal
actions through 416 does not settle signal frames or returning from handlers.

All five undecided numbers remain in `undecided`, have no records, and now
have named `ENOSYS_PROBE_*` definitions and a guest ENOSYS check. A future
decision must move/remove the appropriate probe deliberately before going live.
Existing probes 304, 650 and 5000 are unchanged.

## Sysctl ESRCH: identified MIB and limit of attribution

**READ:** `sceKernelGetAppInfo` (libkernel export `G-MYv5erXaU`, function
0x1e060, sysctl call at 0x1e0b1) builds a four-element MIB on its stack:
**`{1, 14, 35, pid}`**, with output length **0x48 (72 bytes)**. This agrees
with S05 and the pinned orbdata `kernel.calls.found[at=0x1e0b1]` record
(namelen 4; its last MIB element is an incoming argument, so orbdata does not
claim a fully constant array). Local static inspection confirms the first
three constants and the dynamic PID; no Sony instruction listing is copied here.

S05's existing capture `obj/s05-r4/s05.txt` shows two such calls after getpid:
one writes to a stack buffer, the next to libkernel's app-info global. This is
a close match to the reported stack-buffer call. With getpid returning ENOSYS,
the userspace wrapper returns −1, giving **`{1,14,35,-1}`**. In this tree,
`sys_orbis_sysctl` only intercepts hw.pagesize and otherwise calls FreeBSD.
FreeBSD interprets 35 as `KERN_PROC_ENV`; `sysctl_kern_proc_env` calls
`pget(name[0], PGET_WANTREAD, ...)`, which returns ESRCH for that PID.
This explains the **post-getpid** failure and assertion without guessing new
sysctl contents. Even with a valid PID, forwarding Sony app info to FreeBSD's
environment interface is incorrect; op-gf6.5 owns that ABI.

The separate **pre-599 ESRCH is not uniquely identified** by the available
summary. Static inspection of entry 0x286c8 finds a direct call at 0x286d2 to
the raw 599 stub at 0x1d90, before userspace sysctl initialization. The known
randomness request `{1,37}` has length 2, while `{1,14,41}` has length 3;
neither matches namelen 4. Thus the app-info MIB is a supported candidate for
the described buffer shape, not proof of the event before 599. Correlating
that event requires its PID, caller PC, all four MIB integers, and position
relative to 599 entry/return. No sysctl change was made: Sony app-info contents
and ordering are not a trivial error-code fix.

## Local validation and handoff

- `python3 tools/contracts/contracts.py gen`, `tools/build/sysent.sh`, and
  `python3 tools/contracts/contracts.py check`: pass; 364 records, facts at
  the lock commits, test anchors, ENOSYS probes and generated files checked.
- `python3 tools/contracts/test_contracts.py`: 82 tests pass. The repository
  generation fixture now reads complete pinned FreeBSD inputs, including
  configuration includes required by the first live COMPAT entries.
- `python3 -m unittest discover -s tests/orbis -p 'test_*.py' -v`: 24 tests,
  pass with two existing optional fixture-dependent skips; four new adapter
  tests. Existing suites emit ResourceWarnings about unclosed files/processes.
- Both new Sony/native freestanding images compile and link with the existing
  `build_image` / `build_native` helpers and their `-Wall -Wextra -Werror` flags.
- `orbis_misc.c`, `orbis_sysent.c`, `orbis_syscalls.c` cross-compile with Clang
  21, `-Werror` and the existing OPENPROSPERO generated headers; undefined
  symbols checked for the expected native/compat/adapted handlers. Artifacts
  stay in temporary directories. This is not a full kernel build or load test.
- Guest checks are wired into `build.py` and `run.py` but **not executed**.
  They use our own static images, a regular stdin fixture, and no Sony binaries.

`bd prime` / `bd show op-gf6.10` could not open the shared Dolt database:
`openat LOCK: operation not permitted` (also the workspace gate outside this
worktree). No tracking status could be read, claimed or closed. The supplied
task scope was used; no database copy/import or remote sync was attempted.

Supervisor follow-up: decide the restricted 454 policy after operation evidence;
retain the context/signal-frame restrictions; implement app-info in op-gf6.5;
identify the separate pre-599 MIB from its full trace; run the added guest
checks and the real-libkernel startup experiment in an authorized VM session.

## Independent review corrections (2026-10-20)

1. **431 termination oracle:** **READ** `sys/kern/kern_thr.c` at the FreeBSD
   pin writes the state before `kern_thr_exit` removes the TID from the hash.
   Completion alone was insufficient. The parent now proves the child exists
   while held at the release barrier, releases it, then requires 433 with that
   **positive** TID and signal 0 to return ESRCH, as well as `done == 1` and
   no return from 431. The Orbis adapter only translates ESRCH for **−1**.
   A returning child sets a failure flag and stays alive until process exit,
   so a completion write cannot race into a pass. Polling is bounded and
   unexpected errors, including ENOSYS, fail. No 454 call is needed or enabled.
2. **121 exact bytes:** the guest sends only the two test vectors to stderr;
   `run.py` captures that stream in a file for each Orbis/native image and
   requires its complete hex encoding to equal `start: writev\n` (14 bytes).
   This also rejects wrong order, truncation, a missing newline and extra bytes.
   The guest still checks the return count and bad-fd EBADF.
3. **482 descriptor identity and close:** 482 is the old COMPAT12 `shm_open`
   entry, not stable/15's 571 `shm_open2`. Since neither fstat nor ftruncate
   is live for Orbis, the guest uses the existing 202 read-only passthrough
   `{CTL_KERN, KERN_PROC, KERN_PROC_FILEDESC, pid}` as a **FreeBSD test-harness
   oracle**, not a Sony ABI claim. Snapshots before/after opening require an
   unused fd ≥ 3 with `KF_TYPE_SHM` (8); a returned stdin/stdout/stderr, existing
   descriptor, ordinary file, or malformed snapshot fails. Close must succeed
   and a second close must return EBADF. **READ** `shm_fill_kinfo` in
   `sys/kern/uipc_shm.c` sets that type; `sys/sys/user.h` defines the variable
   record prefix. Host compile checks bind the prefix and MIB constants to
   actual stable/15 headers. No extra syscall is made live for this test.
4. **Kernel layout contracts:** `orbis_start_layout.h`, included by the Orbis
   module's `orbis_misc.c`, asserts size, alignment, and every field's offset
   and width against the **actual** FreeBSD `thr_param`, `sigaction`,
   `sigset_t` (including its four words), `iovec`, `rtprio` and legacy `umtx`.
   These are compile-time checks in personality code, alongside the existing
   generated layout mechanism; they do not modify native syscall behavior.
   Timespec already has generated assertions in `orbis_freebsd_layout.h`.

Layout evidence is deliberately bounded. **READ** the six native definitions
at `03d26200a599` in `sys/sys/{thr.h,signal.h,_sigset.h,uio.h,rtprio.h,_umtx.h}`.
Sony-side facts are named in the new header: pinned orbsdk
`ORBIS_ABI_SIGACTION_{SIZE,FLAGS,MASK}`, `ORBIS_ABI_SIGSET_SIZE` and
`ORBIS_ABI_IOVEC_{SIZE,LEN}`; pinned orbdata `structures.json` records
`VkTAsrZDcJ0:arg0` (`sigfillset`, writes 0/16), `aPcyptbOiZs:arg1`
(`sigprocmask`, reads 0/8 and 8/8), plus `KiJEPEWRyUY:arg1` and
`UDCI-WazohQ:arg1` (`sigaction` caller writes at 0/8 and 8/4). The first two
bound the object from below; the caller-write records have **no callee access
extent** and are not sizeof or field-identity proofs. The lock has no structure
access record establishing thr_param, iovec, rtprio or the COMPAT10 umtx layout.
Unmeasured offsets, widths and alignment retain S06's FreeBSD-layout
**ASSUMPTION**; these assertions freeze that assumption against kernel drift,
not claim new console measurements or full Sony parity. No Sony binary was
opened for these corrections.

Correction validation (local only):

- Host regression tests execute the production guest termination/descriptor
  oracles with substituted syscall results and reject completion-only exit,
  return-after-completion, ENOSYS, wrong descriptor type and malformed records.
  The runner's byte oracle rejects missing, reordered, truncated and extra data.
- All six actual native types compile; deliberate size/offset/width mutations
  fail compilation. `orbis_misc.c` also passes a kernel-context cross-compile
  with OPENPROSPERO's existing generated headers and `-Werror`.
- Orbis and native startup images compile/link with the existing build helpers
  and `-Wall -Wextra -Werror`; neither image was executed.
- `contracts.py check` passes. The contract suite's stale probe expectation was
  corrected to include this branch's 417, 421–423 and 454 probes.
- Final suites: 82 contract tests pass; 29 Orbis host tests pass with the two
  existing optional fixture skips. Existing unclosed-file/process
  ResourceWarnings remain. `git diff --check` passes. No VM, `tools/check.sh`,
  network/console operation, commit, push or merge was run; architecture docs
  were not edited. Beads remains unavailable with the LOCK error above.
