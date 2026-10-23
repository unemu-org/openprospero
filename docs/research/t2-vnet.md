# T2 — Sony jail VNET (op-mol.34)

2026-10-22; owner decision: `sony` owns its network stack. Implementation on
`t2/vnet`. **MEASURED** below identifies an existing capture, **READ** identifies
source/reference inspection, **INFERRED** identifies conclusions from that
evidence, and **DECISION** identifies our configuration policy. No console was
contacted. No Sony bytes or disassembly are included. No kernel implementation,
FreeBSD checkout, pin, patch or ADR was changed. The supervisor applied the
[chapter 07 Sony VNET amendment](../architecture/07-files-devices.md) dated
2026-10-23; this review worker leaves architecture chapters unchanged.

## Evidence and loopback decision

**[E1, MEASURED, existing OpenProspero capture]**
[r39 E6](t2-diag-r39.md) records ioctl `0x8080691a` returning `EPERM`, then
NetCtl cleanup, PsnCore initialization failure and the later NP assertion.
This is a VM observation, not a retail measurement of duplicate-address behavior.

**[E2, READ, r39's firmware references]** r39 E6 identifies
`libSceNet@11.00+0x128a0` (`sceNetConfigSetIfaddr6`), its ioctl at `+0x12a30`
and negative-return conversion at `+0x12a3a`. ShellCore's initializer
`+0x2dc140` requests interface 0, `::1`, prefix 128 at `+0x2dc210`; a
negative result takes cleanup `+0x2dc367` and `+0x2da896`. These established
reference-derived findings were reviewed, without new disassembly. The documented
branch requires success; it does not establish any special tolerance for
`EEXIST`. Do not rely on such tolerance. The orbdata lock remains
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`; r39's references provide the
caller control flow, not a new measured duplicate-address ABI contract.

**[E3, READ, FreeBSD]** At pinned stable/15 commit `03d26200a599`,
`sys/netinet6/in6.c:in6_control` converts `OSIOCAIFADDR_IN6` into the current
request, finds the existing interface address, checks `PRIV_NET_ADDIFADDR`,
and calls `in6_addifaddr`. That calls `in6_update_ifa`, which updates the
existing address when present and allocates one only when absent. Reapplying
the same valid `::1/128` is an update, not an `EEXIST` path. This is the
native implementation, reached through syscall 54 by both personalities;
`sce_dmem.c:sys_orbis_ioctl` delegates ordinary ioctls to `sys_ioctl`.
The already present `tools/build/patches/in6-oaliasreq.patch` makes the
128-byte legacy conversion use a local copy. This task does not alter it.
Userspace canaries detect userspace overwrites; they cannot prove absence of
a kernel-stack overwrite. The existing patch supplies that protection.

**[E4, DECISION]** Bring `lo0` up with `127.0.0.1/8` and `::1/128` using
jailed `exec.start` commands, including `inet6 -ifdisabled`. This follows
the usual FreeBSD loopback configuration and preserves loopback use before
ShellCore starts. ShellCore's add request can then perform a real successful
update, without synthetic ioctl success or requiring an EEXIST fallback.
The guest fixture tests this precise preconfigured-address case twice per
ioctl, for both native and Orbis callers, before and after jail recreation.
No claim is made that this alone resolves all r39 failures. Sony interface
number-to-name mapping and syscall 125 remain separate work.

## Configuration, privileges and lifecycle

**[E5, READ]** `kernel/conf/OPENPROSPERO` includes `GENERIC` and does not
remove `VIMAGE`; pinned `sys/amd64/conf/GENERIC` enables `options VIMAGE`.
No kernel configuration or code change is required.

`tools/build/jail.conf` now requests `vnet;`. Explicit `ip4=inherit` and
`ip6=inherit` are removed: `kern_jail.c` rejects specifying VNET together
with explicit IP restriction parameters, even the old inherit settings
([step 1 findings](m3-sony-jail.md), section 3). No `ip*.addr`,
`interface`, `vnet.interface`, epair or bridge is supplied. Initially the
jail sees only its own `lo0`. It has no path to the host's loopback or to
an external network.

The jail still uses securelevel 3, children.max 0, the existing allow list,
the separate nullfs root, and devfs ruleset 100. Network configuration uses
sockets, not device nodes; no devfs additions or securelevel reduction are
needed. The console/deci setup and prestop hooks keep their phases; the lifecycle
wrapper calls terminal release after mount cleanup.

**[E6, READ]** VNET changes the meaning of some old restrictions:

| Parameter / probe | Consequence in the new jail |
|---|---|
| `allow.raw_sockets=false` | VNET's early `prison_priv_check` grants `PRIV_NETINET_RAW`; creation succeeds within the jail's stack. |
| `allow.routing=false` | VNET grants `PRIV_NET_ROUTE`; deleting the fixture's nonexistent `192.0.2.0/24` reaches lookup and returns `ESRCH`. |
| `allow.socket_af=false` | `prison_check_af` returns early for a VNET owner; the old family restriction does not apply. |
| `allow.reserved_ports=false` | Still checked for `PRIV_NETINET_RESERVEDPORT`; bind to 127.0.0.1:80 remains `EACCES`. |
| Interface/address controls | Granted to VNET root within its own stack, including `PRIV_NET_ADDIFADDR` and `PRIV_NET_SETIFFLAGS`. |
| Other allow parameters, devices, process visibility | Their existing restrictions still apply; existing jail/devfs tests remain selected by the gate. |

Keeping the legacy allow values false does not assert that they restrict
VNET root. Tests now expect raw-socket success and route lookup `ESRCH`;
reserved-port denial is retained. Broader VNET administration is an accepted
consequence of the owner decision, confined to the new stack. A title uid
remains separate work (`op-gf6.25`).

**[E7, READ + INFERRED]** `rc.d/jail` creates the prison and its VNET.
`if_loop.c:vnet_loif_init` creates that VNET's `lo0`; `exec.created`
sets up the existing terminals, then `exec.start` configures the jailed
loopback. Both start commands run inside the jail. There is no host
interface mutation or userspace networking service.

**[E8, MEASURED, supervisor VM capture]**
`obj/check/20261022-233049/orbis.log:225` shows both personalities passing
all IPv6 ioctl and UDP checks. After `Stopping jails: sony.`, the first
restart reports `mount_nullfs: /jails/sony: Resource deadlock avoided`.
The console lifecycle test then reports `console-unmount-rc=1`; subsequent
T1 titles and unload checks fail because sony cannot start. The capture
establishes a surviving root mount, but does not expose the suppressed
stop-hook/unmount error or establish which reference was last.

**[E9, READ, pinned stable/15; root-cause inference]**
`sys/kern/kern_jail.c:prison_deref` removes a prison from `allprison`, drops
the list lock, then calls `vnet_destroy`, and only **after that** releases
`pr_root`. Thus even `jls -d` absence is not a root-vnode release barrier.
`sys/net/vnet.c:vnet_destroy` runs protocol/interface uninitializers, including
callout drains, before returning. TCP credentials can also delay final prison
release; `net.inet.tcp.msl` and `msl_local` are per-VNET, so reading prison0's
MSL does not measure the removed jail's deadline.

`usr.sbin/jail/jail.c:stopcommands` runs `exec.poststop` before managed devfs
and root unmounts. Waiting for every prison reference at that point also
leaves devfs mounted while waiting for device credentials to drain.
`command.c` attempts each ordinary managed unmount only once. Finally,
`libexec/rc/rc.d/jail:jail_stop` discards its captured errors if a subsequent
non-dying `jls` cannot find the jail. That explains why a successful-looking
service stop is insufficient evidence of teardown. The source establishes
the ordering defects; the capture alone cannot distinguish a poststop timeout
from a busy one-shot unmount.

**[E10, READ + DECISION, creation rollback and cleanup deadlines]** At pinned
stable/15 `03d26200a599`, `usr.sbin/jail/jail.c:95-113` (`startcommands`)
contains neither `exec.poststop` nor `exec.release`.
`usr.sbin/jail/command.c:next_command:116-172` walks that array backward on
creation failure and explicitly skips `exec.prepare`, `exec.prestart`,
`exec.created` and `exec.start`. `run_command:314-330` removes the jail at
`IP__OP`; managed mount entries earlier in the array would then receive
one-shot unmounts. No rollback command calls our hook. Adding `exec.poststop`
alone therefore cannot clean mounts owned by `exec.prepare`. Normal
`stopcommands` and explicit `-C` cleanup use different arrays; neither is the
creation rollback path.

The existing `/etc/orbis-jail` script now wraps the **whole** named-jail
operation, selected by `jail_program` in rc.conf. It prepares the mounts,
invokes jail(8), and calls its existing release worker after a failed creation
has completed rollback, or after removal. Preparation failures also run the
release worker. It retains the original failing status after successful
cleanup and refuses to unmount a still-live jail after a failed removal.
`jail.conf` no longer uses mount prepare/release hooks. Direct Sony lifecycle
commands must also use `/etc/orbis-jail -c sony` / `-r sony`; raw jail(8)
invocations bypass this lifecycle. Ordinary rc.d start/stop uses the wrapper.

A fixed `/var/run/orbis-jail.lock` inode is locked with base `lockf -t 0 9`
(FD mode, pinned `usr.bin/lockf/lockf.c:fdlock_implied`, `acquire_lock`). The
parent shell retains fd 9 through preparation, jail(8), rollback and cleanup;
contention fails immediately before mount changes. There is no unlink race.
`orbis-jail release` retries devfs first, then the root, verifies absence in
`mount -p`, and rejects unexpected submounts/filesystem types. It uses ordinary
umount, never forced unmounts. It still waits for the root vnode after prison
delisting, rather than treating `jls` absence as a release barrier.

The **elapsed** release deadline is supplied by `timeout -k 2 90`, around the
entire worker including mount snapshots, devfs refresh and each umount. At
90 seconds it signals TERM, then KILL after two more seconds if needed. The
parent waits for timeout to finish terminating and reaping before releasing
the lock or returning. Pinned `bin/timeout/timeout.c:main`, `send_sig` and its
`waitid` loop use `PROC_REAP_ACQUIRE` / `PROC_REAP_KILL` and reap descendants
when `-f` is absent. This replaces the iteration counter and the incorrect
claim that `exec.timeout=120` was a hard execution bound: pinned
`command.c:next_proc:240-265` calls `clear_procs` on expiry, and
`finish_command:199-207` reports failure without killing the hook.
As with any userspace timeout, an uninterruptible kernel operation may delay
reaping; the lock stays held until reaping completes, preventing overlap.
Busy/expired cleanup returns failure and mount/error diagnostics.

Preparation has its own 15-second timeout (plus two-second kill grace), with
bounded cleanup on failure. After successful mount cleanup, the wrapper runs
console release with a 15-second timeout and two-second kill grace; prestop
still removes terminal aliases and leaves drains alive through client shutdown.
Creation's outer timeout retains **`-f`** because successful console drains
outlive jail(8), and allows 240 seconds including failure cleanup. Release
workers deliberately omit `-f` because their descendants must be reaped.

`mkimage.sh` installs jail.conf and both lifecycle scripts into `/etc`, makes
`/etc/orbis-jail` executable, configures it as rc.d's jail program, enables
`rc.d/jail` at boot, and installs the existing devfs rules. Rebuild the image
to use this configuration. `syscore_guest.sh` records both interface views
before Sony startup and refuses S24 with inherited networking.

## Tests and validation

`tests/orbis/images/vnet.c` and its native twin use our own freestanding
code. The guest group `vnet` runs them **inside sony**, with bounded
timeouts. They issue both `OSIOCAIFADDR_IN6` (128 bytes, `0x8080691a`) and
`SIOCAIFADDR_IN6` (136 bytes, `0x8088691b`), reapply `::1/128`, require
success, check unchanged input/canaries, require `EBADF` on invalid fds,
and separately add/query/delete temporary `2001:db8::34/128` and
`2001:db8::35/128` addresses through the two add layouts. Each temporary
address must be absent before addition, present after addition and absent
after deletion, using `SIOCGIFADDR_IN6` / `SIOCDIFADDR_IN6`. The images
also transfer a real UDP byte through `::1` with bounded poll/receive.

`vnet_guest.sh` checks `security.jail.vnet=1`, requires interface enumeration
to return exactly `lo0`, and checks UP, IPv4 and IPv6 addresses. It repeats
the probes and interface checks after stop/start, requires the dying jail
to disappear, and compares complete host `ifconfig -a` and IPv4/IPv6 `netstat -rn`
snapshots across the test. A host-only TCP listener on `127.0.0.1:49334`
is reachable by prison0 controls before/after each negative jailed probe;
the jailed connection must fail with status 1, not a timeout or missing tool.
The lifecycle uses the bounded `/etc/orbis-jail` wrapper directly so rc.d
cannot hide a failure, and requires no mounts at or below `/jails/sony` before
recreation.
Any failed command, timeout, missing address, extra interface or
changed host snapshot fails the group. The script is installed by build.py;
run.py requires a separate begin/output/status/end block for each personality
before and after recreation. Every block must contain all fixture anchors and
its own successful status; successful script status and the final isolation
marker are also required. A silent successful invocation cannot borrow anchors
from another run. Jail recreation runs after temporary fixture
submounts and clients have been cleaned up.

The network assumptions audit covered run.py, shell drivers, native helpers
and guest images. `net_init.c` uses jailed IPv4 UDP loopback for named
socket/epoll readiness. `freebsd_sockets.c` keeps both TCP endpoints within
one jailed Orbis process and also tests local socketpairs. Neither connects
to a prison0 network peer; configuring 127.0.0.1 preserves their transport.
The jail privilege fixture's two changed expectations are described above.
The runner uses serial result transport, not host-to-jail localhost TCP.

Original worker host validation (before the lifecycle review):

- Contracts check: **PASS**, 365 syscalls and 28 structs, pinned inputs.
- `test_vnet.py`: **PASS**, five tests, including real freestanding links
  for both images and compile-time agreement with pinned FreeBSD headers.
  Command doubles test failure handling, lifecycle ordering, jailed probe
  placement, missing addresses/interfaces, changed host snapshots, failed
  probes and the result oracle. They do not measure FreeBSD VNET behavior.
- `python3 -m unittest discover -s tests/orbis`: **PASS**, 455 tests,
  four skips. This includes the existing network-init/socket/epoll host
  checks; it does not execute guest network traffic.
- `python3 -m unittest discover -s tools/contracts`: **PASS**, 98 tests.
  Existing helper ResourceWarnings were emitted by both host suites.
- Shell syntax checks for the guest scripts and existing image/console
  scripts, and `git diff --check`: **PASS**. No FreeBSD VM or S24 run was
  made by this worker.

Review-fix worker validation (2026-10-22):

- `python3 -m unittest discover -s tests/orbis`: **PASS**, 482 tests,
  four skips, including both freestanding VNET image links and pinned-header
  checks for the add, query and delete request sizes and ioctl values.
- `test_jail_mounts.py`: **PASS**, six tests. Command doubles reproduce a
  delisted jail with a busy root vnode, delayed devfs release, bounded permanent
  busy failures, failed devfs setup, stale mounts and unexpected submounts.
  They require zero mounts after release and successful subsequent preparation.
- The guest harness doubles reject changed IPv4 or IPv6 host routes, surviving
  root/devfs/fixture mounts, successful jailed host-listener connections,
  missing probe tools and probe timeouts. The result oracle requires the
  zero-mounts marker as well as all ioctl anchors and the isolation marker.
- `python3 -m unittest discover -s tools/contracts`: **PASS**, 108 tests.
  `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls and
  34 structs, pinned inputs. Existing helper ResourceWarnings remain.
- Shell syntax for both lifecycle hooks, mkimage and every `*_guest.sh`, and
  `git diff --check`: **PASS**. Changes remain uncommitted. Beads access is
  blocked by sandbox permissions opening the shared database's `LOCK` file.
- **Not measured:** a VM rerun of this fix or S24. The new guest assertions
  must pass in a rebuilt image before this fixes the supervisor's failed gate.

Second review worker validation (2026-10-23):

- `python3 -m unittest discover -s tests/orbis -p 'test_*.py'`: **PASS**,
  488 tests, four skips. This includes 11 mount/rollback tests and six VNET
  tests, real freestanding image links and checks against pinned IPv6 headers.
- Host command doubles inject failure after preparation (jail creation),
  during console setup, and at each loopback start command. They require
  complete mount cleanup, the original failure status, and a successful
  subsequent creation/removal. A pinned-source test verifies the rollback
  array and skipped hooks that require the outer wrapper.
- Slow and TERM-ignoring unmount doubles exercise elapsed deadlines,
  termination, waiting for the timeout supervisor, rejection of concurrent
  lifecycle calls, and absence of late mount changes after recreation.
  These are host script tests; FreeBSD's descendant-reaping implementation
  was read in the pinned source, not executed on this host.
- Each of the four probe executions has its own silent-success negative
  control; three complete runs cannot mask it. The successful guest-script
  transcript must also pass the real result oracle.
- `python3 -m unittest discover -s tools/contracts`: **PASS**, 108 tests.
  `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls and
  34 structs, pinned inputs. Existing helper ResourceWarnings remain.
- `/bin/sh -n` on both lifecycle scripts, mkimage and every `*_guest.sh`
  (seven scripts), and `git diff --check`: **PASS**.
- The supervisor reports the preceding full gate passed **247/247** at
  `95b00a8`. This second review patch has **not** been run in a VM. No console
  was contacted. Changes are uncommitted; issue updates remain with the
  supervisor because the worker must not run bd.

Supervisor development validation, from the integrated checkout with the
shared build tree available:

```sh
tools/check.sh orbis --only vnet --only net_init --only freebsd --only jail --only console
```

This rebuilds the image and exercises real VNET creation, both syscall
personalities, both IPv6 layouts, existing IPv4 socket/epoll tests, remaining
jail restrictions, terminal hooks and teardown. A successful partial gate
returns 5. Run the required full `tools/check.sh all` before merge.

## S24 re-run (r40, 2026-10-23)

Run `r40-vnet` (supervisor), image from `tmp/integ7` d8d2a6e: main dedcfaa
plus this branch, `t2/evf-named` and `t2/mbus`, started with
`--pre /SceSysAvControl.elf:3`, wait 60. The full analysis is
[t2-diag-r40.md](t2-diag-r40.md); the network part, in short:

- **MEASURED:** the setup snapshot records `vnet=new` and distinct host and
  Sony loopbacks, each with 127.0.0.1 and ::1/128; only lo0 exists in the
  Sony VNET.
- **MEASURED:** r39's three ShellCore ioctl EPERMs, including the mandatory
  IPv6 configuration request, are absent. The terminal log records `Net` in
  169 ms instead of r39's `Failed to initialize Net (0x80411307)`, and NetCtl
  creates its IPMI server (`SceNetCtl`, IPMI servers 27 to 28).
- **MEASURED:** network failures that remain, none on the abort path:
  netcontrol ENOSYS, `socketex` EPROTONOSUPPORT, one delete-address ioctl
  EADDRNOTAVAIL (accepted by libSceNet as a non-error), syscall 125 ENOSYS
  and one `bind` EACCES.
- **Next failure (MEASURED + READ, inference high confidence):** ShellCore
  still aborts on the r39 Push2 assertion, now because the RegMgr NP
  environment lookup returns ENOENT (op-mol.26), not because of the network.

The original ShellCore path therefore gets past the IPv6 loopback
configuration that this change targets.

## Follow-ups

External connectivity needs an explicit epair/bridge or other confined
interface design, addressing, routing, filtering and teardown tests. There
is no external interface in this change. Any future prison0/jail TCP fixture
must put both endpoints in sony or use that explicit link; host localhost
and jail localhost are different stacks. Sony interface enumeration and
numbering (125), other unsupported network operations, and the r39 service
failures remain independent. Supervisor owns issue updates because this
worker cannot run bd.

## Chapter 07 amendment

The supervisor applied the **2026-10-23 Sony VNET amendment** in
[chapter 07](../architecture/07-files-devices.md). That amendment is the
architecture record; the former proposed amendment here is superseded.
The review fixes change its mount lifecycle description. This worker does
not edit architecture. The supervisor should replace the mount-lifecycle
sentences with:

> The lifecycle wrapper (`tools/build/orbis-jail.sh`, installed as
> `/etc/orbis-jail` and selected by rc.conf's `jail_program`) owns the mounts.
> Before creation it mounts the nullfs root and devfs with ruleset 100.
> After removal or failed creation rollback it unmounts devfs and then the
> root, with a 90-second elapsed deadline, a two-second kill grace, and
> descendant reaping under a lifecycle lock.

Keep the following sentence about the prison leaving `jls` before
`vnet_destroy()` drops its root vnode. Replace the terminal-wait sentence with:

> The wrapper then waits for the terminal pairs after the unmounts.

In the opening paragraph, replace “mounted by the jail's hooks since
op-mol.34” with “mounted by the lifecycle wrapper since op-mol.34”.
