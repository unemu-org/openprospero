# 07 — Files and devices

## Goal

A Sony process sees the console file tree (`/system`, `/system_ex`, `/app0`, `/data`, `/dev`, …) built from the dump modules and data directories, and Sony devices as character devfs devices. There is no path translation layer in the kernel: the tree is built from FreeBSD mechanisms. One recorded exception does not translate paths but swaps an image: the loader maps our own libSceNpTrophy for title processes while every path still shows Sony's file (ADR-017).

## Decisions

- **File tree = jail + nullfs.** The supervisor creates the root directory of the jail and mounts through nullfs the directories from the dump (read-only) and the data directories (write). Zero kernel code. *(Superseded for the Sony boot by ADR-015: the original mini-syscore mounts retail-named partition images; see the 2026-10-25 amendment.)* The alternative `kern_alternate_path` (like `/compat/linux`) is rejected, if nullfs is enough (S18 (`op-5ry.22`)).
- **Title sandbox = this jail, without the random word (owner decision 2026-10-20; amended 2026-10-24 for firmware-launched applications, see Amendments).** The isolation and the title's own file view (`/app0`, `/savedata0`, `/download0`, `/temp0`) come from the jail with nullfs. The PS4 mechanism with the random library path `/<word>/common/lib` (602) is not reproduced: it serves only to obscure the location of libraries. Sony processes see 585 `is_in_sandbox` = 0, so libkernel loads modules from `/system/common/lib` (chapter 04). If a library changes anything beyond the path after 585, we handle it explicitly. Review of 29 modules (`docs/research/m3-sandbox-consumers.md`): nothing needs randomness; 585 = 0 is safe. Modules that build paths from the empty word 602 expect in the jail `/common` (certificates, fonts, dictionaries, auxiliary SELF files), a writable `/common_temp`, `/priv/home`, `/sqlite` and `/system_data` views; the DiscMap socket and paths returned by services must be consistent with this. ContentSearch, with an empty word, switches to the local recovery mode — decision at the services (chapter 08).
- **Step 1 of the sandbox (op-gf6.24, owner decision 2026-10-21, `docs/research/m3-sony-jail.md`).**
  Every Sony process already runs in a jail: `imgact_sce` refuses to exec a Sony image in prison0
  (`EPERM`), and the VM image creates the jail `sony` at boot from `/etc/jail.conf`
  (`tools/build/jail.conf`, `rc.d/jail`); Sony images start with `jexec sony`. The jail is what
  limits the privileges of the root they run as (no hostname, reserved ports, mounts, mlock, time,
  nested jails or SysV IPC; securelevel 3; only its own processes visible). Since op-mol.34 it
  owns a private VNET, so routing and raw sockets act only on its own stack (amendment
  2026-10-23). **Step 1b (op-gf6.27)** gives it a distinct root: a read-write nullfs view of `/` at
  `/jails/sony`, with a devfs that uses ruleset 100 (mounted by the lifecycle wrapper since op-mol.34). `mkimage.sh` installs
  `config/devfs.orbis.rules` as `/etc/devfs.rules` and loads the rules at boot. The rules copy
  FreeBSD's `devfsrules_jail` (4) baseline, then add only `dmem[0-2]` for Sony direct memory and
  its existing ioctl/mmap tests. The baseline is flattened because the default devfs include depth of 1 would
  silently skip the nested hide rule if ruleset 100 included ruleset 4 directly. Memory (`mem`,
  `kmem`), I/O ports (`io`), raw disks, partitions and GEOM aliases stay hidden; the host's `/dev` is a separate mount. Read-only open probes require `ENOENT` in
  Sony and successful opens natively, because securelevel 3 alone does not protect memory/disk
  reads. Tests also check every VM disk and the absence of another route through `/jails/sony/dev`.
  Host file contents remain shared and writable. Next steps (partly superseded by ADR-015, where firmware partitions are always read-only): op-gf6.20 (the supervisor's full
  tree with `/system` read-only and the `/common`, `/common_temp`, `/priv/home`, `/sqlite`,
  `/system_data` views above, retaining filtered devfs) and op-gf6.25 (a title uid instead of root).
  Known gap, not a goal now (owner decision 2026-10-21): `jexec` keeps the launcher's session, so
  a jailed process can name a prison0 process in that session as SIGIO owner (`fsetown` checks
  only the session, `pgsigio` has no prison check; fcntl, ioctl and accept inheritance). Tracked
  as P4 bead op-gf6.29; details in `docs/research/m3-sony-jail.md` section 9.
