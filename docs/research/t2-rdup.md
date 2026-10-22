# T2 — syscall 603 rdup

2026-10-22; `t2/rdup`. Native implementation and own test fixtures. No
console contact, Beads operation, commit, upstream source change, pin/patch
change, or architecture/ADR edit. **READ** means static source/image evidence;
**MEASURED** identifies the supplied VM observations; **ASSUMED** marks the
unmeasured compatibility/security policy. No retail rdup experiment exists here.

## Evidence and ABI

**READ, orbdata:** references use the full commit in
[`contracts/orbdata.lock`](../../contracts/orbdata.lock),
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`. Consult the records with
`git -C ~/src/orbkit-dev/orbdata show <commit>:<path>`; the records are not
copied into this repository.

| Reference at that commit | What it establishes |
|---|---|
| `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1e10]` | Syscall **603**, stub export NID `9Iem9Wk07xU`. |
| `external/ps4libdoc/known-names.json#names` | `9Iem9Wk07xU` names `__sys_rdup`; `LxIacrWiJ3w` names `sceKernelRdup`. Names alone do not establish behavior. |
| `measured/ps4/libkernel/core.json#functions[9Iem9Wk07xU]` | Stub at `0x1e10` reaches 603; syscall return is passed through. The record explicitly leaves arity, integer return width and kernel semantics unestablished. |
| `measured/ps4/libkernel/core.json#functions[LxIacrWiJ3w]` | Export at `0x16b50` calls that stub, preserves the success result and converts failure to `0x80020000 \| errno`. Its argument-flow records do not bound syscall arity. |
| `external/ps4libdoc/system/sys/SceSysCore.elf.json` | Both exports occur among SysCore's imports. Import presence is not an execution trace. |

**READ, firmware 11.00 callers:** inspected the external expanded ELFs under
`~/ps4-abi-store/ps4/firmware/11.00/`. SHA-256: SysCore
`ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb`;
mini-syscore `2e30b6f08391448d6f18a4a251856e1b46bf144cabb081f63d5f135b71acea39`.
Only descriptions and addresses are retained here, without Sony bytes,
disassembly or decompiled code. SysCore addresses below are module-relative;
mini addresses are offsets from image base `0x400000`.

SysCore's parent spawn routine at `read:SceSysCore.elf@11.00#0x1e30`
saves **getpid()** at `+0x1e9f..+0x1ea4`, in the spawn record's source-PID
member. Its import relocation at `+0xd4cb0` identifies `getpid`
(`HoLVWNanBBc`); the rdup import at `+0xd4f88` identifies `__sys_rdup`.
After `rfork(0x1030)` (`RFPROC|RFMEM|RFCFDG`), the **child** sets up
stdio, then at `+0x2363..+0x23b9` supplies the saved PID in argument 0 and
each source fd in argument 1. It rejects negative returns and checks each
successful return against **3 + index**, before `execve` at `+0x23db`.
Thus the source table is the **parent's**, and the destination is the
**calling child's** cleared table. A parent-side dup cannot satisfy it.
See also [spawn console](t2-spawn-console.md) and
[fork/exec](t2-fork-exec-wait.md).

Mini's child helper `read:mini-syscore.elf@11.00#0x6910` has the same
argument/return pattern at `+0x6a9e..+0x6b05`, using the local 603 stub at
`+0x2f5a0`, then exec at `+0x6b12`. The supplied op-mol.27 research
establishes the launch-specific setup: mini creates two AF_UNIX stream
socketpairs and has AV pull one endpoint of each into **fds 3/4**; it later
has SysCore pull a retained endpoint into **fd 3**. Mini is the source for
both launches. SysCore is the source for its own service children. The
supplied retail holders support the slots, without measuring socket peers.
That op-mol.27 note was supplied in the task; it is not present as a separate
file on this branch.

**READ conclusion:** the used ABI is `int rdup(int source_pid, int source_fd)`;
success returns a new **caller-local fd** for access to the source resource.
The append-slot checks and subsequent exec require a usable descriptor in
the child. There is no flags
argument at these callers. This establishes the two-argument use, rather
than proving every retail extension or special PID selector impossible.
Libkernel's raw wrapper follows the ordinary errno convention; its SCE
wrapper returns the translated error described above.

