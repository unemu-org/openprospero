# M3: audit of missing Orbis FreeBSD-class syscalls (`op-gf6.21`)

2026-10-21. Scope: the **189** records which were `class="freebsd", status="missing"`
at task entry. This is an implementation audit against the pinned source, **not a new
PS4 hardware measurement**. Native FreeBSD and Prospero tables/handlers are unchanged.
All newly live records remain `partial`: the host can build tests, but the owner runs
the VM gate and real title. The rebase follow-up below uses pinned objects directly;
no git, bd or VM commands were run in that follow-up.

## Sources and method

* Contract facts: `contracts/orbis/syscalls.toml`, orbdata
  `f35563c2bf5ff4bf8baf0e474a01c445674bab7f` (`contracts/orbdata.lock`). Each of the 189
  original facts was resolved and checked by `tools/contracts/facts.py::check_syscall_fact`.
  `stub 0x…` below means
  `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x…]`; `export …` means
  the `core.json#functions.<NID>` selector in that record. These prove the **number**;
  a stub does **not** prove pointee layout, flag values or full behavior. Export facts
  can also carry the ABI-5 arity/flow evidence. `name` is not an ABI proof.
* FreeBSD stable/15 `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7` (`tools/pins`):
  `sys/kern/syscalls.master` supplies the actual entry and argument order; `sys/sys/`
  headers and `sys/kern/{vfs_syscalls,kern_descrip,kern_prot,kern_sig,kern_thr,kern_time,
  ksched,uipc_shm,uipc_sem,uipc_mqueue,vfs_aio}.c` supply layouts and semantics.
* Compare the cached, pinned FreeBSD 9.0 source
  `4e26149e5c0c0cd171a9ea428eafec0c80946c30` and stable/11
  `5ed7eb0d97ba4436218e810f61bd059acba984c2` (orbatlas `pins.toml`), especially
  `sys/sys/{stat,dirent,mount,socket,fcntl,signal,resource,mman,aio,mqueue,_semaphore}.h`.
  Equal legacy definitions are an explicitly retained **inheritance assumption** on
  the Sony side, not something established by matching names or arity.
* Console evidence in orbsdk `aab618d819231da9a916c70bcc7f1a5c5400db9f`,
  `abi/orbis_abi.h`: `[KERNEL]` stat offsets, timeval/timespec/rusage/sigset/pollfd/iovec
  sizes, sockaddr family offset, signal numbers. Its dirent section explicitly says
  it is a header-pin observation rather than a raw console buffer measurement. We
  preserve that caveat. Stat's full 120-byte extent, statfs, msghdr, flock, stack_t,
  siginfo, sigevent, mq_attr, affinity and many flag values retain the source-based
  assumption; the tests and assertions freeze it without claiming hardware proof.
* Context: chapter 03, chapter 11, S06, `m1-syscall-table.md` and
  `s98-17-eboot-blockers.md` §20. S06 explicitly warns that most `freebsd` labels
  establish shape, not behavior.

During the initial implementation, which prohibited running git, a **temporary**,
read-only Python object reader supplied the locked commit/tree/blob contents to the existing contract
functions (including `cmd_gen` and `cmd_check`). It verifies object SHA-1 and handles
pack deltas; it never reads orbdata's working files. Before `check_sysent`, the Lua
source files on disk were compared with the pinned objects instead of running the
usual git-based pin check. No alternate reader or weakened check was added to the
repository. The earlier review correction ran the unmodified
`python3 tools/contracts/contracts.py check`, including its normal git-based pin
and generated-table checks.

## Decisions and boundaries

**E** = enable unchanged (`NOPROTO`, including module-backed calls with the required
dependency); **C** = enable as `COMPATn|NOPROTO`; **A** = leave missing, adapter/lifecycle
work required; **D** = leave missing with the stated test/evidence dependency;
**W** = preserve the existing `withheld` policy. `partial` does not limit which
arguments native code accepts: unsupported Sony extensions must be audited before
claiming complete compatibility. In particular the network tests cover legacy BSD
flags/options, IPv4 loopback and AF_UNIX, not all Sony network extensions.

* **F (files):** pre-ino64 stat/dirent/statfs use COMPAT11, never native 15 layouts.
  `mode_t` is 16-bit, old `ino_t`/device fields 32-bit, `off_t` is signed 64-bit.
  ftruncate 480 takes fd/length in the first two registers; it is not the obsolete
  padded ftruncate slot 201. The decisive regression starts with zero-size anonymous
  shm, grows to 16 KiB, maps shared and writes at both ends. The other file tests
  check size, byte offsets/vectors, permissions, timestamps, links, old directory
  records, statfs records, and *at operations in a disposable directory. Ownership
  tests set distinct UID/GID pairs and verify the 120-byte stat layouts; lchown
  must change the link while leaving its target unchanged. fchmod/lchmod read back
  the changed modes; lchmod also preserves the target mode. chflags/fchflags/lchflags
  set and clear UF_NODUMP (0x1), reading old stat/fstat/lstat flags after each change;
  lchflags preserves the target flags. The guest fixture is under /tmp on the UFS
  root configured by `tools/build/mkimage.sh`; pinned `ufs_setattr` supports this
  owner-settable flag on files and links. getfsstat stays missing.
* **N (network/multiplexing):** sockaddr starts with length/family bytes; msghdr is
  48 bytes with 32-bit length fields, not Linux's structure. pollfd is 8 bytes with
  short event masks. select uses 1024-bit fd_set and timeval, pselect timespec and
  16-byte sigset. COMPAT10 pipe returns its descriptors in rax/rdx; sc6 alone cannot
  observe its second return. Guest peers run entirely in one process, without DNS
  or an external network. A native shell timeout bounds hangs.
* **P (process/time/signals):** COMPAT14 getgroups retains the egid-first legacy
  list, unlike native 15; setgroups stays missing because of the credential race
  described below. Credential setters change real/effective identities and read them back; the
  state executable is a disposable jailed root child. Temporary changes are restored;
  irreversible setuid runs last and proves root cannot be regained. getgroups checks
  the changed egid at index zero. Signal tests block SIGUSR1, send it to their own
  thread with already-live 433 thr_kill, and consume it synchronously. The 80-byte
  siginfo must contain signal 30, self PID, real UID, SI_LWP and zero value. This
  preserves successful waits without a returning handler or a cross-jail sender.
  Existing 416 sigaction and 433 thr_kill behavior is unchanged; 37/456 stay missing.
  sigaltstack is a metadata round trip; 83/341/430 remain disabled. CPU affinity
  selects a nonempty one-CPU subset of the allowed mask, verifies all 128 bytes
  through 487, then restores/verifies the original mask. On a one-CPU VM the only
  nonempty subset equals the original mask. No new cpuset or shared clock is changed.