- **Headless AV devices (op-mol.32, 2026-10-22, `docs/research/t2-av-devices.md`).** Ruleset 100
  also exposes the Sony-only nodes `hdmi`, `av_control`, `mbus_av` and `scanin` (0600 root:wheel).
  Headless means an unplugged retail console, as measured on 11.00: HDMI state 0, the measured
  topology and DisplayPort answers, and EDID failing with `0x80370009`. `mbus_av` gives one ASSUMED
  disconnected snapshot, then an empty, interruptible queue with consistent poll/kqueue readiness.
  Direct-range protect #15 on dmem records an ASSUMED device-read grant on owned memory; scanin
  validates the registration and holds the allocation, object and domain until unregister, close,
  owner exit or exec. scanin is inert: the observed zero initializer request is accepted, idle stops
  succeed, capture start gives `ENODEV`, no frames or completion events exist, and unknown commands
  give `ENOTTY` with a diagnostic. T5 must supply real permissions, a producer and quiescence before
  capture can succeed. S24: SceSysAvControl runs and publishes `SceAvSettingIpc` (r35–r39).
  **Amendment 2026-10-25 (op-mol.65, `docs/research/t2-av-control.md`):** `av_control` implements
  the 29 requests of SysAvControl's boot mode queue as a virtual display controller: per-open
  staged and active state (lock/unlock commit), a progressive 1920x1080 timing, nonzero clock
  results, and ASSUMED `UPDATE_VMODE_PARAMS` outputs for a disconnected sink. The original
  SysAvControl then completes mode setting and sets DISPLAY (0x8) itself. A fresh descriptor's
  `CHECK_READY_FLAG` is 0, as measured on retail from root with the monitor off, on and unplugged.
  CRC and other unused requests stay `ENOTTY`. **Amended 2026-10-25 (op-mol.74):** kqueue filter -19
  is admitted as an idle Sony subscription (no notification is generated); AvSetting's five-entry batch
  then registers its UMD socket reads (`docs/research/t2-kq-filter19.md`, S24 r80). The r67 hang came
  from a launch without mini-syscore's socket pair.
- **No working directory for a process** is console semantics (orbis-compat). The personality does not have to remove it; this behavior follows from how Sony's init starts processes. We measure before we enforce anything.
- **Known `stat` differences:** on `/data` the console returns `st_dev`, `st_ino` and `st_nlink` equal to 0 (orbsdk doc-5). We reproduce this only if the behavior of Sony code depends on it.
- **Sony devices are `cdev` in `sys/compat/*`.** Each device has its own file, a measured set of ioctls and error semantics. ATL-88 measurements: 31 ioctl commands on PS4 11.00 and 34 on PS5 7.00, in the groups `'E'`, `'f'`, `'t'`, 0x80, 0x81, 0x8e, 0xa5 (shared) and `'H'`, 0xac, 0xae, 0xaf (PS5 only). The mapping of groups to devices is set by spikes S01 and S02. Known from S01: `/dev/gc` (GPU, group 0x81, doorbell page), `/dev/dce` (VideoOut, group 0x82), `/dev/dmem%d` (direct memory, ioctl 0xc0288001), `/dev/dipsw` (configuration). ATL-88 stage 1 does not assign ioctls called through PLT, so some commands we know from reading the libraries (READ).
- **Device list of the jail (op-gf6.12).** Sony devices present for Sony processes: `/dev/dmem0..2`
  (direct memory, `sce_dmem.c`, `docs/research/m3-dmem-design.md`) and `/dev/dipsw` (configuration
  switches, `sce_dipsw.c`, `docs/research/t1-dipsw.md`). `/dev/dipsw` answers the six read commands
  a title issues (0xc0088803, 0x40048806-0x40088809, 0x8010880a) as a retail console: development
  mode 0, every switch off (ASSUMED until measured); the commands only SysCore issues fail `ENOTTY`
  and log once. Both refuse non-Sony callers with `EPERM` and are unhidden by
  `config/devfs.orbis.rules`. **The host `/dev/console` is not exposed:** it is the VM's root
  terminal, whose input a jailed reader could take. The jail's `/dev/console` and
  `/dev/deci_stdin`, `deci_stdout`, `deci_stderr` are jail-local terminals instead (amendment
  2026-10-22). Still missing on the start path: `/dev/mbus`,
  `/dev/notification0/1`, `/dev/camera`, `/dev/rng`; their absence does not stop the start.
- **Unknown device or ioctl** gives `ENODEV`/`ENOTTY` and a diagnostic entry with the path name, command and argument size (chapter 10). There is no generic stub returning 0.

## Elements

| Element | Location |
|---|---|
| Jail layout and mount points | `tools/build/jail.conf`, `orbis-jail.sh`; retail partitions `tools/build/retail-storage-guest.sh` (ADR-015) |
| `cdev` of Sony devices | `kernel/sys/compat/sce/`: `sce_dmem.c`, `sce_dipsw.c`, `sce_av.c` (av_control), `sce_icc.c`, `sce_npdrm.c`, `sce_devact.c`, `sce_hid.c`, `sce_hmd.c`, `sce_sshot.c`, `sce_scanin.c`; `kernel/sys/compat/orbis/dev/`: `gc`, `dce` (with `gbase`), `uvd`, `vce`, `ajm` (records: `contracts/orbis/devices.toml`) |
| MetaDebugger event device (op-mol.20) | `kernel/sys/compat/sce/sce_metadbg.c` (record: `contracts/orbis/devices.toml`) |
| Jail devfs rules (step 1b, op-gf6.27) | `config/devfs.orbis.rules` (installed as `/etc/devfs.rules`) |
| Jail steps 1/1b (op-gf6.24, op-gf6.27): parameters and mounts | `tools/build/jail.conf` (installed as `/etc/jail.conf`) |
| Jail-local console and deci terminals (op-mol.17) | `tools/build/orbis-console.sh` (installed as `/etc/orbis-console`, run by `jail.conf` hooks) |