**ASSUMED:** sharing the source open file description (including file status
and offset) instead of reopening it, lowest-free-fd allocation, all
permission/error details below, explicit self-PID support, rejection of
nonpositive PIDs, and clearing
CLOEXEC/CLOFORK are compatibility choices. Handover across exec motivates
ordinary dup-style flag behavior, but the retail source flags and failure
answers were not measured. The contract remains **partial** for this reason.

## Native implementation and confinement

[`sce_rdup.c`](../../kernel/sys/compat/sce/sce_rdup.c) uses the kernel's
real process/file primitives. It accepts a source of either personality,
provided source and caller have **the identical prison** and `p_candebug()`
allows access. No Sony authinfo bypass is added.

**ASSUMED security choice:** `p_cansee()` would grant descriptor acquisition
based on visibility alone. A readable process list is insufficient authority
to obtain another process's writable files, sockets or directory descriptors.
`p_candebug()` checks credentials, changed-credential status, MAC/visibility
and debug restrictions. The explicit prison equality check also denies
ancestor/descendant prison access that broader privileged visibility might
allow. A real system child denied by this policy must return an error;
retail policy is an unresolved research gate.

**READ, FreeBSD implementation basis:** the pinned stable/15
`sys/kern/sys_procdesc.c:kern_pddupfd`,
`sys/kern/kern_descrip.c:fget_remote/finstall`, and
`sys/kern/kern_exec.c:execve_block_wait` provide the locking/ownership model:

1. `pget(PGET_NOTWEXIT|PGET_NOTID)` obtains a locked process, with no TID
   interpretation. An initial prison check refuses outside targets before
   holding/blocking them. `_PHOLD` prevents exit teardown; an exec block
   stabilizes authorization against exec. Since block-wait can drop the
   process lock, exit and prison membership are checked after it returns.
2. Authorization runs under `PROC_LOCK`. The process mutex is released
   before taking a sleeping filedesc lock. `fget_remote()` holds `p_fd`,
   takes the source filedesc read lock, takes a **file reference**, copies
   capability/descriptor restrictions, then unlocks and drops the table hold.
3. `finstall()` independently locks the **caller's** table, allocates its
   lowest free slot and takes the installed file reference. Source and
   destination filedesc locks are never nested, including for self-rdup.
   The source can close its fd after the snapshot without invalidating the
   held file. A concurrent close/reuse selects whichever file occupies that
   slot at the snapshot, as ordinary fd operations do.
4. The temporary file reference is dropped and copied filecaps freed on
   every post-snapshot path. Successful installation moves the filecaps;
   no Capsicum right is widened. `FD_RESOLVE_BENEATH` is preserved, while
   CLOEXEC/CLOFORK are cleared. Non-passable file types are refused as in
   FreeBSD's remote descriptor transfer.
5. With the process mutex reacquired, exec is unblocked and the process
   hold released. Only successful installation writes the return fd.

This follows WITNESS lock ordering: no sleeping filedesc lock under the
process mutex, and no simultaneous source/destination filedesc locks.
It is a locking argument and host assertion coverage, **not a measured
WITNESS-clean guest run**. The available OPENPROSPERO generated options
have neither WITNESS nor INVARIANTS enabled.

| Condition | OpenProspero result (**ASSUMED** retail compatibility) |
|---|---|
| Missing/nonpositive PID, exiting target, different prison | `ESRCH`; `pget` errors propagate. |
| Same-prison authorization denied | Exact `p_candebug` errno, commonly `EPERM` (or visibility/MAC error). |
| Bad/closed/negative source fd | `EBADF` from `fget_remote`. |
| File table vanished | `ENOENT` from `fget_remote`; no manufactured fd. |
| File type lacks `DFLAG_PASSABLE` | `EOPNOTSUPP`. |
| Caller fd limit/allocation failure | Exact `finstall` error, including `EMFILE`; references/caps released. |

[`syscalls.toml`](../../contracts/orbis/syscalls.toml)'s 603 record retains
its orbdata fact, adds the prototype/guest anchor and declares the native
number collision. Generated **Orbis-only** dispatch/prototype/name/trace
files now point to this handler. Native stable/15 603 remains `pdopenpid`.

## Tests and validation