* **I (module IPC):** `semid_t` is intptr_t (8 bytes); old mq_attr is 64 bytes and
  sigevent 80 bytes. `requires_module` is kept and Orbis declares
  `MODULE_DEPEND(orbis, sem, 1, 1, 1)` and `MODULE_DEPEND(orbis, mqueuefs, 1, 1, 1)`.
  The generator checks the module's registration/version and exported handlers.
  NOSTD does not mean nosys is an acceptable implementation. Test named/unnamed
  semaphore and message-queue creation, state, operation, unlink/close/destruction;
  461 remains missing for every notification mode: signal notification waits for
  op-gf6.22, and no adapter restricting it to NONE/cancel exists. The generated Orbis table uses the
  module's real handler. The native cleanup helper removes prison0 test names; its Sony twin
  `freebsd_cleanup_guest` removes the jail's names before/after every image, including
  after timeout/crash. Both statuses are part of the gate.

`orbis_freebsd_class_layout.h`, included only by Orbis, freezes native/COMPAT sizes,
field offsets/widths and the selectors used by these tests. It supplements the
existing startup assertions; assertions do not replace console evidence.

**Out-of-set traps:** COMPAT11 mknod 14 and mknodat 498 have no S06 contract record;
this task does not expose them just because FreeBSD has old handlers. kevent 363
already has an Orbis adapter for Sony filters and the 32-byte layout and is untouched.
Old COMPAT slots 99/101/102/113/114/125/141 and Sony numbers ≥532 are never inferred
as FreeBSD entries. No undecided context/umtx number is enabled.

## Review corrections and classification changes

The owner gate at `obj/check/20261021-085934/orbis.log` reports only the compound
27/429 assertions failing in these images. `orbis/results.log` contains the same
failures; it does not print individual operand values. The following explanations
come from the actual invoked handlers, not an inference that every failing check
is necessarily a kernel bug.

* **27 recvmsg: unchanged freebsd/partial (E).** In pinned stable/15
  `sys/kern/uipc_syscalls.c::sys_recvmsg`, `msg_flags` is initialized from the
  syscall flags, passed to `kern_recvit`/`soreceive`, and copied out with the whole
  48-byte header. `uipc_socket.c::soreceive_stream` retains `MSG_WAITALL`; the generic
  path also ORs its flags into the supplied word. For this plain TCP exchange the
  result is **0x40**, not zero. This is a test expectation error, not a reason to
  mask arbitrary returned bits. The assertion now requires exactly 0x40, four
  expected bytes across both vectors, unchanged vector pointers/lengths, iovlen,
  and zero name/control lengths, plus EBADF. FreeBSD 9's pinned `socket.h` agrees
  on the 48-byte header, field widths/offsets and `MSG_WAITALL=0x40`. PS4 11.00
  `core.json#functions.PcKApW9kVoQ` at the orbdata lock establishes a pass-through
  27 wrapper at 0x2830, with return from the syscall at 0x283a and ret at 0x283e;
  it performs no header/flag conversion. Those facts support the retained BSD
  inheritance assumption; they are **not** a console measurement of returned
  `msg_flags`. The original VM failure is fully explained by the native source
  under that stated assumption.
* **429 sigwait: unchanged freebsd/partial (E).** Pinned
  `kern_sig.c::sys_sigwait` returns kernel status zero on copyin, wait and copyout
  errors, storing the positive error in `td_retval[0]`. amd64 syscall return
  therefore clears carry: bad `set` returns **rax=14, CF=0**, whereas the old
  `error()` helper required CF=1. Success requires rax=0 and writes signal 30.
  This differs from 345/346, which use ordinary carry-set syscall errors.
  FreeBSD 9 `lib/libc/sys/sigwait.c` calls `__sys_sigwait`, retries a directly
  returned EINTR, and otherwise returns that value; its `sigwait.2` specifies
  zero or an error number. These files were verified at the pinned 9 commit.
  PS4 `core.json#functions.mrbHXqK8wkg` establishes the pass-through 429 stub
  (0x1530, syscall 0x153a, ret 0x153e), without libc error conversion. As above,
  this establishes the wrapper ABI and the BSD-based expectation, not a new
  hardware error-path measurement. The test now checks **exact** success and
  carry-clear EFAULT for both bad input and bad output, preservation of an output
  sentinel on copyin failure, and consumption of the signal even on copyout
  failure. No carry assertion was removed.
* **80 setgroups: C/partial -> A/missing.** The COMPAT14 wrapper writes egid
  through the current published `p_ucred` after `kern_setgroups` has dropped the
  process lock. An unchanged-group round trip did not cover concurrent calls.
  No Orbis atomic credential adapter is supplied here; native 15 setgroups is
  not a substitute because its list excludes egid.
* **395 getfsstat: C/partial -> A/missing.** COMPAT11 uses the wrong capacity
  divisor, so a large array on a VM with few mounts is an inadequate safety
  oracle. Remove that enablement and the unsafe array call; retain independent
  396/397 old-layout coverage. Re-enabling 395 requires a bounded Orbis adapter
  and a small-buffer test with a canary immediately after the requested bytes.
* **37 kill and 456 sigqueue: E/partial -> D/missing.** These records' sole
  purpose is sending signals. Keep them out until the Orbis signal frame and
  417 sigreturn exist (op-gf6.22). This is a narrow deferral, not a rule for
  gating every syscall that can generate a signal.
* **461 kmq_notify: E/partial -> D/missing.** Native accepts SIGEV_SIGNAL and
  SIGEV_THREAD_ID as well as SIGEV_NONE, so a NONE-only test was insufficient.
  No native notify handler is exposed, including registration/cancel with NONE.
  A future adapter must snapshot/validate a kernel copy of the entire event and
  allow only NONE/cancel, or wait for op-gf6.22 for signal notification.
* **416 sigaction and 433 thr_kill: existing behavior unchanged.** Retain
  416 as freebsd/partial and 433 as adapter/partial, including the measured
  `thr_kill(-1, 0)` exception and native results for other arguments. Real Sony
  libkernel/libc install signal handlers during startup; installation remains
  available.

A signal handler that returns does not work in an Orbis process until the Orbis
signal frame and 417 sigreturn exist (**op-gf6.22**). This is a process-wide gap,
not a property of individual syscalls. Many records, including `write` already
live on main, generate signals: SIGPIPE on a closed pipe or socket, SIGXFSZ/SIGXCPU
from resource limits, and SIGIO via `fcntl` O_ASYNC/F_SETOWN (the cross-prison owner gap is described
below). Per-syscall gating is
the wrong layer and is not done. The consequence is confined to the process
that installed a returning handler: it cannot resume after the handler returns;
the gap does not affect the kernel or other processes.