## Interfaces

- Sony processes: ordinary `open`/`read`/`ioctl` on console paths.
- Supervisor: layout file (console path → source directory, mode).

## What we do not do

- We do not write a retail-format PFS filesystem. Save images are a UFS alias and homebrew package images are read without Sony keys (ADR-016, amendment 2026-11-01). Firmware data still enters as unpacked directories turned into partition images (ADR-015).
- We do not translate paths in the kernel as long as nullfs is enough.
- We do not add a device "just in case". A device is created when a Sony process opens it and we have a measurement.

## Unknowns

- The console file tree and what requires writes: S18 (`op-5ry.22`).
- GPU and VideoOut devices: S01 (`op-5ry.5`).
- Direct memory device: S02 (`op-5ry.6`).

## Amendments

- **2026-10-22, jail-local console and deci terminals (op-mol.17, owner decision).** SysCore opens
  `/dev/console` for itself (read-write, `setsid`, `TIOCSCTTY`, `dup2`). Every child it spawns opens
  `deci_stdin` (read-only), `deci_stdout` and `deci_stderr` (write-only) as fds 0-2 before `execve`.
  A retail PS4 11.00 has all of these as character devices: `console` 0600, `deci_*` 0666
  (MEASURED, `tests/experiments/t2_dev_list.expected`). We back them with two FreeBSD `nmdm(4)`
  pairs per jail, one for `console` and one for the three deci names, so a session leader's exit
  (SIGHUP and revoke of its controlling terminal) never takes the children's stdio with it.
  The jail's `rc.d/jail` hooks own the pairs:
  - `exec.created` clones them with jail credentials and sets the modes to match retail.
  - `exec.created` also exposes the A sides under the Sony names as devfs symlinks and hides the
    B sides. The host console cdev under the `console` symlink stays hidden even if the symlink
    is removed.
  - A base `cat` per pair holds both ends and drains B into a host log. stdin gets no input and
    blocks.
  - The drains run through the SIGTERM grace period. `exec.poststop` runs after `jail_remove` and
    before the unmounts. It waits, with a bound, for the pairs and the dying jail to go.

  The hooks never look up a pair name by `stat`, because a lookup clones it. They list the host
  `/dev` instead. No new driver or daemon is added (ADR-010).

  Accepted gaps:
  - A SysCore restarted within one jail lifetime gets default termios on `console`.
  - The logs have no rotation.
  - Deci ioctls and transport are not reproduced.
  - Jailed root can clone unlimited hidden nmdm pairs (P4).

  Research and tests: `docs/research/t2-spawn-console.md`, the console group in
  `tests/orbis/run.py`.

- **2026-10-22, MetaDebugger event device (op-mol.20).**
  - **What SysCore does with it.** SysCore opens `/dev/metadbg` read-write at start. Its event thread then loops reading a header and an optional payload. If the open fails, the thread executes a deliberate trap.
  - **Measured on a retail PS4 11.00.** The device is a 0600 root:wheel cdev, and SysCore keeps it open during normal operation (`tests/experiments/t2_syscore_threads.expected`).
  - **`kernel/sys/compat/sce/sce_metadbg.c`** implements the device. Only Sony processes may open it; others get EPERM. Its mode is 0600, and `config/devfs.orbis.rules` unhides it.
    - Reads that block sleep interruptibly on an empty queue. Non-blocking reads return EAGAIN. There is no event producer yet and no fabricated data.
    - FIONBIO and FIOASYNC are accepted. Any other ioctl returns ENOTTY and is logged once.
    - Write and kqueue return ENODEV, mmap returns EINVAL, and poll reports no events.
    - More than one opener is allowed, because exclusivity has not been measured.
  - **Not yet known:** which events retail delivers, and the read and subscription semantics. Research: `docs/research/t2-metadbg.md`.

