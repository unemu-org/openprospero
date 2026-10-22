# T2 — SysCore spawn console and deci selection (op-mol.17)

2026-10-22, `t2/spawn-console`. Step 1 findings followed by Step 2 and
supervisor review corrections. No console contact by this worker. No Sony
bytes, disassembly or decompiled code are included.

## Evidence and limits

**READ, orbdata:** all references below use the commit in
[`contracts/orbdata.lock`](../../contracts/orbdata.lock),
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, through `git show`:

- `external/ps4libdoc/known-names.json#names` identifies the imports used
  below, including `QNjGUdj1HPM` (IsDevKit), `miPa6vSAqos` (IsKratos),
  `6c3rCVE-fTU` (_open), `S76vfDNu6eI` (tcsetsid), and
  `9Iem9Wk07xU` (__sys_rdup). Import presence is also recorded in
  `external/ps4libdoc/system/sys/SceSysCore.elf.json`, the non-exported
  `libkernel` library entries.
- `measured/ps4/libkernel/core.json#functions`, selected by those NIDs,
  provides the library-side records. It does **not** provide the complete
  SysCore spawn control flow. In particular, tcsetsid's recorded reachable
  getsid syscall is not a complete description of its terminal operation.
- `measured/ps4/libkernel_devtoollog/kernel.json#kernel.calls.found[354..356]`
  and `#kernel.strings.found[22..24]` reference the three deci stdio names.
  These are static library observations, **not** a retail device listing or
  measurements of a deci driver. They do not establish permissions, minor
  numbers, transport, ioctl support or EOF behavior.