For this signal decision, the change only keeps out records whose sole purpose
is sending signals: 37 kill, 456 sigqueue, and signal notification in 461
kmq_notify, until op-gf6.22. Since no NONE/cancel-only adapter exists, the whole
461 record remains missing. Existing 416/433 behavior is unchanged. The inherited
amd64 `sigtramp.S` invokes `SYS_sigreturn` (417) after a handler returns; that slot
is still undecided/UNIMPL.
The existing IPMI `signal-invoke`, `signal-receive`, and `signal-connect` guest
cases remain enabled. Their handlers longjmp/exit without returning through 417,
and the owner reports that these cases passed in the VM. They do not establish
the returning-handler ABI.

83 setitimer, 235 ktimer_create, 236–239 (timer lifecycle), 255/256/314–317/359/465
(AIO including sigevent/lio notification), 341 sigsuspend, 430 thr_create and
481 thr_kill2 remain missing. 86 getitimer and 53 sigaltstack only observe/update
metadata. 345/346/429 consume blocked signals without a handler.
The other deferred records retain their layout, lifecycle and evidence requirements;
the process-wide handler limitation adds no per-syscall gate or classification change.

### Upstream-ready FreeBSD bug descriptions

**COMPAT11 getfsstat can copy beyond the caller's byte capacity.** At
stable/15 `03d26200a599`, `vfs_syscalls.c::kern_freebsd11_getfsstat` computes
`count = bufsize / sizeof(struct ostatfs)` but advances/copies the output as
`struct freebsd11_statfs`. These are different ABIs. When the smaller old-statfs
capacity admits more records than fit in `bufsize` and enough mounts exist,
copyout writes past the requested range (or faults after a partial overwrite).
Compute capacity with `sizeof(struct freebsd11_statfs)` and test capacities below
one record and at record boundaries, with an adjacent canary and enough mounts.
This issue concerns the COMPAT11 wrapper, not `freebsd11_statfs`/`fstatfs` alone.
No upstream source patch is included in this Orbis-only change.

**COMPAT14 setgroups publishes a non-atomic egid/supplementary-group update.** At
the same pin, `kern_prot.c::freebsd14_setgroups` invokes `kern_setgroups`, which
allocates/copies and publishes the new credential under PROC_LOCK. After it
returns and drops the lock, the wrapper assigns
`td->td_proc->p_ucred->cr_gid = groups[0]`. A concurrent credential replacement
can make this write target another call's credential, mixing its supplementary
groups with the first call's egid; it also mutates a credential after publication.
Pass the legacy egid into an internal credential-update operation and set it in
the unpublished credential before a single locked publication. A concurrency
regression should alternate distinct egid/group pairs and reject mixed snapshots.
No FreeBSD patch or lockless Orbis forwarding is included here.

**fsetown() lets a jailed process direct SIGIO into another prison.** At the same
pin, `kern_descrip.c::fsetown` looks up a positive owner with
`pget(pgid, PGET_NOTWEXIT | PGET_NOTID | PGET_HOLD)`, without `PGET_CANSEE`, and a
negative owner with `pgfind`; the only policy check in both cases is that the target
process or process group is in the caller's session. Delivery,
`kern_sig.c::pgsigio`, checks only `CANSIGIO` uid relations (root, or matching
real/effective uids) and no prison relation. Sessions are not a prison boundary:
`jail_attach(2)` (and so `jexec`) keeps the caller's session and process group, so
a jailed process shares a session with its prison0 launcher. A jailed root process
can therefore `fcntl(fd, F_SETOWN, <prison0 pid>)` or `F_SETOWN` a process group
containing prison0 members (also through `FIOSETOWN`, and the deprecated
`TIOCSPGRP`/`SIOCSPGRP` on pipes, sockets, bpf, tun/tap and log devices), set
`O_ASYNC`, and make the kernel send SIGIO/SIGURG to processes it cannot see or
signal with `kill(2)` (`p_cansignal` includes `prison_check`). Suggested fix:
in `fsetown` pass `PGET_CANSEE` (answering ESRCH for an invisible process, like
`kill`), and for a group require every current member to pass `p_cansee`; in
`pgsigio` additionally skip targets for which `prison_check(sio_ucred,
p->p_ucred)` fails, which also covers processes that join the group after the
owner was set. A regression test runs a jailed root process in its launcher's
session, attempts both owner forms against the launcher, and checks ESRCH and that
no SIGIO arrives. No FreeBSD patch is included here.

The same gap is reachable without an owner-setting syscall: pinned
`uipc_syscalls.c::kern_accept4(ACCEPT4_INHERIT)` reads the listener's owner and
calls `fsetown()` on the new socket, ignoring the return value. A listener created
in prison0 and inherited across `jexec` therefore defeats a per-syscall setter
check when sessions are shared.

Known gap, tracked as P4 bead **op-gf6.29** by owner decision (2026-10-21: jail
isolation against escapes is not a goal now and must not cost implementation time).
Sony images start with plain `jexec sony`, so they share the launcher's prison0
session, and native FreeBSD behaviour applies: a jailed process can set a prison0
process or group in its session as owner through fcntl, the owner ioctls and accept
inheritance. Record 92 uses native `freebsd` dispatch; ioctl's only special path
remains dmem allocation delivery. No owner adapter or FreeBSD patch is added, and
no probe asserts a denial.

## Rebase onto the Sony jail and packed runner (`op-gf6.24`, `op-gf6.27`, `op-zt3`)

The four `freebsd_*` test images belong to the `freebsd` group in the actual
`guest_checks` traversal. `--only freebsd`, `--only freebsd_files.c`, full source
paths and syscall selectors resolve through `make_plan`; the runtime checks each
command against its packed entry. Sysctl retains its own group. `build.py` keeps
both jail privilege images, all four FreeBSD-class images and the native helpers;
it additionally builds the Sony cleanup twin from the same cleanup implementation.

Sony images run with `J = jexec -d "$PWD" sony`, including the timeout wrapper.
Native `freebsd_cleanup` stays in prison0; `freebsd_signal` is still built as a native
helper but is no longer invoked by these tests. A native sender cannot supply this
signal fixture across the jail boundary. Work directories are made under host
`/tmp`, on the UFS root shared through nullfs at `/jails/sony`; neither work files
nor fixtures depend on a host submount. Relative operations use the same absolute
working-directory path inside the jail. The filtered devfs needs no new nodes.

Cleanup cannot be fixed by sharing file paths alone. READ at `03d26200a599`:
`uipc_shm.c::shm_path_copyin` and `uipc_sem.c` prefix names with `pr_path`, while
`uipc_mqueue.c::mqfs_search` requires the queue's `mn_pr_root` to match the caller's
prison root vnode. A prison0 cleanup of `/op-gf6.21-mq` therefore misses the Sony
queue. `freebsd_cleanup_guest` is a Sony image that calls the same live unlink
entries inside the jail. Both cleanup images must exit zero, before and after each
invocation. The disposable work directory is removed after child failure as well.