- **2026-10-23, Sony VNET (op-mol.34, owner decision).** ShellCore configures IPv6 on loopback
  at start, and in the host's shared stack the jail gets EPERM, which aborts NetCtl (S24 r39).
  The jail `sony` therefore owns a FreeBSD VNET with its own interfaces, addresses and routing
  tables. OPENPROSPERO inherits VIMAGE from stable/15 GENERIC; no new code.
  - `exec.start` runs inside the new jail and brings its private lo0 up with 127.0.0.1/8 and
    ::1/128. ShellCore's legacy IPv6 add-address ioctl then performs a real update of ::1/128.
  - There is no epair, bridge or external interface yet. Host localhost and jail localhost are
    different stacks; a host listener is not reachable from the jail.
  - VNET root administers its private network, including raw sockets and routing. The legacy
    `allow.raw_sockets`, `allow.routing` and `allow.socket_af` settings do not restrict a VNET
    owner. Reserved-port binding stays denied (`allow.reserved_ports=false`). The other jail
    restrictions, securelevel 3 and the filtered devfs stay in force.
  - A lifecycle wrapper owns the mounts: `tools/build/orbis-jail.sh`, installed as
    `/etc/orbis-jail` and set as rc.conf's `jail_program`, so `rc.d/jail` runs jail(8) through
    it. Direct creation and removal of `sony` must use it too.
    - Before creation it mounts the nullfs root and the devfs with ruleset 100.
    - After removal, and after jail(8) rolls back a failed creation (which runs neither
      `exec.prepare` nor `exec.release`), it unmounts devfs and then the root. A lifecycle lock
      serialises it, the unmount has a 90 s elapsed deadline with a 2 s kill grace, and its
      descendants are reaped before the lock is dropped.
    - On stable/15 the prison leaves `jls` before `vnet_destroy()` drops its root vnode, so
      jail(8)'s one-shot unmount races VNET teardown; the wrapper retries ordinary unmounts
      instead and never forces one.
    - The wrapper then waits for the console amendment's terminal pairs, after the unmounts,
      instead of `exec.poststop`.
  - S24 r40: the IPv6 EPERM is gone and NetCtl publishes its IPMI server. The next ShellCore
    failure is the RegMgr NP environment lookup (op-mol.26).

  Research and tests: `docs/research/t2-vnet.md`, `docs/research/t2-diag-r40.md`, the VNET
  group in `tests/orbis/run.py`.

- **2026-10-23, empty NPDRM interface (op-mol.43, owner decision).**
  - **Device:** `/dev/npdrm` is a 0600 root:wheel cdev that only Sony processes may use. devfs ruleset 100 exposes it.
  - **What ShellCore does with it:** the original ShellCore opens it read-write during RifManager initialization. It uses `0xc0044e05`, which carries one signed four-byte operation result (READ).
  - **Our answer:** zero transport and a zero result for this command only. This "empty, no licenses" answer is ASSUMED policy, not a measured license state.
  - **What it does not do:** it holds no keys or licenses and performs no activation, RIF processing or decryption.
  - **Everything else:** other driver ioctls return ENOTTY, with diagnostics bounded to 16 commands and a saturation counter. FreeBSD's generic flag and devfs metadata ioctls behave as usual. Read, write and mmap are refused.
  - **S24 r44:** RifManager and PsnCore initialise (PsnCore 613 ms).

  Research and tests: `docs/research/t2-npdrm.md`, the `npdrm` group in `tests/orbis/run.py`.

- **2026-10-24, native devctl in the Sony jail (op-mol.46, owner decision).** This is an exception to "host devices are hidden".
  - **Why:** ShellCore's AutoMount opens `/dev/devctl` with `O_RDONLY|O_NONBLOCK` and parses textual `!system=` records (READ). Without it, AutoMount and MediaEventListener fail and ShellCore latches a safe-mode reboot (S24 r45).
  - **Mechanism:** devfs ruleset 100 unhides the native FreeBSD devctl; there is no new device. The jail therefore sees host device events. Security is not a goal (P4), and on hardware this later carries real hotplug events.
  - **Single reader:** devctl allows only one reader, so the VM image disables host devd. `devd_offcmd=":"` keeps the queue that devd's off hook would otherwise destroy.
  - **Measured on FreeBSD:** a quiet `read` blocks despite `O_NONBLOCK` until `FIONBIO` is set. ShellCore reads it from its own thread.
  - **S24 r48:** SysCore, ShellCore and the services run with no critical initializer failure and no reboot request.

  Research and tests: `docs/research/t2-devctl.md`, the `devctl` group in `tests/orbis/run.py`.

