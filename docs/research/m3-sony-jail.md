# M3: Sony processes only in a jail, steps 1 and 1b (`op-gf6.24`, `op-gf6.27`)

State: step 1 implemented on branch `m3/sony-jail`; step 1b implemented on `m3/jail-devfs`
(runtime validation of step 1b is recorded separately below). Labels: **MEASURED** (seen in a run),
**READ** (read in source), **ASSUMED**. Sources: FreeBSD `03d26200a599` (stable/15 pin, read only), OpenProspero
`main` at `b94ff7a`.

## 1. Decision and scope

Owner decision 2026-10-21, replacing D3 of [m1-privileged.md](m1-privileged.md) (and the abandoned
MAC attempt `op-gf6.23`, branch `m3/mac-priv`): the privileges of Sony processes are limited by a
FreeBSD jail, not by a MAC hook and not by per-syscall adapters. Reason: Sony processes run as root;
in prison0 every FreeBSD-class call made live (op-gf6.21: `cpuset_setaffinity` on IRQs or the root
set, `sched_*`/`setpriority` on other pids, `PF_ROUTE` writes, `SOCK_RAW`, ports below 1024, and
already today sysctl writes through 202, op-s98.11) reaches the whole system. A jail is a mechanism
FreeBSD already has (ADR-010) and was already the planned sandbox (chapter 07).

Steps:

1. **Step 1 (`op-gf6.24`).** The kernel refuses to exec a Sony image in prison0. The test runner
   and the VM image start Sony images in the jail `sony`, created by `jail(8)` from
   `/etc/jail.conf`. Initially it used `path = "/"`.
2. **Step 1b (`op-gf6.27`, owner decision 2026-10-21).** Close the host-device exposure now:
   a read-write nullfs view of `/` at `/jails/sony`, with its own devfs and ruleset 100.
   File contents are still shared; no read-only `/system` or supervisor tree in this step.
3. `op-gf6.20`: the supervisor creates the full tree (nullfs, `/system` read-only), including
   the console path views; it retains the separate filtered devfs.
4. `op-gf6.25`: Sony processes run as a title uid instead of root, after a console measurement.

## 2. Kernel: exec of a Sony image in prison0 is refused

`imgact_sce` (`kernel/sys/compat/sce/imgact_sce.c`) checks `jailed(td->td_ucred)` once the image is
recognised as a Sony executable (Sony `e_type`, `PT_SCE_PROCPARAM`, personality loaded) and before
`exec_new_vmspace`. Outside a jail it returns **`EPERM`**:

- The refusal is a policy decision about the caller, not about the file. `EACCES` would send the user
  to file modes and `noexec` mounts; `ENOEXEC` would make `sh` try the file as a script and hide the
  reason. `execve(2)` already documents `EPERM` for policy refusals (traced set-id images, MAC).
- Nothing of the caller changes: the check precedes the address-space replacement, so the caller
  gets the error and runs on (the test checks its VM map, personality data and the `sce_dynlib`
  allocation count over 32 attempts).
- Logging: one kernel line `sce: pid N (comm): exec of a Sony image outside a jail refused: <path>`
  limited to about one per second (`ppsratecheck`, unsynchronized, so concurrent refusals may each log), so a loop of refused execs cannot flood msgbuf, and the
  reason on the caller's terminal (`uprintf`), as the activator's other refusals do.
- Images the activator does not claim (bad magic, native ELF) are not affected; malformed Sony images
  that fail before recognition keep `ENOEXEC`.