**READ, local PS4 11.00 images:** independently followed imports,
relocations and control flow in the external firmware dump identified by
[S23 section 1](s23-syscore-boot.md#1-evidence-and-limits-of-the-result).
SysCore's SHA-256 matches S23. Offsets below are module-relative VAs,
not file offsets and not runtime addresses. Behavioral descriptions here
supplement the orbdata references; they are not new measured ABI records.

**MEASURED, OpenProspero VM, not PS4:**
`$MAKEOBJDIRPREFIX/s24/runs/r17-appinfo/trace.txt`, with
`MAKEOBJDIRPREFIX=/Users/mikolajmikolajczyk/src/orbkit-dev/obj`.
[S24 r17](t2-appinfo-write.md#s24-re-run-r17-supervisor) describes the run.
The trace records failed syscalls, path opens and process events; it is not
a capture of the spawn argument structure or every successful syscall.

## The actual selection: a spawn argument, not development mode

**READ:** the spawn worker at SysCore+0x21d0 receives an argument record.
At +0x22a7 it tests the 32-bit member at record offset +0x20. Zero selects
the console branch; nonzero selects the deci branch. There is no dipsw,
612, sysctl, access/stat or failed-console-open fallback in this selection.

The common spawn routine +0x1e30 copies its first stack argument into
that member at +0x1e7f. Wrapper +0x2110 supplies the constant **1** at
+0x2124. Main calls that wrapper at +0xcb7 for ShellCore; +0x11c9 and
+0x123d in the later start phase also use it. The +0x2140 wrapper used by
the service-launch helper (+0x3922) likewise supplies 1 at +0x2173.
Other wrappers supply 0; the worker supports both contracts.

**READ + MEASURED inference for r17:** the exact child-side check is the
nonzero record member at +0x22a7, populated by the selected spawn wrapper.
The failed open's runtime string address, `0x492c95`, agrees with the
child branch's module-relative string +0x92c95. Both children actually
enter this branch. ShellCore's static call chain explicitly supplies 1;
the trace alone does not identify the second child's intended executable
or dynamically capture the member's value. There is no basis to attribute
either deci open to a development-mode answer or 612 flags.

**READ:** SysCore's **own main startup** makes a different choice at
+0x466–+0x476: IsDevKit, then IsKratos if the former returns zero. A nonzero
result takes main's deci setup; two zero results call the console helper
+0x100 at +0x7c7. This is DevKit/Kratos, not DevKit/TestKit. The predicates
read `machdep.idps`; IsKratos has an additional dipsw-dependent branch on
the relevant product type (see [T1 dipsw](t1-dipsw.md)). They do not set
the spawn record's console/deci member. The current system-profile IDPS
answer in `sce_sysctl.c` is explicitly an assumed retail CEX value.

## Open order, descriptors and terminal operations

**READ, child after appinfo and optional chroot/container/budget setup:**

| Selected branch | Operations before optional rdup/exec |
|---|---|
| Member zero, +0x22ae–+0x235e | Open `/dev/console` O_RDWR. On -1, `exit(1)`. On success call setsid; if it fails, call getsid(0). Pass the resulting SID and the opened fd to tcsetsid, then dup2 that fd onto 0, 1 and 2. This block does not check the tcsetsid or dup2 results, and does not close an extra original fd. |
| Member nonzero, +0x22d2–+0x231c | Open `/dev/deci_stdin` O_RDONLY, then `/dev/deci_stdout` O_WRONLY, then `/dev/deci_stderr` O_WRONLY. Test each result for failure and abort immediately on error. No console open, dup2, setsid, tcsetsid or ioctl occurs in this branch before the common continuation. |

**READ:** libkernel_sys's tcsetsid wrapper at +0x12130 checks
getsid(0) against the supplied SID, then issues `TIOCSCTTY`
(0x20007461) on the supplied fd; a SID mismatch gives EINVAL. These
operations belong to the console branch, not the deci branch.

**READ:** the spawn uses `rfork(0x1030)` with RFCFDG, so its file table
starts empty ([fork note](t2-fork-exec-wait.md)). The deci opens therefore
allocate descriptors 0, 1, 2 by ordinary lowest-free-fd allocation; the
worker does not duplicate them or check their exact numbers. The earlier
named-semaphore handle is closed before appinfo/stdio setup. Inheriting
the launcher's stdout cannot satisfy this contract.

The common continuation at +0x2363 may use syscall 603 rdup when the
source pid, fd array and positive count are supplied; it expects appended
descriptors starting at 3. Otherwise it proceeds to execve at +0x23db.
A deci failure saves errno into the shared spawn result and calls
_exit(-1) at +0x23f0. 603 remains missing in the contracts; fixing stdio
does not establish that every later spawn contract is complete.

**READ, parent startup:** the console helper +0x100 first opens console
O_RDWR, then closes 0/1/2 and duplicates the opened fd to them only on
success. Main's deci setup instead closes 0/1/2 before opening the three
deci names. Neither describes a child trying console before deci.

**MEASURED, r17:** parent PID 1291 fails console opens O_WRONLY and O_RDWR
at trace lines 72 and 167. Children 1296 and 1297 are created at lines 711
and 731, fail the first deci open at lines 713 and 738, and exit at lines
714 and 740. No child exec event occurs. Stdout/stderr opens and terminal
ioctls are unreachable after that first failure; their behavior above is
READ, not measured by r17. Successful appinfo writes are established by
the preceding implementation and supervisor report, not a new success
event in this failure-oriented trace.

## Retail device inventory: still an owner question

**READ, evidence search:** no retail `/dev` listing establishing these
four names was found in the pinned orbdata's hardware records or in
`docs/research/console-*.md`, `console-results.md` and
`s22-console-results.md`. The similarly named console-results document
concerns the FreeBSD VM's log transport. Strings in a library do not prove
that a retail PS4 exports the corresponding nodes. S23's description of
the child branch as “devkit” is too broad: its concrete callers explicitly
request deci independently of main's machine check.

**Owner-only console question:** on the existing retail PS4 11.00, obtain
a read-only `/dev` directory listing through the existing ps4-abi harness
(directory enumeration and lstat/readlink) or an FTP directory listing.
Record whether `console`, `deci_stdin`, `deci_stdout`, `deci_stderr` and
`deci_tty*` exist; for each, record type, mode, uid/gid, device identity
where available, and symlink target. Record the collecting process and
sandbox/privilege context: absence from a title's view is not proof of
absence for SysCore. Do not read terminal input or write to the nodes.
A listing alone cannot establish deci I/O semantics; fd metadata for
SysCore/ShellCore would additionally test the stdio model from S23.
The worker neither contacts the console nor runs these observations.

## Decision and implementation boundary

**READ:** chapter 07 and the current devfs rules prohibit exposing the
host console. T1 tests deliberately assert that it is absent. A new
deci cdev implementation or a development-mode change requires the
supervisor decision specified in this task. Changing development mode
would not change the demonstrated child argument in any event.

**ASSUMED, recommendation:** prefer a supervisor-owned FreeBSD pty or nmdm
backend with jail-local names, retaining the hidden host console. This
needs no Sony device driver in principle. It is a candidate, not a
demonstrated deci contract or an implemented backend. The existing runtime
contains authinfo policies but no supervisor/terminal owner to allocate,
retain and drain such a pair. A symlink alone does not provide its peer,
lifetime, input/EOF policy or output draining. An independent keeper
process would add a moving part beyond the current ADR-010 inventory.

**READ, FreeBSD feasibility:** at `tools/pins`' stable/15 revision,
`sys/fs/devfs/devfs_vnops.c:devfs_symlink` supports covering a kernel
entry with a mount-local user symlink. Rules are applied to that symlink
as well. `sys/kern/tty_pts.c` supplies existing ptys and
`sys/dev/nmdm/nmdm.c` supplies existing back-to-back ttys. None by itself
implements the missing allocation/peer/lifecycle policy. Merely adding
`console unhide` would expose the original host device before safe setup
and is not an acceptable alias implementation.

Supervisor options and costs:

1. **Recommended:** settle the retail inventory and select existing tty
   endpoints under the supervisor. Define separate/shared streams,
   input/EOF, output collection, lifetime and fail-closed alias setup;
   then implement that bounded part of the supervisor with guest tests.
   Cost: userspace lifecycle and jail setup work, no new kernel driver.
2. Implement genuine deci cdevs after obtaining their observable contract.
   Cost: new kernel code, locking/lifetime review and I/O/ioctl tests;
   explicitly requires approval. Open success alone is insufficient
   evidence for a driver that discards input/output.
3. Expose the host console: requires reversing chapter 07, risks stealing
   root terminal input, and still does not supply the three deci nodes.
   Not recommended. Changing dipsw or 612 is not a solution to this check.

**Step 1 handoff (`f657e16`):** Step 2 had not run. No new driver or host-console exposure was justified
by Step 1, and no functioning existing-tty setup has been established.
The supervisor must choose the endpoint/lifecycle contract before this
worker can implement a concrete route; this is not a claim that a new
deci driver is technically necessary. Build, VM gate and S24 are reserved
for the supervisor after implementation.

## Step 1 local checks

`PYTHONDONTWRITEBYTECODE=1 python3 tools/contracts/contracts.py check`
passes against the pinned inputs. Host unittest discovery passes 98 tests
under `tools/contracts` and 340 under `tests/orbis`, with three existing
fixture-dependent skips. Both suites emit Python ResourceWarnings; neither
reports a failing test. `git diff --check` and a whitespace check of this
new, untracked note pass. No code changed, no guest ran, and no bd, commit,
push or Dolt sync command was run.

## Step 2 — owner decision and supervisor review corrections

**Owner decision, 2026-10-22, following Step 1 commit `f657e16`:** use
existing FreeBSD terminals for the four Sony names, owned by today's jail
launcher, with output collection and no supplied input. No new kernel
driver, host console exposure, dipsw change or new daemon. This supersedes
the pending implementation decision at the Step 1 handoff above.

**MEASURED, subsequently supplied by the owner:**
[`tests/experiments/t2_dev_list.expected`](../../tests/experiments/t2_dev_list.expected)
records the retail console and deci device identities and permissions.
The console is a different device from each deci stream; the three deci
streams are also distinct devices on retail. The modes adopted below
come from that fixture, not the earlier absence of a listing in orbdata.
The inventory question from Step 1 is therefore answered for this process
view. Deci transport and ioctl semantics remain unmeasured.

**READ, supervisor review of `b170067`, independently checked in pinned
FreeBSD source:** `kern_proc.c:killjobc` signals the foreground process
group and invokes `VOP_REVOKE(REVOKEALL)` when a controlling session leader
exits. Sharing console's tty with child stdio therefore revokes the
children's descriptors too. `tty.c:tty_wait_background` can SIGTTIN-stop a
background reader of its session's controlling terminal. `ttydev_open`
resets termios on the first open after the last close; configuring A and
then closing it did not retain raw/CLOCAL state. `jail_remove` and
nmdm/destroy_dev_sched teardown are asynchronous. These findings replace
the original shared-pair design, not Sony kernel measurements.

**MEASURED, supervisor gate on `6a3a657`:**
`$MAKEOBJDIRPREFIX/check/20261022-083302/orbis.log` reports
`jexec: jail "sony" is dying` from the first jail checks onward. The hook
failed during `exec.created`; the jail never became usable. Earlier host
unit passes did not establish guest startup.

**READ, supervisor review of that failure, verified against FreeBSD source:**
`devfs_rule.c` populates hidden B with `DE_WHITEOUT`, and devfs readdir
omits that entry. The hook incorrectly checked clone completion in the
jail's directory, so its grep always failed. Pair detection now enumerates
host `/dev` exclusively, both after cloning and during the bounded stale
wait. It checks all four names during teardown: nmdm releases A and B
separately, so disappearance of A does not establish disappearance of B.
Observation never uses stat/lookup of pair names in either mount; the
explicit jailed lookup that intentionally clones a pair remains distinct.

**MEASURED, supervisor gate on `f5087de`:**
`$MAKEOBJDIRPREFIX/check/20261022-084517/orbis.log` reaches 216/223 checks.
The jail starts and the terminal behavior checks pass, but the direct
restart fails with nullfs `Resource deadlock avoided`; the lifecycle
failure leaves no jail for the subsequent title checks. The rc.d wrapper
reports zero even on this failed restart, and a later pair-name poll
returns zero because the failed start created no devices. Neither zero
establishes successful teardown.

### Mechanism and owner

**READ:** `tools/build/mkimage.sh` enables the base `rc.d/jail` service,
which creates `sony` at boot using `tools/build/jail.conf`.
`tests/orbis/run.py` (called by `tools/check.sh`) and `syscore_guest.sh`
(called by `syscore_explore.py`) use that existing jail through jexec.
Its `exec.created`, `exec.prestop` and `exec.poststop` hooks are the common
owner; the last waits for asynchronous teardown before managed unmounts.

**ASSUMED implementation policy, supervisor-approved two-pair mapping:**

| Pair | Jail aliases on A | A permissions | Output log |
|---|---|---|---|
| `nmdm-orbis-sony-console` | `/dev/console` | 0600 | `/var/log/orbis-sony-console.log` |
| `nmdm-orbis-sony-deci` | `/dev/deci_stdin`, `/dev/deci_stdout`, `/dev/deci_stderr` | 0666 | `/var/log/orbis-sony-deci.log` |

Each pair has a base cat drain that retains both A and B. Only the console
pair is used as a controlling terminal by the known spawn paths; neither
launcher nor drain claims a ctty. The deci pair remains independent of
console's session, foreground pgrp and revocation. The three deci aliases
still share one tty by the review decision; this is not a reproduction of
retail's three distinct device identities. Stdin receives no input and
blocks. Native tty semantics, including console revocation on session
leader exit, remain in force. Unknown ioctls retain native tty behavior.

**READ, ADR-010 rationale:** nmdm is an existing base kernel module; it
requires no new kernel source, private protocol, binary or build. The
shell hook uses base tools. A short-lived base sleep with B open bootstraps
each pair's carrier handshake, then exits before aliases are exposed.
Only the two base cats persist, scoped to this jail's lifecycle.
script(1)/pts would claim the slave as its child's controlling terminal
and require a different owner; nmdm permits separate tty/session lifetimes
without a custom pty owner. opsupervisor is not implemented here.

### Allocation, exposure and teardown

The start hook enumerates host `/dev` and waits up to 100 x 0.1 seconds
for all four stale pair names to disappear,
then fails with a diagnostic if they remain. This handles asynchronous
old-jail teardown during a direct `service jail restart sony`; it does not
steal or reuse old devices. Enumeration avoids cloning missing names with
host credentials. Every alias has an explicit existing-file-or-symlink
rejection; this does not rely on `set -e` inside an AND list.

**READ, pinned stable/15:** a jailed lookup of hidden B still invokes the
clone handler and creates both nodes with jail credentials. The ruleset
exposes only the two A sides, with the fixture-derived modes. The hook
confirms cloning by enumerating host `/dev`, where B is visible, then
unhides B temporarily in the jail's devfs mount, starts a bounded temporary B
opener, then starts the permanent drain. The permanent jailed shell opens
A on fd 3 and B on fd 4, configures both raw, no-echo and CLOCAL, and execs
base cat with stdin duplicated from fd 4. Both retained fds survive exec;
cat does not reopen a path that could already have been hidden. Killing the temporary
opener therefore cannot cause a last close or reset termios. The temporary
opener, clone and readiness waits are bounded; startup failure removes
only owned aliases and kills its partial setup inside the jail.

B is hidden again before alias creation. **No B unhide rule persists**:
`devfs rule applyset` keeps B hidden instead of reopening it. Native tty
modes are on the A cdevs, so they are effective through all aliases.
The console symlink is unhidden, followed by `console type tty hide` for
the covered host cdev. Removing the alias still cannot uncover the host
console. All processes in the jail see the same two endpoints.

The pre-stop hook removes aliases but sends no signal to either drain.
The cats ignore SIGTERM so they keep draining while stop.timeout signals
Sony processes, including their final writes through retained descriptors.
Base jail removal finally SIGKILLs the drains. This consumes the default
10-second stop.timeout grace; SIGKILL itself offers no userspace cleanup
or guaranteed final queue flush. Closing the last endpoints starts nmdm's
scheduled destruction, rather than synchronously releasing the mounts.
The post-stop hook now waits before jail(8)'s managed unmounts. Each
attempt reads and discards the jail devfs directory to refresh its dead
device entries,
enumerates host `/dev` for all four names, and uses `jls -d -j sony jid`
to include dying jails. It succeeds only when both devices and the jail
are gone, or fails with a diagnostic after a wait derived from
`sysctl -n net.inet.tcp.msl` (milliseconds): 2*MSL plus a 15-second margin,
rounded up to whole seconds and polled once per second. A failed or
nonnumeric sysctl read falls back to 30000ms, giving 75 seconds.
`exec.timeout` is 120 seconds, leaving room above this default wait;
deployments raising MSL must also keep exec.timeout above the derived wait.
Readdir does not expose B, change rules or look up cloneable pair names.
A refresh failure is ignored: jail(8)'s `-C` cleanup can invoke poststop
after the devfs mount is already gone. Device and dying-jail checks still
run after that failure. There is no new process persisting beyond the
existing two drains, no additional
signal sender and no forced unmount. The base module stays loaded. Direct
kernel jail removal also kills the drains, but managed unmount ordering
belongs to jail(8)'s configured hooks.

**READ, pinned FreeBSD shutdown ordering and failure mechanism:**

- `usr.sbin/jail/jail.c:109-120`: `exec.prestop`, `exec.stop`,
  `stop.timeout`, `IP__OP` (remove), `exec.poststop`, optional procfs/fdescfs
  unmounts, devfs unmount, fstab/mount-entry unmounts. Poststop precedes
  unmount; `exec.release` is the hook after unmount (`jail.c:127`).
- `usr.sbin/jail/command.c:310-323,923-964`: stop.timeout sends SIGTERM
  and waits; `IP__OP` calls jail_remove and immediately advances.
  `sys/kern/kern_jail.c:3715-3717,3663-3677` marks the prison dying,
  sends SIGKILL without waiting for process exit, and releases its root
  vnode only when the last references are removed. Last-reference cleanup
  can be queued (`kern_jail.c:3324-3337,3396-3410`).
- `sys/fs/devfs/devfs_vfsops.c:182-187` calls vflush without FORCECLOSE on
  a normal unmount; `sys/kern/vfs_subr.c:4259-4292` returns EBUSY for
  referenced vnodes. Nullfs similarly returns vflush errors
  (`sys/fs/nullfs/null_vfsops.c:284-296`). An unremoved nullfs root
  causes the next mount over its own lower vnode to return EDEADLK
  (`null_vfsops.c:163-170`).
- Device credentials also retain jail references (`kern/kern_conf.c:823`,
  `fs/devfs/devfs_devs.c:181-182`). Readdir invokes populate
  (`fs/devfs/devfs_vnops.c:1513-1517`), which purges destroyed entries and
  drops their device references (`devfs_devs.c:526-560`). Refreshing both
  jail and host views avoids waiting forever on stale devfs credentials.
- **READ, final supervisor review of `1df1838`:** TCP TIME_WAIT retains
  `inp_cred` (`netinet/in_pcb.c:648,1710`). With `ip4=inherit` and
  `nolocaltimewait` false by default (`netinet/tcp_timewait.c:91`), an
  active close can keep the prison dying for 2*MSL
  (`tcp_timewait.c:189`), around 60 seconds at the default setting.
  The sysctl reports milliseconds (`netinet/tcp_timer.c:107-110`). This
  replaces the earlier ten-second release wait; the separate ten-second
  startup stale-device check is unchanged. Cleanup commands also invoke
  poststop (`usr.sbin/jail/jail.c:131-138`), so its directory refresh must
  tolerate an already unmounted devfs. The rules ioctl was not special:
  readdir also populates devfs and works on an ordinary directory after
  unmount, avoiding the old ENOTTY failure.
- `libexec/rc/rc.d/jail:585-591` hides jail(8)'s captured errors if the
  jail is no longer visible to ordinary jls. This explains the misleading
  service status/output; the gate must check actual state and mounts.

**ASSUMED causal attribution, supported by the ordering and gate output:**
the asynchronous drain/device/prison cleanup raced the normal unmounts.
The gate log exposes the later EDEADLK, not the suppressed unmount errors;
EBUSY on the original unmount is a source-supported inference, not a
captured errno. The supervisor must verify teardown with the rerun below.
Console ctty revocation invalidates the console drain's held A fd too;
retention does not protect that vnode from `VOP_REVOKE(REVOKEALL)`.
The next console A open reinitializes termios to defaults. Separating deci
keeps that event away from child stdio and deci's retained termios.

S24 excludes both exact drain PIDs from its Sony process snapshots and
keeps both drains while terminating Sony clients. It collects the logs as
`runs/<label>/terminal.txt` (console) and `deci.txt` (deci). The VM's jail
shutdown ends the drains. Removed host-console/tty exposure workarounds
remain unavailable.

### Tests and evidence limits

**Host unit tests on fakes:** `tests/orbis/test_console.py` executes the
production hook with doubled privileged tools. These are unit checks of
sequencing, arguments, bounded stale waits, foreign-alias rejection,
partial-failure cleanup, two-pair link targets and stop leaving drains
alive. They do not execute real nmdm, devfs, carrier or session behavior.
The earlier fake incorrectly listed hidden B in the jail directory and
therefore missed the startup blocker. The corrected fake separates host
and jail views: cloning creates both host entries but only visible A in
the jail, and devfs unhide/hide toggles B's jail entry. Fake ls rejects
inspection of the jail directory during startup. Release instead models
a discarded readdir refresh. A regression reproduces the old
clone check and requires it to fail, then requires the production hook
to start with the same model using only host listings. Stale-wait checks
exercise each of the four host names, including B left after A is gone.
Poststop unit checks additionally model independently delayed device and
dying-jail release, stale devfs credentials, and the timeout derived from
a faked MSL, including millisecond rounding and the 30000ms fallback on
read failure or nonnumeric output. Cleanup checks require a failed refresh
to leave the wait and release checks running. They verify
refresh/observe/wait sequencing; they do not establish kernel unmount behavior.
The integration checks compile/link the native probe, validate shell
syntax and the contract anchor, compare rule modes with the measured
fixture and require the persistent ruleset to leave B hidden. Verdict
checks reject each missing required guest evidence line.

**Guest regressions added, not run by this worker:**

- Open all deci modes, verify raw/CLOCAL remains set on reopening, write
  stdout/stderr markers; a fork child claims console with setsid/TIOCSCTTY
  and writes its marker. Require the markers in the two drained logs.
- A console session leader forks a reader into a background pgrp of the
  same session. The reader explicitly restores SIGTTIN default/unblocked
  state. For one second the parent checks wait4 with WNOHANG|WUNTRACED:
  any stop (including SIGTTIN) or exit fails. The parent then SIGKILLs and
  reaps the blocked reader, checking its signal status. An outer timeout
  bounds the whole helper; a timeout status is a failure, not evidence of
  blocking. This distinguishes a sleeping read from a job-control stop.
- A console session leader forks a child into another session with deci
  descriptors duplicated to 0/1/2 and writes a pre-exit marker. An independent observer waits for the
  leader's exit before releasing the child via a pipe. The child checks
  fd 0 with poll/termios and writes markers through its retained stdout
  and stderr; both post-exit markers must reach the deci log. This tests
  the actual revocation boundary rather than reopening descriptors. The
  survivor calls setsid and does not test children that stay in SysCore's
  session: those remain subject to normal FreeBSD tty SIGHUP behavior
  when the session leader exits, by design.
- Compare console/deci/host device identities, reapply the ruleset and
  check symlink targets, effective modes and hidden B; remove/restore console's alias and require
  the host cdev to remain hidden. The lifecycle test begins with a direct
  `service jail restart sony`, with no outside poll before that restart.
  It first requires an existing jail; after restart it requires all four
  pair names and both mounts before stopping. A native shell with stdout
  already open on deci installs a SIGTERM handler and signals readiness.
  Stop must capture its final marker and successful exit. The test requires
  all four names and the dying jail to disappear and both nullfs/devfs
  mounts to be absent before the next start. `console-release-polls=0`
  means first-poll absence only; the baseline, release predicate and mount
  checks are separately mandatory. It leaves the jail restored for T1.

Local validation: contracts check passes; host discovery passes 98 tests
under `tools/contracts` and 356 under `tests/orbis`, with three existing
fixture-dependent skips. The focused console suite passes sixteen tests,
including native probe compilation/linking. Existing ResourceWarnings
come from the shared Python build/test helpers. Shell syntax checks and
`git diff --check` pass. No guest execution, kernel build, S24, bd or
commit was performed by this worker; host compilation and fake-tool unit
passes do not establish runtime success. The guest gate is the arbiter:
the supervisor's `1df1838` gate passed 223/223 and S24 r18 removed the
stdio barrier, as recorded below in commit `928caa3`. The final MSL-bound
and cleanup-refresh corrections await a supervisor gate rerun.

### Open questions and accepted gaps

- **P4, supervisor to file:** jailed root can force allocation of unlimited
  hidden nmdm pairs by looking up fresh names. Hiding the entries does not
  prevent the clone handler's allocation. This review explicitly defers
  that isolation issue; no allocator or new privilege policy is added.
- Existing root uid and shared writable jail filesystem gaps remain P4.
- **Accepted console termios gap:** a SysCore restarted within the same
  jail lifetime gets default console termios after its predecessor's
  controlling-terminal revocation. The drain's retained A fd is revoked
  too, so it does not preserve raw/CLOCAL across that event. Deci is
  unaffected; no console reconfiguration process is added.
- The two logs have no rotation or size cap; they are truncated on jail
  start and may grow throughout a long-lived jail. No log-growth fix is
  included in this task.
- Deci I/O/ioctl fidelity and post-exec attempts to claim deci as a ctty
  still require tracing. The known pre-exec deci path makes no such claim;
  the transport is the approved existing-tty approximation.

### Proposed chapter 07 amendment (supervisor to apply)

> The host `/dev/console` remains hidden, including after removal of the
> jail-local alias. Jail-local console and deci stdio use separate
> jail-owned FreeBSD nmdm pairs: console A is 0600 and deci A is 0666,
> following the measured device listing. Only console participates in
> the known spawn paths' controlling-terminal setup. Both base cat drains
> retain A and B, preventing last close during setup, and collect separate
> logs; stdin receives nothing and blocks. Console ctty revocation also
> revokes its drain's A fd; a subsequent console open gets default termios
> (an accepted gap for a SysCore restart within one jail lifetime). Deci
> retains its raw/CLOCAL settings independently. rc.d/jail owns allocation,
> bounded restart waits and teardown. Drains remain active through the
> SIGTERM grace period. Poststop, which runs before managed unmounts,
> refreshes dead devfs entries and waits for devices and the dying jail
> to disappear. Its one-second polls cover 2*MSL plus 15 seconds, rounded
> up, using net.inet.tcp.msl in milliseconds (30000ms on read failure).
> The hook timeout is 120 seconds for the default 75-second wait; raising
> MSL requires sufficient hook timeout too. Cleanup tolerates an already
> unmounted devfs by ignoring directory-refresh failure. Pair observation
> enumerates host
> `/dev`, never stat/lookups that could clone devices; only the intentional
> jailed clone request uses lookup. B stays hidden by the persistent ruleset.
> This two-pair mapping is an approved native tty approximation; the
> retail deci nodes are separate devices and their transport/ioctls have
> not been reproduced. Unlimited hidden nmdm cloning remains a P4 gap.

## S24 re-run r18 (supervisor, 2026-10-22)

Image from `1df1838`, label `r18-console-pairs`, the same wait and the same empty workaround set as
r17. The raw outputs are in `$MAKEOBJDIRPREFIX/s24/runs/r18-console-pairs`. The gate passed 223/223
before the run.

- **The stdio barrier is gone (MEASURED).** Both SysCore spawn children open the deci nodes and reach
  `execve`. Both execs succeed: the trace's `-1 errno -2` is `EJUSTRETURN`, which is the normal
  return of a successful exec. The children are `/system/vsh/SceShellCore.elf` (pid 1340) and
  `/system/sys/fs_cleaner.elf` (pid 1341). SysCore logs `spawn /system/sys/fs_cleaner.elf OK`.
- **The drains work.**
  - `terminal.txt` holds SysCore's own console output, 31 lines starting at `[SceSysCore] launched`.
  - `deci.txt` holds the children's stdout and stderr. Examples are Gnm initialisation and
    Sysmodule messages from pid 1341.
- **Next barriers.** None of them is in this task. Each is filed as its own bead.
  - SysCore calls syscall 454 repeatedly and syscall 609 once; both are unimplemented (`nosys`,
    errno 78). SysCore then sends itself signal 4 (SIGILL), and that ends it. r14 recorded a SIGBUS
    instead (op-mol.15); the earlier stdio and appinfo failures masked this path.
  - ShellCore maps its first 18 modules, then `dynlib_process_needed_and_relocate` fails with
    ENOENT. ShellCore then sends itself signal 10 (SIGBUS). A core is in `cores.txt`.
  - fs_cleaner reads `proc_type_info` flags 0. Its Sysmodule then tries
    `/app0/sce_module/libSceFios2.prx`, gets ENOENT and ends with signal 4. This is the title-style
    preload list chosen for a system process (op-mol.13, `docs/research/t2-proc-type-flags.md`
    section 8).
- **Driver nit.** The final snapshot's `awk` in `syscore_guest.sh` reports "newline in string" when
  more than one drain is alive. It does not affect the run.