- **2026-10-24, Sony mounts through nmount and unmount (op-mol.48).**
  - **What is mounted:** Orbis syscall 378 accepts bounded, validated nullfs aliases from Sony system processes in the jail. SysCore aliases `/data` at `/user/data`, and ShellCore's ProcessStarter aliases `/system_ex/app/NPXS20001` at `/mnt/sandbox/NPXS20001_000/app0` for ShellUI (READ, S24 r50).
  - **Who may mount:** titles cannot mount. The jail keeps `allow.mount=false`: only this adapter borrows mount credentials for its native mount, with jailed source and destination lookup.
  - **Options:** nosuid and nocover are mandatory. Unknown filesystem types and options, unsafe names and remount flags are refused with diagnostics.
  - **Application sandbox views (op-mol.54):** a system caller may nullfs-mount an existing jail directory, read-only when it asks for `ro`, onto a caller-created destination under `/mnt/sandbox/<name>_<nnn>/`. The adapter refuses symlink components, mounts exactly the vnode it checked beneath the held sandbox root, and limits each jail to 4096 tracked mounts (ASSUMED; ENOSPC beyond that; raised from 512 on 2026-10-30, amendment below). For ShellUI, LNC makes 38 view mounts (READ, S24 r56). Known gap: ancestor-rename races stay inside the jail (op-c1b.16, P4).
  - **Terminals in application devfs (op-mol.57):** before it publishes an application devfs mount, the adapter creates `console` and `deci_*` symlinks with native `VOP_SYMLINK`, pointing at the jail's nmdm A sides with the same modes, and rolls them back on failure. FreeBSD devfs rules have no link action. B sides and the host console stay hidden. With this, the spawned ShellUI child opens its stdio after chroot (S24 r60).
  - **Application devfs (op-mol.52):** LNC also mounts devfs at `/mnt/sandbox/<app>_000/dev` with no source option. The adapter mounts native devfs with the jail's ruleset (READ, S24 r54).
  - **Unmount:** syscall 22 removes only a mount the adapter created, identified by its tracked identity.
  - **Cleanup:** at jail stop the lifecycle wrapper unmounts the tracked mounts by identity, never by parsing path text.
  - **Jail tree:** the jail now has `/data` and `/user/data`.
  - **Retail top-level directories (op-mol.53):** the image provides the 18 retail top-level directories, `/system_tmp` and `/system_data` among them, before Sony startup. They are empty and carry the modes from the retail root inventory (MEASURED). Owner 0:0 and plain-directory backing are ASSUMED, because the inventory did not record owners or filesystem types. `/system_data` survives jail recreation. Research: `docs/research/t2-jail-tree.md`.
  - Research: `docs/research/t2-nmount.md`.
- **2026-10-24, headless ICC (op-mol.49).**
  - **Devices:** `/dev/icc_power`, `/dev/icc_configuration`, `/dev/icc_device_power` and `/dev/icc_indicator` are 0600 Sony-only nodes. Their ioctl numbers and widths come from the 11.00 wrappers (READ).
  - **Replies:** power and shutdown cause, the boot message, the CPU-info selectors and USB state follow a read-only retail run (MEASURED). Thermal alerts are syscall-202 leaves that read 1, meaning no alert, also measured.
  - **Fresh-console values (ASSUMED):** boot counts, operating time and the error log are zero. No console-specific history is copied.
  - **Refused:** hardware controls and writes fail with a logged ENOTTY or EPERM.
  - **S24 r51/r52:** about 8,500 thermal-alert errors disappear.
  - Research: `docs/research/t2-icc.md`.

- **2026-10-24, development-expiry query (op-mol.50).** ShellCore checks `sceSblDevActIsExpired2(path)` before it mounts an application, and launching ShellUI needs that check to pass.
  - **Device:** `/dev/devact` is a 0600 Sony-only node that implements only query `0x40105303`, 16 bytes OUT.
  - **What ShellCore tests (READ):** transport success, a nonzero word at +0 and status 0 at +12.
  - **What retail returns (MEASURED, read-only run):** a nonzero +0 and status 0.
  - **Our reply:** +0 = 1 (ASSUMED), the rest zero. The retail +0 has no known meaning and might be console-specific, so it is not replayed.
  - **Not implemented:** activation, licence and time logic. Other commands fail with bounded diagnostics.
  - **S24 r53:** the check passes, and the launch stops at `sceSblACMgrGetFsSandboxType`.
  - Research: `docs/research/t2-devact.md`.

- **2026-10-24, firmware application launch: sandbox word, inner chroot and HID (op-mol.55, op-mol.56; owner decisions).** This amends the 2026-10-20 sandbox decision for applications that the firmware launches (ADR-014). Titles started without the firmware keep the 2026-10-20 profile: 585 = 0, an empty word from 602, and libraries under `/system/common/lib`.
  - **The random word:** LNC chooses it and mounts the application's views under `/mnt/sandbox/<app>_<nnn>/<word>/...`. The system child sets the word with syscall 602 `(word, NULL, NULL)`. The kernel keeps it as per-process launch identity: both fork types copy it, Sony exec keeps it, and native exec or exit discards it. This is an exception to ADR-013's "identity is recomputed at exec".
  - **Reading it back:** the 602 getter returns the word, and 585 returns 1 for such processes. Libraries load through `/<word>/common/lib`. The word is a namespace component, not an authorization token: it grants no privilege and creates no mounts.
  - **Launch steps:** syscall 600 records process-local launch preparation. A prepared Sony system process may then call 61, which is a native chroot into the sandbox root inside the jail, and exec `/app0/eboot.bin`. The jail stays the outer boundary.
  - **`/dev/hid`:** it is headless. It keeps application focus ownership per jail for SysCore's application manager, delivers no input events, and reports physical devices as absent.
  - **ASSUMED:** the validation and admission rules, and the HID default ownership.
  - **S24 r59:** SysCore spawns ShellUI and the child chroots into the sandbox.
  - Research: `docs/research/t2-sandbox-path.md`, `t2-hid.md`, `t2-app-spawn.md`.