New use of FreeBSD internals: `jailed()` and `td_ucred` (registered in ADR-011's checklist).

### Does anything legitimate need prison0? (analysis)

No case found; no knob added (ADR-010).

| Candidate | Finding |
|---|---|
| Test harness (`tests/orbis/run.py`) | Moved into the jail (section 4). The only Sony exec left in prison0 is the "without orbis.ko" check, where no activator claims the image at all. |
| SysCore boot (`op-gf6.19`) | Chapter 08 and `docs/research/s23-syscore-boot.md` §1 already put SysCore under `opsupervisor` in a jail. SysCore's own `nmount` of `/user/data` (s23 table, READ: may fail without exit) is a withheld number (`ENOSYS`); the supervisor mounts the views before the start. |
| `opsupervisor`, `opgpu`, DTrace, `sce-ustack`, `kldload` | Native FreeBSD processes; the refusal applies to Sony images only. |
| A developer starting an eboot by hand | `jexec sony <command>`; the jail exists from boot. |
| PS4 experiment host (`tests/experiments/host`) | Runs on the console, not in the VM. |

## 3. Jail parameters

`tools/build/jail.conf`, installed by `tools/build/mkimage.sh` as `/etc/jail.conf`; `rc.conf` has
`jail_enable="YES"` and `jail_list="sony"`, so `rc.d/jail` creates the jail at boot (no new process,
no new format: `jail(8)` and `rc.d/jail` are base FreeBSD). Defaults of a new jail are READ in
`kern_jail.c` (`JAIL_DEFAULT_ALLOW` = `set_hostname`, `reserved_ports`, `unprivileged_proc_debug`,
`suser`); every parameter that matters is written out even where it equals the default.

| Parameter | Value | Reason |
|---|---|---|
| `path` | `/jails/sony` | Step 1b: a distinct root vnode, so mounting devfs here cannot cover the host's `/dev`. File contents remain shared until op-gf6.20. |
| `mount` | `/ /jails/sony nullfs rw 0 0` | Base `jail(8)` mounts the root view before creating the jail and unmounts it after removal. Read-write for this step; nullfs does not mirror submounts of the source. |
| `persist` | on | The jail exists without a process; Sony images join it with `jexec`. |
| `host` | `new` | The jail's hostname, domain and hostid are its own copy: no write could ever reach prison0's (`sysctl_hostname` walks up to the first `PR_HOST` prison). |
| `allow.set_hostname` | false | **Default is true.** `kern.hostname`, `kern.domainname`, `kern.hostuuid`, `kern.hostid` are `CTLFLAG_PRISON`; with this flag their writes fail `EPERM`. |
| `securelevel` | 3 | The jail's own level (prison0 stays at −1). Level ≥ 2 refuses opening disks for writing (`g_dev_open`), ≥ 1 refuses `/dev/mem`/`/dev/kmem` writes and `/dev/io`, `I386_SET_IOPERM`, kld loading and clearing system file flags. It does not stop reads of memory or disks: step 1b hides those nodes in devfs. Nothing a test or a Sony library does needs a lower level. |
| `children.max` | 0 | No nested jails from a Sony process. (The authinfo test's jail case is made from prison0.) |
| `enforce_statfs` | 2 | Default: only the filesystem containing the jail root is visible through filesystem statistics; other mounts are hidden. |
| `vnet` | not set (`jls`: `inherit`) | With a vnet `prison_priv_check` grants most `PRIV_NET_*` (interfaces, routes, BPF); the jail must not have its own stack. Not written out: naming `vnet` at all (even `inherit`) next to `ip4`/`ip6` fails creation, "vnet jails cannot have IP address restrictions" (READ `kern_jail.c`: both set bits in `ch_flags`; MEASURED in the first gate run). `run.py` checks `vnet=inherit` on the running jail. |
| `ip4`, `ip6` | inherit | Network libraries (libSceNet, NpManager; `op-s98.17` reaches socket 97 once op-gf6.21 lands) need AF_INET; per-jail addresses come with the supervisor. Inheriting addresses grants no privilege. |
| `allow.socket_af` | false | Only `PF_LOCAL`, `PF_INET`, `PF_INET6`, `PF_ROUTE`, `PF_NETLINK` sockets. |
| `allow.raw_sockets` | false | `SOCK_RAW` (`PRIV_NETINET_RAW`) fails `EPERM`. |
| `allow.routing` | false | A routing-socket write (`PRIV_NET_ROUTE`) fails `EPERM`. |
| `allow.reserved_ports` | false | **Default is true.** `bind` below 1024 fails `EACCES`. |
| `sysvmsg`, `sysvsem`, `sysvshm` | disable | No SysV IPC number is live in the Orbis table; Sony has its own semaphores and event flags. When an audit makes one live, its record decides `new` (own namespace), never `inherit`. |
| `allow.mount`, `allow.chflags`, `allow.extattr` | false | No mounts (the supervisor mounts), no system flags, no system extended attributes. |
| `allow.mlock` | false | Not live yet (203, 324). **Follow-up:** libSceFont, libSceAvcap and libScePsm import `sceKernelMlock` (m1-privileged §1); when mlock goes live the record must set `allow.mlock = true` (bounded by `RLIMIT_MEMLOCK`), or the call fails `EPERM`. |
| `allow.settime`, `allow.adjtime` | false | Setting time is D4 of m1-privileged (open, not live). |
| `allow.read_msgbuf` | false | Sony processes do not read the kernel message buffer. |
| `allow.suser`, `allow.unprivileged_proc_debug` | default (true) | Root in the jail keeps jail-local privileges until op-gf6.25. |
| `mount.devfs`, `devfs_ruleset` | on, 100 | Step 1b: `jail(8)` mounts devfs on `/jails/sony/dev` with the ruleset already selected, before Sony can enter. The jail cannot mount or change the ruleset. |

### Step 1b: separate root and device allowlist (`op-gf6.27`)

READ: `nullfs_mount` gives the view its own root vnode; `null_lookup` wraps lower vnodes rather
than crossing their mountpoints. Thus the host devfs on `/dev` is not copied into the nullfs view.
`jail(8)` mounts the jail's devfs there, and on jail removal unmounts devfs before nullfs. No
`exec.start` boot script runs inside the jail; the existing persistent jail and `jexec` entry stay.
`mkimage.sh` creates `/jails/sony` in the staging tree and METALOG and installs
`config/devfs.orbis.rules` as `/etc/devfs.rules`. `devfs_load_rulesets="YES"` loads it after the
base `/etc/defaults/devfs.rules` during boot, before `rc.d/jail`.

| Rules | Reason |
|---|---|
| Copy the baseline from `devfsrules_jail` (base ruleset 4) | FreeBSD's standard jail baseline: hide all, then basic devices (`null`, `zero`, `crypto`, `random`, `urandom`), login/pty and fd devices, and the baseline's `fuse`/`zfs`. Basic I/O supports native helpers, shell redirection and Sony userspace; the baseline is kept intact. |
| Unhide `dmem[0-2]` | The three implemented Sony direct-memory banks, opened by libkernel and `tests/orbis/images/dmem.c`; existing tests exercise their ioctl/mmap interface. The driver still checks personality. This is the only addition to the ruleset 4 baseline. |

READ: `vfs.devfs.rule_depth` defaults to **1** (`devfs_devs.c`), and `devfs_rule_run` silently
skips deeper includes. A direct `add include $devfsrules_jail` in ruleset 100 would skip rule 4's
nested hide/basic/login includes and expose host devices. Ruleset 100 therefore copies rule 4's
five rules (includes of `hide_all`, `unhide_basic`, `unhide_login`, then `fuse` and `zfs`) and adds
dmem. This works at the stock include depth without changing a host sysctl.

No rule unhides `mem`, `kmem`, `io`, disks, partitions, GEOM aliases, host consoles or serial
ports. The runner's console/result descriptors are opened by the native session in prison0 and
inherited through `jexec`; Sony does not need to open `/dev/console` or `/dev/cuau1`. The only
other explicit device opens in the current Orbis image sources are the negative `jail_priv`
probes. Future devices require a measured consumer and an explicit rule with a reason.

## 4. Runner and VM tools

- `tests/orbis/run.py` runs every Sony image through `J = 'jexec -d "$PWD" sony'`. `jexec` execs the
  command, so `$!` and `pgrep` see the image's own pid; `-d` keeps the working directory; the
  environment passes through (`M2_ENTRY`).
- Native helpers that only drive Sony images (`exec_errno_native`, `dmem_driver`, the IPMI shells,
  the `sh -c` wrappers of `ulimit` cases) run in the jail with them; `parallel.sh` starts only its
  Sony half there. Native comparison processes
  (`*_native` images, `rlimit_native` as root, `authinfo_native`, `ipmi_native`, `dmem_native`,
  `boundaries_native`, `mmap_bits_native`, `mname_native`, `start_syscalls_native`,
  `sysctl_sony_native`) stay in prison0.
- A first check reads the running jail (`jls -n`) and requires the parameters that matter for
  privileges.
- Eboot runs in the VM (op-s98.17 part B, a driver outside the repository): prefix the eboot with
  `jexec sony`; the jail is there from boot.

### Existing checks that changed, with the reason

| Check | Change | Proof |
|---|---|---|
| `events` (`debug.sce_event_post`) | The test hook gets `CTLFLAG_PRISON` | READ `kern_sysctl.c:2388–2400`: without `CTLFLAG_PRISON`/`ANYBODY` a write needs `PRIV_SYSCTL_WRITE`, which `prison_priv_check` never grants. The hook acts only on the calling Sony process, so being jail-writable reaches nothing else. Test-only; op-bmr.30 removes it. |
| `sysctl_sony`, authinfo | The Sony images and the native target (`$$`) run in one jailed `sh` | The checks "native target is ESRCH" pass a native pid. A prison0 pid is invisible from the jail (`p_cansee` → `prison_check` → `ESRCH`), so the check would pass for the jail's reason, not the personality's. With a jailed native target it tests what it says. The authinfo jail case (`jail -c path=$R`) stays in prison0 (`children.max = 0`). |
| Unprivileged `RLIMIT_STACK` (as `nobody`) | `spin` and `rlimit_native` both run in the jail | READ `kern_prot.c` `cr_can_tamper_with_subjail`: an unprivileged prison0 process may not change a jailed one (`PRIV_DEBUG_DIFFJAIL`), which would turn the expected success of lowering into `EPERM`. Root's `rlimit_native` stays in prison0 (it has that privilege). |
| `badentry`, `bad/*` | Run through `jexec sony sh -c` | `jexec` reports a failed exec with exit 1; the checks expect `sh`'s 126 and its message. |
| `parallel.sh` | Only `parallel_orbis` starts in the jail (`PARALLEL_JAIL=sony`); the driver and `parallel_native` stay in prison0 | MEASURED in the second gate run: with the whole script jailed, `parallel_native`'s `kldload("")` got `EPERM` (the jail denies `PRIV_KLD_LOAD`) instead of FreeBSD's error for an empty name; the native half is a native comparison and belongs in prison0. |
| Noexec dynlib fixture (step 1b) | The native runner mounts tmpfs at `/jails/sony/tmp/nx`, copies the fixture there, and unmounts it before shutdown | nullfs does not mirror a mount on host `/tmp/nx`; the original fixture became invisible in the jail. Sony keeps `allow.mount = false`. |
| Parallel ABI snapshot (step 1b) | Sample `ps -o emul` only after both children report ready and are observed blocked in their own syscalls | FIFO opens can finish before `jexec` execs the Sony child; sampling immediately can report the native jexec ABI. No sleep added. |
| `dmem_driver` | Runs in the jail | It execs the Sony `dmem` image (MEASURED: refused in prison0); `dmem_native` stays in prison0. |

## 5. Tests

`tests/orbis/images/jail_priv.c` (Sony, run in the jail with a prison0 pid as argument) and its twin
`jail_priv_native.c` (native, root, prison0) print `priv <key> errno <n>`. `run.py` (`JAIL_PROBES`)
expects, per key: in the jail the denial once every call the result depends on is live in
`contracts/orbis/syscalls.toml`, `ENOSYS` before; natively success. So the probes for op-gf6.21's
calls switch from `ENOSYS` to checking the jail by themselves when that branch rebases onto this one.

| Key | Calls | Jail | Native | Why (READ) |
|---|---|---|---|---|
| `sysctl-hostname` | 202 | `EPERM` | 0 | `CTLFLAG_PRISON` → `PRIV_SYSCTL_WRITEJAIL` passes, `sysctl_hostname` refuses without `allow.set_hostname` |
| `sysctl-write` (`kern.maxfilesperproc`, written back) | 202 | `EPERM` | 0 | `PRIV_SYSCTL_WRITE`, never in a jail |
| `proc-visibility` (`kern.proc.pid.<prison0 pid>`) | 202 | `ESRCH` | 0 | `pget(PGET_CANSEE)` |
| `sysarch-ioperm` | 165 | `EPERM` | 0 | 165 adapter; `PRIV_IO` and securelevel too |
| `rtprio-realtime` (own thread) | 466 | `EPERM` | 0 | `PRIV_SCHED_RTPRIO` |
| `open-dev-io` (read-only) | 5 | `ENOENT` | 0 | Node hidden by the jail devfs, before `PRIV_IO` |
| `open-dev-mem`, `open-dev-kmem` (read-only) | 5 | `ENOENT` | 0 | Nodes hidden; jailed root otherwise has `PRIV_KMEM_READ` |
| `open-dev-disk` (`/dev/vtbd0`, read-only) | 5 | `ENOENT` | 0 | The QEMU virtio-blk root disk is hidden; securelevel alone allows reads |
| `open-dev-rootfs` (`/dev/gpt/rootfs`, read-only) | 5 | `ENOENT` | 0 | The root partition's GEOM label alias is also hidden |
| `cpuset-irq` (IRQ 4 to its own mask) | 488 | `EPERM` | 0 | `PRIV_SCHED_CPUSET_INTR` |
| `cpuset-base` (own set, `CPU_LEVEL_CPUSET`, to itself) | 488 | `EPERM` | 0 | natively the system default set 1 (`PRIV_SCHED_CPUSET`); in the jail its own root set, which `cpuset_modify` refuses. `CPU_LEVEL_ROOT` does not discriminate: natively it reaches set 0, read-only even for root (MEASURED `EPERM` in the first gate run) |
| `sched-init` (init's policy to itself) | 329 | `EPERM` | 0 | `PRIV_SCHED_SETPOLICY`, checked before the target |
| `nice-lower` | 96 | `EACCES` | 0 | `donice` maps a denied `PRIV_SCHED_SETPRIORITY` to `EACCES` (READ `kern_resource.c`) |
| `nice-other` (a prison0 pid) | 96 | `ESRCH` | 0 | `p_cansched` → `prison_check` |
| `route-delete` (`RTM_DELETE` 192.0.2.0/24) | 97, 4 | `EPERM` | `ESRCH` | `PRIV_NET_ROUTE`; natively the lookup after the check finds nothing |
| `raw-socket` | 97 | `EPERM` | 0 | `PRIV_NETINET_RAW` |
| `bind-80` (127.0.0.1) | 97, 104 | `EACCES` | 0 | `PRIV_NETINET_RESERVEDPORT` |

Live on `main` today: 5, 165, 202, 466 (and 4, 6); the cpuset, sched, setpriority and socket probes
answer `ENOSYS` until op-gf6.21. Probes change nothing that outlives the process: native writes put
back what they read; the jailed hostname probe writes another name, and `run.py` checks that neither
the host's nor the jail's hostname changed.

Other checks:

- A Sony image in prison0: `exec_errno_native prison0 ./syscalls` gets `EPERM` 32 times with its VM
  map, personality data and in-use count unchanged; the kernel line is logged; `./syscalls` from the
  prison0 shell gives 126 and "Operation not permitted".
- The jail runs with the parameters of section 3 (`jls -n`), including its distinct root and
  ruleset 100.
- Step 1b: the actual nullfs and separate devfs mounts exist, and host `/dev` stays mounted.
  In the jail, `test -e` finds none of the dangerous nodes or their paths through
  `/jails/sony/dev`; `test -c` finds basic I/O and all three dmem banks. Every disk reported by
  the host's `kern.disks` is absent in the jail. The native twin opens each explicit device
  probe successfully, proving absence is specific to the jail. No device is read or written.
- Every existing Sony check now runs in the jail (section 4).

Results of the gate: section 8.

## 6. `sce_priv.c` (165 `sysarch` adapter): kept

READ `prison_priv_check`: `PRIV_IO` is not in its list, so a jailed root gets `EPERM` for
`I386_SET_IOPERM` (and securelevel 3 refuses it too, `sys_machdep.c:473`). The privilege reason for
the adapter is gone. It stays because the operation list (only `AMD64_GET_FSBASE`/`SET_FSBASE`;
`EINVAL` for the rest) is the 165 `adapter` contract record, measured from orbdata; dropping it would
make GSBASE, TLSBASE, XFPUSTATE and PKRU live, a contract change outside this task. Behaviour is
identical either way for `I386_SET_IOPERM` (`EPERM`). Its header now points to this decision instead
of naming a MAC hook as the next candidate.

## 7. op-s98.11 (sysctl writes through 202): closed by the jail

202 still passes writes to `sys___sysctl`, but a Sony process can only be a jailed process
(section 2), and in a jail a write needs `CTLFLAG_ANYBODY` (writable by anyone anyway) or
`CTLFLAG_PRISON`. READ: the `CTLFLAG_PRISON` sysctls of the pinned tree act on the caller's own jail
(`kern.hostname`/`domainname`/`hostuuid`/`hostid` behind `allow.set_hostname`, `kern.securelevel`
only upwards, `security.bsd.suser_enabled` and `unprivileged_proc_debug` for the own jail) or are
credential lookups (`net.inet.{tcp,udp}.getcred`). orbis.ko adds one: the test hook
`debug.sce_event_post`, which acts on the caller only. Evidence: probes `sysctl-write` and
`sysctl-hostname` (`EPERM`, no hostname changed) and the prison0 refusal check.

## 8. Validation (MEASURED, 2026-10-21)

### Step 1 (`op-gf6.24`) gate

- Run 1 (`obj/check/20261021-105400`): `rc.d/jail` could not create the jail ("vnet jails cannot
  have IP address restrictions", `vnet` was written out next to `ip4`/`ip6`); every Sony exec was
  refused in prison0, which also showed the refusal working. Fixed by leaving `vnet` unset.
  The same run measured that natively `CPU_LEVEL_ROOT` gives `EPERM` (set 0), so the probe became
  `cpuset-base`.
- Run 2 (`obj/check/20261021-111452`): 165/176. Failures: `check_dmem` and `dmem_driver` still
  started `dmem` in prison0 (refused), `parallel_native` in the jail got `EPERM` from `kldload("")`
  (section 4), the jail's empty hostname failed a truthiness test, and `p0-*` status names did not
  match `rc_of`'s `[a-z-]` pattern. The probe check itself passed: in the jail `sysctl-hostname`,
  `sysctl-write`, `sysarch-ioperm`, `rtprio-realtime`, `open-dev-io`, `open-dev-mem` gave 1,
  `proc-visibility` gave 3, the rest 78 (not live); natively all 0 and `route-delete` 3.
- Run 3 (`obj/check/20261021-113559`): **`tools/check.sh all` PASS in 1133 s, `run.py` 176/176**,
  including the five op-gf6.24 checks and every earlier check, now with its Sony images in the jail.

### Step 1b (`op-gf6.27`)

- `tools/check.sh all` was invoked in the worktree twice; both attempts exited **3 before
  any gate step**. Initially it could not take the shared `obj/image.lock`; the final attempt
  reported `stale lock /Users/mikolajmikolajczyk/src/orbkit-dev/obj/image.lock` (owner 94872,
  last step 31908). The shared object directory is outside the session's writable sandbox and
  process inspection is restricted, so the reported owner state cannot be verified here.
  The lock was left untouched. Final gate log: `/tmp/openprospero-op-gf6.27-gate.log`.
  This is **not a gate PASS**; the full gate still needs an environment with access to the
  shared object tree and lock owner.
- Host runner regressions: **34/34 pass** (`python3 -B -m unittest discover -s tests/orbis
  -p test_run.py`), log `/tmp/openprospero-op-gf6.27-host-tests.log`. Both probe twins compile
  with the pinned LLVM 22.1.8 and the normal image build functions (`-Wall -Wextra -Werror`).
  Shell syntax passes for `mkimage.sh` and `parallel.sh`; ruleset 100's baseline was compared with the pinned
  FreeBSD ruleset 4 and is identical, followed only by the dmem rule. Every jail setting apart
  from root/devfs was also compared with the last built image and is unchanged.
- First disposable snapshot run: **173/178**. All device, dmem and jail privilege checks passed.
  Four failures were the noexec fixture mounted in the host view, and one was the parallel ABI
  snapshot taken before `jexec` completed. The runner now mounts and removes the noexec fixture
  in the jail view; `parallel.sh` samples ABI only after readiness and syscall blocking (section 4).
- Corrected disposable snapshot run: **180/180 Orbis checks pass**, including every existing
  check, the new mount/device checks and fixture setup/cleanup. Sony read-only opens of `mem`,
  `kmem`, `io`, `vtbd0` and `gpt/rootfs` give **ENOENT (2)**; the native twin opens all five
  successfully. All three dmem banks, native personality isolation, noexec enforcement,
  prison0 exec refusal, module unload/reload and shutdown pass.
  Logs: `/tmp/openprospero-op-gf6.27-snapshot/run.log`, `checks.txt`, `results.log`, `console.log`.
  This used a private copy of the last built image/kernel and test payloads, with the new jail
  configuration, rules, probe twins and `parallel.sh` installed into the disposable guest.
  `run.py --no-build --no-image` ran all its normal checks through a temporary setup adapter
  (serial pacing reduced to 1 ms; result framing unchanged). It validates runtime behavior,
  **not** a fresh `mkimage.sh` build or the full gate.

## 9. Known limits after step 1b and follow-ups

- **File contents are still shared and writable.** Step 1b's nullfs root shares host files.
  Root in a jail keeps the VFS privileges (`PRIV_VFS_READ`/`WRITE`/`ADMIN`, READ
  `prison_priv_check`), so this is not the final filesystem sandbox. op-gf6.20 provides the
  supervisor's full tree with `/system` read-only; op-gf6.25 provides a title uid. The direct
  `/dev/mem`, `/dev/kmem`, `/dev/io` and raw-disk exposure is addressed separately by step 1b's
  filtered devfs; it is not accepted until op-gf6.20.
- **Withheld records (m1-privileged D1/D2) may shrink.** READ `prison_priv_check`: inside the jail
  `mount`/`unmount`/`nmount` (`allow.mount`), `reboot` (`PRIV_REBOOT`), `swapon` (`PRIV_SWAPON`),
  `kenv` set (`PRIV_KENV_SET`) and `kldload`/`kldunload` (`PRIV_KLD_*`) are denied by the jail itself;
  `kldstat`/`kldfind`/`kldnext`/`kldfirstmod`/`kldsym` need no privilege, `chroot` and `ktrace` are
  allowed, `setlogin` is allowed (`PRIV_PROC_SETLOGIN`) and `ptrace` works within the jail. So the
  list could shrink to kld*, chroot and ktrace (plus a decision on setlogin and ptrace). Not changed
  here: the contract stays as it is; follow-up for whoever revisits D1.
- `allow.mlock` when mlock goes live; `allow.settime` with D4; SysV namespaces when a SysV number goes
  live (section 3).
- Eboot driver for op-s98.17 part B lives outside the repository and must prefix `jexec sony`.
- **SIGIO owner across the jail boundary (known gap, P4 bead `op-gf6.29`; owner decision
  2026-10-21: jail isolation against escapes is not a goal now).** READ at FreeBSD
  03d26200a599: `jail_attach()` keeps the caller's session and process group, so a process
  started with `jexec sony` shares the launcher's prison0 session. `kern_descrip.c::fsetown()`
  only requires the target pid or pgid to be in the caller's session; it never calls
  `prison_check()`. `kern_sig.c::pgsigio()` then delivers when `CANSIGIO` holds, which compares
  uids only (root always passes). A jailed process can therefore name a prison0 process or group
  in its session as the SIGIO/SIGURG owner of a descriptor through `fcntl(F_SETOWN)`, the
  `FIOSETOWN`/`SIOCSPGRP`/`TIOCSPGRP` ioctls, and `kern_accept4(ACCEPT4_INHERIT)`, which copies
  the listener's owner with `fsetown()` and ignores its error. This is native FreeBSD behaviour
  for any jailed process, not specific to the personality. Upstream-ready fix: in `fsetown()`
  require `prison_check(curthread->td_ucred, target->p_ucred) == 0` for the target process (and
  for the group's session leader or each member, as policy decides), or add a `prison_check()`
  to `CANSIGIO`/`pgsigio()` at delivery. OpenProspero adds no per-path owner adapter: record 92
  (`fcntl`) stays plain `freebsd` and ioctl owner commands go to `sys_ioctl()` unchanged.
