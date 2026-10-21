# M3: Sony processes only in a jail, step 1 (`op-gf6.24`)

State: implemented on branch `m3/sony-jail`. Labels: **MEASURED** (seen in a run), **READ** (read in
source), **ASSUMED**. Sources: FreeBSD `03d26200a599` (stable/15 pin, read only), OpenProspero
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

1. **This task.** The kernel refuses to exec a Sony image in prison0. The test runner and the VM
   image start Sony images in the jail `sony`, created by `jail(8)` from `/etc/jail.conf`, with
   `path = "/"`.
2. `op-gf6.20`: the jail gets its own tree (nullfs, `/system` read-only) and its own devfs with a
   ruleset; `opsupervisor` creates it.
3. `op-gf6.25`: Sony processes run as a title uid instead of root, after a console measurement.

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
| `path` | `/` | Step 1: the host's tree; op-gf6.20 gives the jail its own root. |
| `persist` | on | The jail exists without a process; Sony images join it with `jexec`. |
| `host` | `new` | The jail's hostname, domain and hostid are its own copy: no write could ever reach prison0's (`sysctl_hostname` walks up to the first `PR_HOST` prison). |
| `allow.set_hostname` | false | **Default is true.** `kern.hostname`, `kern.domainname`, `kern.hostuuid`, `kern.hostid` are `CTLFLAG_PRISON`; with this flag their writes fail `EPERM`. |
| `securelevel` | 3 | The jail's own level (prison0 stays at −1). With `path = "/"` the jail sees the host's `/dev`: level ≥ 2 refuses opening disks for writing (`g_dev_open`), ≥ 1 refuses `/dev/mem`/`/dev/kmem` writes and `/dev/io`, `I386_SET_IOPERM`, kld loading and clearing system file flags. Nothing a test or a Sony library does needs a lower level. |
| `children.max` | 0 | No nested jails from a Sony process. (The authinfo test's jail case is made from prison0.) |
| `enforce_statfs` | 2 | Default: mount points only below the jail root (all of them while `path = "/"`). |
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
| `mount.devfs`, `devfs_ruleset` | not set | With `path = "/"` the jail uses the host's `/dev`; a jail devfs with a ruleset is op-gf6.20. |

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
| `open-dev-io` | 5 | `EPERM` | 0 | `PRIV_IO` (`iodev.c`) |
| `open-dev-mem` (read-write) | 5 | `EPERM` | 0 | `PRIV_KMEM_WRITE` (`memdev.c`) |
| `cpuset-irq` (IRQ 4 to its own mask) | 488 | `EPERM` | 0 | `PRIV_SCHED_CPUSET_INTR` |
| `cpuset-base` (own set, `CPU_LEVEL_CPUSET`, to itself) | 488 | `EPERM` | 0 | natively the system default set 1 (`PRIV_SCHED_CPUSET`); in the jail its own root set, which `cpuset_modify` refuses. `CPU_LEVEL_ROOT` does not discriminate: natively it reaches set 0, read-only even for root (MEASURED `EPERM` in the first gate run) |
| `sched-init` (init's policy to itself) | 329 | `EPERM` | 0 | `PRIV_SCHED_SETPOLICY`, checked before the target |
| `nice-lower` | 96 | `EPERM` | 0 | `PRIV_SCHED_SETPRIORITY` |
| `nice-other` (a prison0 pid) | 96 | `ESRCH` | 0 | `p_cansee` |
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
- The jail runs with the parameters of section 3 (`jls -n`).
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

## 8. Gate (MEASURED, 2026-10-21)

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

## 9. Known limits of step 1 and follow-ups

- **The host's file tree and device nodes are visible** (`path = "/"`). Root in a jail keeps the VFS
  privileges (`PRIV_VFS_READ`/`WRITE`/`ADMIN`, READ `prison_priv_check`), so a Sony process can still
  read and write any host file. `PRIV_KMEM_READ` is granted in jails, so it can read `/dev/mem` and
  `/dev/kmem`, and raw disks open for reading (securelevel 3 refuses only writes). Step 1 limits
  kernel privileges, not the file tree: op-gf6.20 (own root, `/system` read-only, devfs ruleset that
  hides `mem`, `kmem`, `io` and disks) and op-gf6.25 (title uid) close these.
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