## Sources

- `.research/kernel-interfaces-survey.md`, orbatlas ATL-88.
- orbis-compat README §2; orbsdk `.backlog/docs` doc-5.

**Amendment 2026-10-25 (op-mol.73, `docs/research/t2-sdkver-fscleaner.md`):** Orbis `getfsstat` (395)
returns the jail-visible mounts as 472-byte Orbis `statfs` records; the original fs_cleaner uses it
and then stays resident as SysCore's daemon expects.

**Amendment 2026-10-25 (ADR-015, op-mol.72, `docs/research/t2-retail-storage.md`):** the VM presents
retail-named partition providers (`da0x0`, `da0x1`, `da0x4`, `da0x5`, `da0x9`, `da0x12`–`da0x14` as
`.crypt` names, raw `da0x8` and `da0x15`) and the original mini-syscore mounts them itself. nmount
accepts mini's `exfatfs` request as a read-only UFS mount and Sony's UFS options; firmware partitions
are always read-only, whatever the request says. `/dev/iccnvs4` byte 0x22 reads as initialised.
The identity walk of authinfo ends at the jail root also across a UFS-to-nullfs crossing.

**Amendment 2026-10-26 (op-mol.78, `docs/research/t2-ajm-boot.md`):** `/dev/ajm` registers and
unregisters AJM modules (0, 1, 7, 10 admitted, idle) without decoding; Sony POSIX shared memory is backed
in 16 KiB units (audiod addresses past the first native page); Sony threads start with an initial
FIFO/700 policy mapped onto the timeshare approximation (ASSUMED).

**Amendment 2026-10-26 (op-mol.77, `docs/research/t2-shellui-heartbeat.md`):** ShellUI's static
screenshot library opens `/dev/sshot` read-write at launch and aborts with an unhandled exception when
the open fails. `/dev/sshot` is a boot-contract device: Orbis callers may open and close it; every
ioctl, including the first capture command `0xc0709d01`, returns ENOTTY. Real capture is op-xe1.4.
`machdep.openpsid` (7.1076) and `machdep.openpsid_for_sys` (7.1075) return one 16-byte synthetic
installation identity (retail-measured: both names equal, NULL buffer gives 16, a buffer under 16 bytes
gives ENOMEM with nothing written, `tests/experiments/t2_openpsid_readonly.expected`). Owner decision:
the value is random, generated once at the installation's first boot on `system_data` (ADR-015
amendment), never taken from a console. Title and ShellUI admission is unmeasured; every Orbis process
may read it.

**Amendment 2026-10-26 (op-mol.77, `docs/research/t2-shellui-heartbeat.md`):** `libSceHmd` opens
`/dev/hmd_cmd`, `/dev/hmd_snsr`, `/dev/hmd_3da` and `/dev/hmd_dist` read-write and maps a 0x4000-byte
status page from `hmd_dist`; without it ShellUI dereferences a NULL status pointer. The four HMD boot
devices admit non-exclusive Orbis opens (retail-measured, PS VR disconnected,
`tests/experiments/t2_hmd_readonly.expected`). `hmd_dist` maps one kernel-owned, read-only shared page
with the measured disconnected content (zero except 0x17c = 1 and 0x19c = 0xffff; four words the probe
redacts stay 0, ASSUMED). Every HMD ioctl returns ENOTTY. With this, ShellUI keeps its event loop
running for the whole S24 window.

**Amendment 2026-10-26 (op-mol.84, `docs/research/t2-hmd-ioctl.md`):** `/dev/hmd_cmd` answers
GET_MENU_SETTING `0x8008a018`: the IOC_IN argument is an eight-byte pointer, and the driver copies a
16-byte menu-settings record to the caller's buffer (copyout EFAULT rules). The record is one
immutable kernel value shared by all openers, initialised to the retail-measured bytes of the owner's
console with PS VR disconnected (`tests/experiments/t2_hmd_ioctl_readonly.expected`), an ASSUMED boot
default rather than a factory default. Setters (`0x8010a019` SET_MENU_SETTING, `0x8001a029`,
`0x8008a02e`) and other HMD ioctls stay ENOTTY pending an owner decision.

**Amendment 2026-10-29 (op-hdt.4, `docs/research/s27-hid-state.md`, S27 task 2):** `/dev/hid` holds
one logical controller per exact jail, button state only, initially absent. A kernel-only producer
API publishes attach, neutral and detach and keeps a bounded transition history read by independent
clients. The host input feed is opgpu queue 1 (feature-negotiated input revision 1, chapter 09,
2026-11-23), whose guest producer binds the exact `sony` jail and calls `sce_hid_pad_set`. HID opens are bound to their process image and
originating jail and are invalidated on close, exec and exit through FreeBSD's cdevpriv
(`devfs_foreach_cdevpriv`), not a private list. The reached idle query `0x8010480f` (Pad selector 3)
answers from that state, ENODEV while no pad is attached; the Pad privilege control `0x80084809` and
focus updates require a system profile. Transports are READ from 11.00 userspace wrappers; idle units,
authorization, client and history bounds and overflow recovery are ASSUMED in
`contracts/orbis/devices.toml`. Raw report, metadata and discovery contracts stay errors until
sourced; the original services keep user routing. Retail facts from the installed S27.1 probe
(`tests/experiments/s27_pad_probe/`, 2026-10-29) name the authored button bits; they are not a raw
HID layout.