Own [`rdup.c`](../../tests/orbis/images/rdup.c) runs an Orbis parent and
`rfork(0x1030)` child. It creates a pipe with **42** (two-register ABI),
and a local stream socketpair with 135. It never uses 542, which is Orbis
event-flag wait. The child first confirms its table is empty, pulls stdio,
then pulls the parent's pipe/socket into 3/4. Queued pipe/socket data flows;
the child replies, then execs our native helper, which reads the remaining
pipe byte and replies on the socket. Source CLOEXEC flags remain intact;
the duplicates survive exec without CLOEXEC. Other checks cover self-rdup,
missing PID, bad source fd, cross-prison access, a child dropping to uid
65534 and receiving EPERM, EMFILE/recovery, and use after source close.

[`rdup_native.c`](../../tests/orbis/images/rdup_native.c) also runs
standalone in prison0 and checks native 603 returns a process descriptor
verified by `pdgetpid(520)`, plus EINVAL for invalid native flags.
It uses `PD_DAEMON` so closing its self descriptor does not kill itself.
The bounded `rdup` group in [`run.py`](../../tests/orbis/run.py) registers
the check lines and contract anchor; select with `--only 603` or `--only rdup`.

[`test_rdup.py`](../../tests/orbis/test_rdup.py) executes the production
handler with faultable kernel-service doubles and ASan/UBSan. Fifteen
scenarios assert authorization, process/exec/lock ownership, rechecks after
exec-block sleep, exact error propagation, source-close lifetime, filecaps
ownership and cleanup. This does not emulate actual kernel scheduling.

Local validation:

- Contracts `gen`, `tools/build/sysent.sh`, then `check`: **PASS**,
  365 syscall records / 28 structures. Contracts host suite: **98 PASS**.
- Rdup host/build/selection suite: **3 PASS**; existing selection suite:
  **9 PASS**. Own guest images build using pinned LLVM 22.1.8 and
  `-Wall -Wextra -Werror`.
- All **31** Orbis module translation units compile and link as
  `/private/tmp/op-rdup-check/kernel/orbis.ko.full`, with actual LLVM 21
  kernel warning/ABI flags from the existing build log, including
  `-Werror -Wcast-qual -Wstrict-prototypes -Wmissing-prototypes -Wundef`.
  Generated headers are read from the existing object tree; all new objects
  and compile logs stay in `/private/tmp/op-rdup-check/`.
- Live guest transfer, native isolation, and a WITNESS/INVARIANTS kernel run
  remain **unexecuted**. No console was contacted. The full merge gate and
  S24 service progress are not claimed by compilation/host tests.

## S24 re-run r31 (supervisor, 2026-10-22)

Image from the rebased t2/rdup, label `r31-rdup`. The gate passed 235/235 first. The raw outputs are in `$MAKEOBJDIRPREFIX/s24/runs/r31-rdup`.

- **MEASURED: every SysCore daemon child now reaches `execve`.** That covers `orbis_audiod.elf`, `GnmCompositor.elf`, `SceVdecProxy.elf` and `SceVencProxy.elf`, plus ShellCore and fs_cleaner.
- **Next barrier (MEASURED):** fs_cleaner, VdecProxy, VencProxy, GnmCompositor and audiod each end with signal 4. Their Sysmodule logs `Loading /app0/sce_module/libSceFios2.prx fails ... This process is terminated by an error`. This is the op-mol.19 title-preload classification: the default title profile is applied to system executables that have no policy entry.
- ShellCore takes SIGSEGV at about 9.7 s, as in r30. That crash is not analysed yet.

## Proposed chapter 03 text (not applied)

> **Orbis 603 rdup(source_pid, source_fd)** pulls a referenced open file
> from the source process into the caller's lowest free descriptor slot and
> returns the new descriptor. SysCore/mini-syscore children use it after
> shared-VM rfork with a cleared descriptor table to recover parent-owned
> transports before exec. OpenProspero requires identical prisons and
> `p_candebug` authorization, preserves capability/resolve-beneath restrictions,
> clears CLOEXEC/CLOFORK and propagates native lookup/allocation errors.
> These permission/error/flag details are provisional, not measured retail
> policy. Libkernel supplies the syscall identity and return/error wrappers;
> caller inspection supplies the used argument and fd-handover contract.
> Native FreeBSD syscall 603 remains pdopenpid. See `docs/research/t2-rdup.md`.