The following are exact, source-based expectations, not new VM measurements. The
relevant local FreeBSD files were byte-compared with the pinned objects.

| Check | Current expectation and reason (READ at the FreeBSD pin) |
|---|---|
| 23/126/127/182/183 | Change IDs and read back real/effective IDs; restore temporary changes. `kern_jail.c::prison_priv_check` permits `PRIV_CRED_SET*` to jailed root. 23 runs last, changes real/effective UID and then requires EPERM when attempting to regain root (`kern_prot.c::sys_setuid`). |
| 79 | Require `groups[0] == getegid()` while egid is deliberately changed. `kern_prot.c::freebsd14_getgroups` prepends egid; native 15 does not. |
| 96 | Increase nice by one and read it back; lowering it again must return EACCES and preserve the raised value. `kern_resource.c::donice` maps a denied `PRIV_SCHED_SETPRIORITY` to EACCES. The newly activated `jail_priv` nice-lower probe changes from the dormant EPERM expectation to exact EACCES; native success remains required. |
| 147/310 | The native driver forks the Sony observer inside its own process group, so the observer is not a group leader. The first `setsid` must return the observer's pid; a second must return EPERM for the new leader (`kern_prot.c::sys_setsid`); `getsid` must return its pid. |
| 327 | Change a stopped child's SCHED_OTHER priority, read it with 328, restore/read the original. `freebsd_state_driver` is a native jail-local parent: it forks a child, confirms SIGSTOP with `wait4(WUNTRACED)`, then forks and execs the Sony observer directly. The target never resumes until killed/reaped. Pinned ULE `sched_ule_clock` recomputes the running thread and `sched_ule_add`/`sched_ule_wakeup` recompute runnable/waking threads; a suspended target takes none of these paths. `rtp_to_pri` sets its base user priority directly. Only 111..167 round-trip through `ksched_getparam`'s clamp, so use 167 or 166, distinct from the original. There is one exact set/read per value; every syscall error or mismatch fails immediately. The driver kills/reaps both children and uses native parent-death SIGKILL to cover timeout. |
| 329 | Attempt SCHED_FIFO, invalid policy, and a bad pointer against the same stopped child; require EPERM, EPERM and EFAULT, then verify unchanged policy and priority through 330/328. `kern_sched_setscheduler` checks `PRIV_SCHED_SETPOLICY` before policy validation; parameter copyin precedes that check. Stopping the target removes the tick race from the unchanged-priority assertion too. |
| 343/345/346/429 | Use blocked self `thr_kill` via 433, after obtaining the thread ID with 432. `kern_thr.c::sys_thr_kill` initializes siginfo with self PID/real UID, `SI_LWP=0x10007` and zero value, replacing native `SI_QUEUE=0x10002` and the nonzero queued payload. Successful consumption, zero-time EAGAIN, pending-bit clearing and exact carry-clear sigwait EFAULT checks remain strict. The 346 buffer is poisoned before the wait so stale fields cannot satisfy it. |
| 488 | Set a one-CPU subset and compare the complete mask read through 487; restore/read back the original. `kern_cpuset.c` permits changing this thread's mask within its jail set. IRQ/base-set denials remain EPERM in `jail_priv`. |
| 206/494 | Read changed mtime seconds and converted nanoseconds through old fstat/fstatat; 206 uses a distinct timestamp from the preceding utimes so a no-op cannot pass (`vfs_syscalls.c` timeval conversion). |
| 502 | Read back exactly the target bytes with 58 and the symlink type/size with old lstat. |
| 495/496 | Check matching hard-link inode and nlink=2; check directory type, mode and nlink=2. These prove the relative operations' effects through old fstatat. |
| 33 | Add exact EACCES for X_OK on the 0600 regular file. `vfs_vnops.c::vaccess` grants root execute only if at least one execute bit is set. Read/write success and absent-path ENOENT remain required. |

Other jail probes now activate from the contract: 97/104 (raw socket EPERM,
route write EPERM, reserved-port bind EACCES), 488 (IRQ/base-set EPERM), 329 (init
policy EPERM), 96 (prison0 target ESRCH). The native twin must retain its exact
prison0 outcomes (including ESRCH for deletion of the nonexistent route). No broad
"success or permission error" alternatives were added. UF_NODUMP tests still require
success: `ufs_vnops.c::ufs_setattr` reserves `allow.chflags` for system flags;
owner-settable UF_NODUMP remains permitted, even after the tested chown changes.
Existing legacy ABI and module lifecycle checks stay enabled; SysV IPC remains disabled.

## Complete audit

The test-group column maps to `tests/orbis/images/freebsd_<group>.c`. Each enabled
record has its **own literal check anchor** in the contract, not just the image path.
The runner also requires all assertions and the exit/pre-cleanup/post-cleanup status
for that invocation; missing output or timeout fails the gate.