**Amendment 2026-10-29 (op-hdt.5, op-mol.25, `docs/research/s27-mbus.md`, S27 task 3):** `/dev/mbus` is an
Orbis-only root 0600 character device (retail mode, `tests/experiments/t2_dev_list.expected`), bound to
each open's exact jail; `/dev/mbus_av` stays absent. Its SysCore discovery stream follows the HID
domain's pad presence (amendment above) with independent bounded per-open queues; readiness, close and
jail lifetimes use FreeBSD's cdevpriv, selinfo and knlist. An absent bus is quiet; a late open while a
pad is attached receives a topology snapshot of 48-byte records, and device-info `0xc0288c01` answers
that pad. Transports are READ from 11.00 userspace; the virtual identity, zero detail words, queue
capacity and overflow recovery are ASSUMED in `contracts/orbis/devices.toml`. The original SysCore Mbus
server keeps IPMI, handles and user routing; property, suspend, power and write requests stay errors.
Live S24 2026-10-29: SysCore's `SceMbusKmodEventPolling` thread opens the device and stays parked in
`kevent` instead of exiting on ENOENT.

**Amendment 2026-10-29 (op-hdt.6, `docs/research/s27-setup.md`, S27 task 4):** with a pad attached, the
Mbus stream carries the USB parent and its paired logical HID device (usage 0, the standard DS4 path,
so the original services classify it as `Dualshock4`), and `/dev/hid` serves the reached pad contract:
registration and close (`0x800c4802`/`0x80084803`), dedicated routing and handle connection
(`0x80084805`/`06`, `0x800c480a`/`0b`/`0d`), vibration policy `0x80084827`, metadata `0x80104801`,
controller information `0x8010480e`, calibration `0x80104823`/`0x80104831`, and sample reads `0x8030482e`
from the jail's bounded history (168-byte internal samples; PS is the native system-button bit
`0x00010000`, other buttons as measured). Completions carry a binding revision so a reconnect during
copyout cannot replay input. Layout facts come from 11.00 userspace and the installed S27 probe on a
retail console (2026-10-29); identity bytes, calibration values, raw fields and several policies are
ASSUMED in `contracts/orbis/devices.toml` until the round-3 probe confirms them. Battery and class-0 Mbus
information stay errors. Live S24 2026-10-29: an authored PS press after ShellUI's input layer starts
takes the original first-boot page from "Connect DUALSHOCK 4" to "Set Up Internet Connection".

**Amendment 2026-10-29 (op-hdt.8, `docs/research/s27-netcheck.md`, S27 task 6):** the Orbis console is
modelled as a console without a LAN cable. The personality creates one Ethernet ifnet, `eth0`, lazily in
the Sony VNET; it has no peer, carrier or external transport, and loopback and routing stay native
FreeBSD. Orbis syscall 125 (`netgetiflist`) lists only that wired row with its native index; libSceNet's
interface selector 1 resolves to `eth0`. The reached Ethernet driver getter (`SIOCGDRVSPEC`, selector
`0x40200001`) reports carrier from ifnet state; unknown driver selectors stay errors. The VNET teardown
path owns the interface; prison0 interfaces are never moved or configured. Live S24 2026-10-29: the
first-boot network check ends in "How do you want to connect to the network?" with "Set Up Later",
like a retail console without a cable.

**Amendment 2026-10-30 (op-hdt.8, `docs/research/s27-home.md`):** two jail limits change for the
original first-boot daemons. **Mounts:** once ShellCore starts its daemons, eight of them and ShellUI hold
56 to 81 sandbox views each, about 500 in one jail, and the 512 bound refused Music Core Server's views
(264 `ENOSPC` in S24 home1). The bound is now 4096 tracked mounts per jail (ASSUMED, not a retail value;
one record is under 64 bytes). **mlock:** Music Core's libc maps 32 KiB and creates its heap only after
`sceKernelMlock` (syscall 203) succeeds (READ, 11.00 userspace). The Sony jail now has `allow.mlock`;
this is the risk-map row "Sony libraries need a privilege the jail denies", settled with one `allow.*`
parameter and the measurement as reason. FreeBSD's per-process `RLIMIT_MEMLOCK` and global
`vm.max_user_wired` bound wiring; no new budget (ADR-010). The guest gate requires a 32 KiB
lock/unlock/relock/unmap in the jail.

**Amendment 2026-10-31 (op-hdt.9, `docs/research/s28-regmgr-persist.md`): the registry persists.**
RegMgr current values that the overlay admits (USER template for 16 slots and seven settings) are kept by
the kernel in a store under `/system_data/settings` on the persistent `da0x9.crypt` filesystem: two
bounded, versioned, CRC-checked generations, written temp-file, fsync, rename, directory fsync before
success is published; ERELOOKUP restarts are retried; two corrupt generations are an explicit error. The
store attaches on the first mutable access or 0x11 query after the jail's `/system_data` is mounted. The
format is ours (ASSUMED; proper-path op-hdt.22). A reboot after the original first boot now goes to the
login screen instead of setup (live S24 title6). Titles are staged into `/system_ex/app` (ADR-015
correction 2026-10-31).

**Amendment 2026-11-01 (op-hdt.33, `docs/research/s28-dev-rng.md`,
`tests/experiments/s28_rng_readonly.expected`): `/dev/rng` exists for Orbis callers.** Its absence
does stop a title: libSceRandom in titles compiled with SDK below 8.00 (the kit title is 1.00)
reads `/dev/rng` ioctl `0x40445302` (68 bytes) instead of `kern.rng_pseudo`, and the title's SSL2/NP
start fails without it. The device answers that one query with status 0 and 64 bytes from
`arc4random_buf`; other ioctls are `ENOTTY`, reads `ENODEV`, native callers `EPERM`. A retail run of
the read-only experiment measured the same results, including `EFAULT` for a NULL output. The
sentence in "Elements" that lists `/dev/rng` among devices whose absence does not stop the start is
superseded.

**Amendment 2026-11-01 (ADR-016, S29 `op-hdt.34`, `docs/research/s29-savedata-backend.md`,
`docs/research/s29-keystone.md`): save images and homebrew package images.** The kernel answers the
retail save-image surface that the original ShellCore and libSceFsInternalForVsh use: `/dev/sbl_srv`
(two save-key requests and two keystone-verification requests; every other request is an explicit
unsupported error), the regular-file preallocation ioctl `0xc02066a1`, `/dev/pfsctldev` formatting,
`/dev/lvdctl` attach/detach as md(4) units named `/dev/lvdN`, and `nmount` with `fstype pfs`. A save
image is a UFS alias: the PFS header fields userspace reads (`0x20`, `0x38`) sit in the first 64 KiB
of a UFS2 image formatted by a kernel port of `newfs`, without encryption. A read-only reader for
homebrew packages (PKG, outer PFS, inner PFSC) derives keys only from the ContentId and passcode; no
Sony key material is used anywhere, and retail packages are refused. Implementation tasks are listed
in S29.

**Amendment 2026-11-02 (S30, op-gjz.4, `docs/research/s30-audio-pcm.md`): audio output.** AudioOut stays
the original userspace service: titles hand PCM to the original audiod through its shared-memory and
event-flag contract, and audiod writes it to `/dev/aout0` (READ). The personality maps that device onto
FreeBSD's native sound(4) (`/dev/dsp`, `snd_hda` on QEMU's stock Intel HDA); format, rate, channels,
buffering and blocking writes are the native descriptor's. No mixer, relay process or new runtime is added
(ADR-010). Sony-specific controls are implemented only with evidence; missing sinks and unsupported
compressed or capture paths are explicit errors. Measured in the S30 prototype: a title's 1 kHz tone
reaches a WAV capture through this path. The production mapping is op-gjz.5; compressed decoding stays
with `/dev/ajm` (op-gjz.2).

**Amendment 2026-11-13 (op-1y2.13, `docs/research/rpd-regmgr.md`, supervisor decision): Sony system
processes may write any known registry key.** The per-key write admission of T2/S27 (a readable
template is not write authorization; global counters need their own allowlist entries) was a
provisional policy, not a measured retail ACL. The original Remote Play daemon NPXS21006 exits when its
`SetInt` of `REMOTEPLAY_ap_flag` is refused, and SysCore restarts it every ~5 s; DATE_time_zone and
SYSTEM_HDD_WRITE_STATS writers logged the same refusal. The rule keeps T2 design item 4 (known entry,
verified caller class, matching type, validated size and value):
- A caller whose exec-assigned authinfo `caps[0]` has bit 62 set (measured on all system services and
  NPXS21006) may write every key in `runtime/policies/regmgr.toml` unless a cited source marks it
  read-only; none is marked so far. The value persists in the store of the 2026-10-31 amendment,
  extended to all admitted currents with a versioned migration of the older saved formats.
- Titles (bit 61 profile, and unlisted executables, which get it by default) keep the old allowlist.
- Unknown ids keep the PRM_REGID refusal, and type or size mismatches keep their errors.
- Lifecycle `CntlStart` (op 0x37) still answers NOTSUPPORTED; its effect is unsourced.
Measured on the Mac (r201 against main r202, both 240 s, flags 0x160000): Celeste 14.18 against 12.13 fps, and
Remote Play restarts 9 against 45. The remaining restarts have another cause (op-1y2.13 stays open).