| nr | contract name | orbdata selector at lock | stable/15 entry | decision | ABI basis / reason | test group |
|---|---|---|---|---|---|---|
| 2 | `fork` | stub 0x2a10 | STD | **A** | Personality fork/exec lifecycle: p_emuldata/dynlib inheritance, rfork shared-VM refusal and Sony/native transitions need op-s98.9; no native forwarding before that gate. | — |
| 7 | `wait4` | stub 0x28f0 | STD | **D** | wait4 has compatible int status and 144-byte rusage, but no successful child-reaping fixture until fork/personality lifecycle is available (op-s98.9). Error-only ECHILD is insufficient. | — |
| 9 | `link` | export Pd7KtJ1gybk | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 10 | `unlink` | stub 0x690 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 12 | `chdir` | stub 0x6b0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 13 | `fchdir` | export gnyVA6Tj-ak | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 15 | `chmod` | stub 0x6d0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 16 | `chown` | export +2HAuc7yVbc | STD | **E** | F: changes distinct UID/GID; old stat verifies both ownership fields | files |
| 21 | `mount` | export dmfMGDoshB4 | STD | **W** | mounting file systems (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 22 | `unmount` | export tpThrBsInto | STD | **W** | mounting file systems (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 23 | `setuid` | stub 0x710 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 24 | `getuid` | stub 0x730 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 25 | `geteuid` | stub 0x750 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 26 | `ptrace` | export ZtQi1QZANgc | STD | **W** | debugging other processes (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 27 | `recvmsg` | stub 0x2830 | STD | **E** | N: 48-byte msghdr and iovecs; exact MSG_WAITALL=0x40 copyout per pinned handler; see correction above | sockets |
| 28 | `sendmsg` | stub 0x2870 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 29 | `recvfrom` | stub 0x2810 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 30 | `accept` | stub 0x2670 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 31 | `getpeername` | stub 0x770 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 32 | `getsockname` | stub 0x790 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 33 | `access` | stub 0x7b0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 34 | `chflags` | stub 0x7d0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 35 | `fchflags` | stub 0x7f0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 36 | `sync` | stub 0x810 | STD | **W** | Withheld: `vfs_syscalls.c::kern_sync` walks the global `mountlist` and flushes every host mount, not the jail's view; a Sony process would cause host-wide I/O. The image requires ENOSYS. | files |
| 37 | `kill` | stub 0x830 | STD | **D** | Sole-purpose signal sender; deferred until op-gf6.22 (Orbis signal frame/417 sigreturn), not a general per-syscall signal gate. | — |
| 39 | `getppid` | stub 0x870 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 41 | `dup` | stub 0x8b0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 42 | `pipe` | stub 0x5f0 | COMPAT10 | **C** | N: old pipe returns fd pair in rax/rdx, not a pointer; COMPAT10 preserves that convention | sockets |
| 43 | `getegid` | stub 0x8d0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 44 | `profil` | stub 0x8f0 | STD | **D** | profil uses size_t/u_long and a 16-bit sample array as in 9; no bounded timer-driven sample/disable oracle. A successful disable alone does not cover profiling. | — |
| 45 | `ktrace` | export 3IO4pYlBzGU | STD | **W** | kernel tracing (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 47 | `getgid` | stub 0x910 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 49 | `getlogin` | stub 0x28d0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 50 | `setlogin` | stub 0x640 | STD | **W** | the session's login name (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 53 | `sigaltstack` | stub 0x950 | STD | **E** | P: stack_t 24 B and SS_DISABLE=4; install/query/disable metadata only, no signal handler delivery | state |
| 55 | `reboot` | stub 0x620 | STD | **W** | system restart (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 56 | `revoke` | stub 0x990 | STD | **D** | revoke takes the same path pointer, but affects every open reference to a device. No disposable-device revoke fixture; do not test it against the VM console. | — |
| 57 | `symlink` | export waIF+5fE5HQ | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 58 | `readlink` | export pd02UI9TbOA | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 59 | `execve` | stub 0x9b0 | STD | **A** | Personality fork/exec lifecycle: p_emuldata/dynlib inheritance, rfork shared-VM refusal and Sony/native transitions need op-s98.9; no native forwarding before that gate. | — |
| 60 | `umask` | export Rb6ziJKvCCQ | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 61 | `chroot` | export AKknh8Cx-V8 | STD | **W** | changing the root directory (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 66 | `vfork` | export 9jJTRrWCWK0 | STD | **A** | Personality fork/exec lifecycle: p_emuldata/dynlib inheritance, rfork shared-VM refusal and Sony/native transitions need op-s98.9; no native forwarding before that gate. | — |
| 75 | `madvise` | stub 0xa30 | STD | **A** | madvise has the same legacy advice 0–10, but native PAGE_SIZE alignment/range rounding is 4 KiB; the Orbis 16 KiB boundary needs the VM adapter and boundary tests. | — |
| 79 | `getgroups` | stub 0xa70 | COMPAT14 | **C** | P: COMPAT14 retains egid at index zero; native 15 getgroups returns supplementary groups only | state |
| 80 | `setgroups` | stub 0xa90 | COMPAT14 | **A** | COMPAT14 writes cr_gid through published p_ucred after kern_setgroups unlocks; requires atomic credential adapter (upstream description above). | — |
| 82 | `setpgid` | export 8fryvN6BDtY | STD | **D** | setpgid scalar ABI matches 9; a separate process-group/session fixture is needed. The state image instead tests setsid/getsid; it cannot reassign a session leader. | — |
| 83 | `setitimer` | stub 0xab0 | STD | **D** | setitimer timeval-pair layout and ITIMER selectors match 9, but no armed-timer lifecycle/expiry fixture exists. A disarm-only probe would not exercise it; 86 is a getter only. | — |
| 85 | `swapon` | export Q-AesC937KM | STD | **W** | swap devices (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 86 | `getitimer` | stub 0xad0 | STD | **E** | P: itimerval 32 B (two 16-byte timevals); read a disarmed timer; no 83 enablement | state |
| 89 | `getdtablesize` | stub 0xaf0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 90 | `dup2` | stub 0xb10 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 92 | `fcntl` | stub 0xb30 | STD | **E** | F: fcntl legacy FD commands and 32-byte flock (l_sysid at 24); lock commands 11/12/13 already present in 9. Native fcntl; the cross-prison SIGIO-owner gap is op-gf6.29 (see above). | files |
| 93 | `select` | stub 0x2850 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 95 | `fsync` | stub 0x26f0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 96 | `setpriority` | stub 0xb50 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 97 | `socket` | stub 0xb70 | STD | **E** | N: int domain/type/protocol; AF_INET=2, SOCK_STREAM=1; real TCP fd and EAFNOSUPPORT | sockets |
| 98 | `connect` | stub 0x26d0 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 100 | `getpriority` | stub 0xbb0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 104 | `bind` | stub 0xc10 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 105 | `setsockopt` | stub 0xc30 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 106 | `listen` | stub 0xc50 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 116 | `gettimeofday` | stub 0xcb0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 117 | `getrusage` | stub 0xcd0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 118 | `getsockopt` | stub 0xcf0 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 120 | `readv` | stub 0x27f0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 122 | `settimeofday` | stub 0xd10 | STD | **D** | Legacy timeval layout matches. Successful settimeofday/adjtime changes the shared VM clock; no isolated clock-adjustment oracle. Not withheld policy: libSceRtc uses these. | — |
| 123 | `fchown` | export ruyD9QkP8dI | STD | **E** | F: changes distinct UID/GID through fd; old fstat verifies both fields | files |
| 124 | `fchmod` | stub 0xd30 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 126 | `setreuid` | stub 0xd70 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 127 | `setregid` | stub 0xd90 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 128 | `rename` | stub 0xdb0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 131 | `flock` | stub 0xdd0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 133 | `sendto` | stub 0x2890 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 134 | `shutdown` | stub 0xdf0 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 135 | `socketpair` | stub 0xe10 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |
| 136 | `mkdir` | stub 0xe30 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 137 | `rmdir` | stub 0xe50 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 138 | `utimes` | stub 0xe70 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 140 | `adjtime` | stub 0xe90 | STD | **D** | Legacy timeval layout matches. Successful settimeofday/adjtime changes the shared VM clock; no isolated clock-adjustment oracle. Not withheld policy: libSceRtc uses these. | — |
| 147 | `setsid` | stub 0xf10 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 182 | `setegid` | stub 0xf90 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 183 | `seteuid` | stub 0xfb0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 188 | `stat` | stub 0x850 | COMPAT11 | **C** | F: COMPAT11 pre-ino64 stat, 120 B; st_mode 16-bit at 8 and st_size at 72 | files |
| 189 | `fstat` | stub 0x9d0 | COMPAT11 | **C** | F: COMPAT11 pre-ino64 stat, 120 B; file/shm size and output canary checked | files |
| 190 | `lstat` | stub 0x890 | COMPAT11 | **C** | F: COMPAT11 pre-ino64 lstat; symlink type and 32-bit inode fields, not native stat | files |
| 191 | `pathconf` | stub 0xfd0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 192 | `fpathconf` | stub 0xff0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 194 | `getrlimit` | stub 0xed0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 195 | `setrlimit` | stub 0xef0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 196 | `getdirentries` | stub 0xf30 | COMPAT11 | **C** | F: COMPAT11 dirent: fileno/reclen/type/namlen/name at 0/4/6/7/8; long basep | files |
| 203 | `mlock` | stub 0x1030 | STD | **A** | mlock/munlock use native page alignment/rounding; preserve the Orbis 16 KiB granule and partial-page behavior before forwarding. No pointer-range adapter/test here. | — |
| 204 | `munlock` | stub 0x1050 | STD | **A** | mlock/munlock use native page alignment/rounding; preserve the Orbis 16 KiB granule and partial-page behavior before forwarding. No pointer-range adapter/test here. | — |
| 206 | `futimes` | stub 0x1070 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 209 | `poll` | stub 0x2790 | STD | **E** | N: pollfd 8 B, events/revents at 4/6; POLLIN=1, POLLNVAL=0x20; readiness/ignored/error fds | sockets |
| 233 | `clock_settime` | stub 0x10b0 | STD | **D** | Only CLOCK_REALTIME (0) is accepted by native kern_clock_settime, matching the legacy setter selector. No successful clock-setting test without changing the shared VM clock; Sony error-policy beyond 0 is unmeasured. | — |
| 236 | `ktimer_delete` | stub 0x1110 | STD | **D** | Old timer id/int and itimerspec layout match the 9 declarations (TIMER_ABSTIME=1). Timer creation 235 is still missing/adapter; no valid lifecycle/notification fixture, so no error-only enablement (op-s98.12). | — |
| 237 | `ktimer_settime` | stub 0x1130 | STD | **D** | Old timer id/int and itimerspec layout match the 9 declarations (TIMER_ABSTIME=1). Timer creation 235 is still missing/adapter; no valid lifecycle/notification fixture, so no error-only enablement (op-s98.12). | — |
| 238 | `ktimer_gettime` | stub 0x1150 | STD | **D** | Old timer id/int and itimerspec layout match the 9 declarations (TIMER_ABSTIME=1). Timer creation 235 is still missing/adapter; no valid lifecycle/notification fixture, so no error-only enablement (op-s98.12). | — |
| 239 | `ktimer_getoverrun` | stub 0x1170 | STD | **D** | Old timer id/int and itimerspec layout match the 9 declarations (TIMER_ABSTIME=1). Timer creation 235 is still missing/adapter; no valid lifecycle/notification fixture, so no error-only enablement (op-s98.12). | — |
| 251 | `rfork` | export bSDxEpGzmUE | STD | **A** | Personality fork/exec lifecycle: p_emuldata/dynlib inheritance, rfork shared-VM refusal and Sony/native transitions need op-s98.9; no native forwarding before that gate. | — |
| 254 | `lchown` | export WsAtWvLkO7Q | STD | **E** | F: old lstat verifies changed link UID/GID; stat verifies target owners unchanged | files |
| 255 | `aio_read` | export kaLFzWxqkFY | STD | **D** | The 9 aiocb/sigevent shapes survive in 15 (private kernelinfo became spare; added LIO bits are not evidence of Sony support). vfs_aio.c is standard, not a NOSTD module dependency. No submitted/completed/cancelled request and notification oracle; leave the entire AIO lifecycle disabled. | — |
| 256 | `aio_write` | export IiofFKEgSew | STD | **D** | The 9 aiocb/sigevent shapes survive in 15 (private kernelinfo became spare; added LIO bits are not evidence of Sony support). vfs_aio.c is standard, not a NOSTD module dependency. No submitted/completed/cancelled request and notification oracle; leave the entire AIO lifecycle disabled. | — |
| 272 | `getdents` | stub 0x11b0 | COMPAT11 | **C** | F: COMPAT11 dirent variable records; old name bytes and record boundaries checked | files |
| 274 | `lchmod` | export wVo8f0DV38E | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 276 | `lutimes` | export PmZfv0lup1c | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 289 | `preadv` | stub 0x11d0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 290 | `pwritev` | stub 0x11f0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 304 | `kldload` | export wxmwEoR8Uuw | STD | **W** | kernel modules (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 305 | `kldunload` | export WBl4xQV+Nnk | STD | **W** | kernel modules (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 306 | `kldfind` | export VOOKKun85lw | STD | **W** | kernel modules (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 307 | `kldnext` | export POwLLYzZufU | STD | **W** | kernel modules (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 308 | `kldstat` | export tvdntvBP5GM | STD | **W** | kernel modules (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 309 | `kldfirstmod` | export qJzB+g1dUq4 | STD | **W** | kernel modules (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 310 | `getsid` | stub 0x1210 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 314 | `aio_return` | export OZOh7OPG41I | STD | **D** | The 9 aiocb/sigevent shapes survive in 15 (private kernelinfo became spare; added LIO bits are not evidence of Sony support). vfs_aio.c is standard, not a NOSTD module dependency. No submitted/completed/cancelled request and notification oracle; leave the entire AIO lifecycle disabled. | — |
| 315 | `aio_suspend` | stub 0x2690 | STD | **D** | The 9 aiocb/sigevent shapes survive in 15 (private kernelinfo became spare; added LIO bits are not evidence of Sony support). vfs_aio.c is standard, not a NOSTD module dependency. No submitted/completed/cancelled request and notification oracle; leave the entire AIO lifecycle disabled. | — |
| 316 | `aio_cancel` | export phnjLKz4njM | STD | **D** | The 9 aiocb/sigevent shapes survive in 15 (private kernelinfo became spare; added LIO bits are not evidence of Sony support). vfs_aio.c is standard, not a NOSTD module dependency. No submitted/completed/cancelled request and notification oracle; leave the entire AIO lifecycle disabled. | — |
| 317 | `aio_error` | export YD9sqo0Q620 | STD | **D** | The 9 aiocb/sigevent shapes survive in 15 (private kernelinfo became spare; added LIO bits are not evidence of Sony support). vfs_aio.c is standard, not a NOSTD module dependency. No submitted/completed/cancelled request and notification oracle; leave the entire AIO lifecycle disabled. | — |
| 324 | `mlockall` | stub 0x1230 | STD | **D** | MCL_CURRENT=1/MCL_FUTURE=2 scalar ABI matches 9. Need a bounded RLIMIT_MEMLOCK and locked-page accounting fixture covering lock plus unlock, not a resource-dependent success or an isolated no-op unlock. | — |
| 325 | `munlockall` | stub 0x1250 | STD | **D** | MCL_CURRENT=1/MCL_FUTURE=2 scalar ABI matches 9. Need a bounded RLIMIT_MEMLOCK and locked-page accounting fixture covering lock plus unlock, not a resource-dependent success or an isolated no-op unlock. | — |
| 326 | `__getcwd` | export Qsxbb+aty0U | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 327 | `sched_setparam` | stub 0x1270 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 328 | `sched_getparam` | stub 0x1290 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 329 | `sched_setscheduler` | stub 0x12b0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 330 | `sched_getscheduler` | stub 0x12d0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 332 | `sched_get_priority_max` | stub 0x1310 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 333 | `sched_get_priority_min` | stub 0x1330 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 334 | `sched_rr_get_interval` | stub 0x1350 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 335 | `utrace` | export O-ZI7tPijow | STD | **D** | utrace pointer/size ABI matches; KTRACE must be configured. Without an active KTR_USER tracer the implementation returns success without copying anything. No trace-payload oracle; no no-op enablement. | — |
| 337 | `kldsym` | export 40NtJm4om0A | STD | **W** | kernel modules (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 341 | `sigsuspend` | stub 0x2a90 | STD | **D** | sigsuspend sigset layout matches 9, but a positive wake requires handler/frame/sigreturn delivery. Context slots 417/421–423 remain undecided; do not mistake EFAULT for a wait/restore test. | — |
| 343 | `sigpending` | stub 0x930 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 345 | `sigtimedwait` | stub 0x2ab0 | STD | **E** | P: old 16-byte sigset/timespec and 80-byte siginfo; blocked pending signal then zero-time EAGAIN | state |
| 346 | `sigwaitinfo` | stub 0x2ad0 | STD | **E** | P: old siginfo signo/pid/uid/code/value fields; consume self SI_LWP without a signal frame | state |
| 359 | `aio_waitcomplete` | export kT7ArRAAzRA | STD | **D** | The 9 aiocb/sigevent shapes survive in 15 (private kernelinfo became spare; added LIO bits are not evidence of Sony support). vfs_aio.c is standard, not a NOSTD module dependency. No submitted/completed/cancelled request and notification oracle; leave the entire AIO lifecycle disabled. | — |
| 378 | `nmount` | export 3YnXspQNyw8 | STD | **W** | mounting file systems (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 390 | `kenv` | export t5Buq8foIvg | STD | **W** | the kernel environment (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 391 | `lchflags` | export DPd5RrM+-+A | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 392 | `uuidgen` | stub 0x13f0 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 393 | `sendfile` | stub 0x1370 | STD | **D** | sendfile old sf_hdtr/iovec and off_t/sbytes shapes match, but has seven syscall arguments. sc6 cannot supply the stack argument; need a seven-argument raw wrapper and end-to-end header/file/trailer transfer fixture. | — |
| 395 | `getfsstat` | export EARPL-r8jf0 | COMPAT11 | **A** | COMPAT11 capacity uses sizeof(ostatfs) but copies freebsd11_statfs; possible guest buffer overrun; bounded adapter and small-buffer canary required. | — |
| 396 | `statfs` | export ngZnQWyUvGI | COMPAT11 | **C** | F: COMPAT11 statfs 472 B, not the larger native mount-name layout | files |
| 397 | `fstatfs` | stub 0xf50 | COMPAT11 | **C** | F: COMPAT11 statfs 472 B, old version/block size; bad fd checked | files |
| 400 | `ksem_close` | stub 0x1410 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 401 | `ksem_post` | stub 0x1430 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 402 | `ksem_wait` | stub 0x1450 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 403 | `ksem_trywait` | stub 0x1470 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 404 | `ksem_init` | stub 0x1490 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 405 | `ksem_open` | stub 0x14b0 | NOSTD | **E** | I: master (not the fallback struct in uipc_sem.c) retains idp/name/oflag/mode/value argument order | ipc |
| 406 | `ksem_unlink` | stub 0x14d0 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 407 | `ksem_getvalue` | stub 0x14f0 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 408 | `ksem_destroy` | stub 0x1510 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 429 | `sigwait` | stub 0x1530 | STD | **E** | P: exact rax=0 success and carry-clear EFAULT, output sentinel and consumed-signal checks; see correction above | state |
| 430 | `thr_create` | stub 0x1550 | STD | **A** | thr_create takes ucontext, whose extension flags/xstate/TLS slots changed since 9; COMPAT11 ino64 does not adapt contexts. Blocked on the 417/421–423 context work. | — |
| 441 | `ksem_timedwait` | stub 0x1610 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 442 | `thr_suspend` | stub 0x1630 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 443 | `thr_wake` | stub 0x1650 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 444 | `kldunloadf` | stub 0x1670 | STD | **W** | kernel modules (op-5xv.8); existing chapter 03 policy, unchanged. | — |
| 456 | `sigqueue` | stub 0x16d0 | STD | **D** | Opaque pointer-sized sigval ABI retained; sole-purpose signal sender deferred until op-gf6.22. | — |
| 457 | `kmq_open` | export 3VpUbHUfQLM | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 458 | `kmq_setattr` | export adCOiUc2758 | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 459 | `kmq_timedreceive` | export AUbtwPEbmXo | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 460 | `kmq_timedsend` | export IMb6dZxKqrY | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 461 | `kmq_notify` | export wl-GeZ-8gGQ | NOSTD | **D** | Signal notification deferred until op-gf6.22; no NONE/cancel-only adapter exists, so the whole record remains missing. | — |
| 462 | `kmq_unlink` | export NTkdvODRVXA | NOSTD | **E** | I: old intptr_t semid or 64-byte mq_attr/80-byte sigevent; real module-backed lifecycle | ipc |
| 465 | `aio_fsync` | export j64iXjsjnCY | STD | **D** | The 9 aiocb/sigevent shapes survive in 15 (private kernelinfo became spare; added LIO bits are not evidence of Sony support). vfs_aio.c is standard, not a NOSTD module dependency. No submitted/completed/cancelled request and notification oracle; leave the entire AIO lifecycle disabled. | — |
| 475 | `pread` | stub 0x29b0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 476 | `pwrite` | stub 0x29d0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 479 | `truncate` | stub 0x29f0 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 480 | `ftruncate` | stub 0x2950 | STD | **E** | F: int fd plus signed 64-bit off_t (no obsolete padding argument at 480); grow shm, map shared and write both ends | files |
| 481 | `thr_kill2` | stub 0x1730 | STD | **D** | thr_kill2 scalar pid/tid/signal ABI matches 9. The measured minus-one exception for 433 does not establish 481 behavior; cross-process visibility/permissions and Sony sentinel handling are untested. Adapter need remains uncertain. | — |
| 483 | `shm_unlink` | stub 0x1770 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 484 | `cpuset` | export itioQwmJGys | STD | **D** | cpuset/cpuset_setid int id and which/id_t argument widths match 9. No new-set/reparent/destruction lifecycle oracle. 486/488 test only existing set id and a subset/restored thread affinity. | — |
| 485 | `cpuset_setid` | export BiHHifIvX88 | STD | **D** | cpuset/cpuset_setid int id and which/id_t argument widths match 9. No new-set/reparent/destruction lifecycle oracle. 486/488 test only existing set id and a subset/restored thread affinity. | — |
| 486 | `cpuset_getid` | stub 0x1790 | STD | **E** | P: legacy scalar/time/signal/process layouts; process-local or read-only operations | state |
| 488 | `cpuset_setaffinity` | stub 0x17d0 | STD | **E** | P: old sized CPU mask interface; set/read a one-CPU subset and restore/read all 128 bytes, no new cpuset | state |
| 490 | `fchmodat` | export nsBDTu22CBU | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 491 | `fchownat` | export ZUcBjUH-Agc | STD | **E** | F: changes distinct UID/GID relative to dirfd; old fstatat verifies both | files |
| 493 | `fstatat` | export t6haf4s-eE0 | COMPAT11 | **C** | F: COMPAT11 fstatat retains old stat and legacy AT flags | files |
| 494 | `futimesat` | export Fc-j1ASNCfc | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 495 | `linkat` | export WwV9Mv0aV2A | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 496 | `mkdirat` | export uHkueep1tc8 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 499 | `openat` | stub 0x2770 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 501 | `renameat` | export 3P7i3vxeZ18 | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 502 | `symlinkat` | export -f6yjokBu4U | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 503 | `unlinkat` | export tCFbw1wGrqk | STD | **E** | F: scalar/path/fd ABI and old flags; regular-file/relative-directory fixture | files |
| 522 | `pselect` | stub 0x27b0 | STD | **E** | N: BSD sockaddr/msghdr/pollfd/fd_set and legacy selectors; loopback/local peers | sockets |

## Result and follow-up work

129 newly live (`partial`): 119 E, 10 C, all with plain FreeBSD dispatch.
60 remain missing: 10 A, 31 D, 19 W (36 sync withheld after review).
Pre-existing 416 sigaction (freebsd/partial) and 433 thr_kill (adapter/partial) remain unchanged.

Enabled numbers: 9, 10, 12, 13, 15, 16, 23, 24, 25, 27, 28, 29, 30, 31, 32, 33, 34, 35, 39, 41, 42, 43, 47, 49, 53, 57, 58, 60, 79, 86, 89, 90, 92, 93, 95, 96, 97, 98, 100, 104, 105, 106, 116, 117, 118, 120, 123, 124, 126, 127, 128, 131, 133, 134, 135, 136, 137, 138, 147, 182, 183, 188, 189, 190, 191, 192, 194, 195, 196, 206, 209, 254, 272, 274, 276, 289, 290, 310, 326, 327, 328, 329, 330, 332, 333, 334, 343, 345, 346, 391, 392, 396, 397, 400, 401, 402, 403, 404, 405, 406, 407, 408, 429, 441, 442, 443, 457, 458, 459, 460, 462, 475, 476, 479, 480, 483, 486, 488, 490, 491, 493, 494, 495, 496, 499, 501, 502, 503, 522.

Adapter/lifecycle follow-up numbers: 2, 59, 66, 75, 80, 203, 204, 251, 395, 430.
The process group belongs with op-s98.9; the VM range group belongs with the 16 KiB
VM adapters; 430 belongs with context/return ABI work. These are follow-up scopes
for separate beads; no bd operations were authorized.

Deferred compatible/unproven numbers: 7, 37, 44, 56, 82, 83, 122, 140, 233, 236, 237, 238, 239, 255, 256, 314, 315, 316, 317, 324, 325, 335, 341, 359, 393, 456, 461, 465, 481, 484, 485.
37/456/461 belong with signal frame/return; 80 needs an atomic credential
adapter and 395 needs a bounded statfs adapter. Group AIO in one follow-up with
submit/completion/error/cancel/notification tests;
group 236–239 with 235 and op-s98.12; group 83/341 with signal-frame/return work.
481 needs a Sony-specific measurement before deciding whether an adapter is needed.
The remaining D rows state their required fixture. Existing W policy stays unchanged.

## Validation and owner gate

Historical pre-rebase validation, after restoring 416/433 and the IPMI signal
cases to main behavior, passed:

* `python3 tools/contracts/contracts.py check`: 364 syscalls, 23 structs; pinned
  facts, generation and sysent drift checks passed.
* `python3 -m unittest discover -s tests/orbis -p 'test_*.py'`: **195 tests,
  3 skipped**, including FreeBSD-target layout compilation and freestanding
  link/envelope checks of all four SCE images and both native cleanup/signal helpers.
* `python3 -m unittest discover -s tools/contracts -p 'test_*.py'`: **97 tests**,
  including the git subprocess-reader integration tests.

The initial implementation also compiled the boundary header with `_KERNEL`
against the existing generated OPENPROSPERO kernel headers (syntax only).
The reviewed VM log is historical evidence from the owner; the changed images
and runner were **not rerun in a VM here**. No new real-title behavior is measured.
Authinfo validation reported zero external-store entries and one console fixture,
as with the existing fixture-backed policy. The owner gate must build/install the
Orbis module with sem/mqueuefs available and run `tests/orbis/run.py`, then replay
the title trace to confirm the disappearance of 97/209/480 ENOSYS and the shm SIGBUS.

Rebase follow-up host validation (no git/bd/VM commands):

* Orbis host suite: 216 tests, 3 skipped. This includes actual packed traversal
  replay, shell execution with host stand-ins for jail placement and failure cleanup,
  live jail-probe expectations, native layout compilation and freestanding builds
  of the four test images, Sony cleanup twin, jail privilege images and native helpers.
* Contract host suite: 91 tests passed using the pinned read-only object reader;
  the six tests specifically exercising the git subprocess reader were excluded.
* Contract check: 364 syscalls and 23 structs passed facts, anchor, generation,
  module and sysent comparisons. The unchanged contract logic read SHA-1-verified
  pinned objects through the session-only reader; the working Lua generator was
  byte-compared with the pin before running it. The normal git-based pin check was
  not run. No alternative reader or validation bypass was committed.

The owner still runs the VM gate, including the newly live jail denials and the
changed priority/credential/signal checks. These source-based expectations are not
claims of a fresh runtime pass.

Historical review-round-2 gate: `tools/check.sh all` passed 184/184 checks
(`obj/check/20261021-134457/`), before the stopped-target scheduler probes.
