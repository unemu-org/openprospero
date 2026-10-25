# T2 — SysCore's inherited AV-event socket (op-mol.71)

2026-10-25; branch `t2/av-event-sock`, base `ea94087`. Labels: **MEASURED**
(identified run), **READ** (11.00 userspace module + image offset), **ASSUMED**
(harness policy). No kernel image was inspected; no firmware bytes are included.
Inputs: `obj/s24/runs/r74` and decrypted `obj/ps4fw-11.00/11.00`.

**MEASURED — failure.** r74 trace:573 opens console as fd 3 at 3724 ms;
:657 opens another console as fd 4. :15217 sends 36 bytes on fd 3 and gets
ENOTSOCK. final:286 still identifies fd 3 as console. terminal:414/531 identifies
KillApp and lock owner TID 100216; the subsequent AV completion wait holds up
AppInfoLock. Counts include one socket, four socketpairs and three dup2 calls,
with no failed socket/socketpair/connect/dup2 and no SysCore connect call.
The failed socketex(type 7) at trace:1851 occurs after console already owns 3.
Successful socket arguments/results were not logged by that trace.

**READ — origin, not a missing pathname.** SysCore +0xb45 passes literal 3 to
+0x5060, storing it at +0xd9e14 (UMD manager +0x198c). The AV send at
+0x86f0 loads that field; +0x8726 then waits for a 16-byte response. SysCore's
own socketpair at +0x38bb creates a child-service channel, not this AV channel.
The +0x100 console setup closes 0–2, dup2s the opened console onto each, and
closes its temporary fd; it preserves 3. Thus S24's shell initially supplies
stdin=/dev/null and stdout/stderr=result file, leaves 3 vacant, and libc's
earlier console open occupies the descriptor SysCore expects from its launcher.

**READ — launcher and receiver.** mini-syscore +0x4f80 creates two
AF_UNIX/SOCK_STREAM socketpairs. +0x501b–0x5045 passes two ends to SysAvControl;
+0x50a5 retains the opposite ends, including +0x904f8 for SysCore.
+0x412c–0x416d passes that end when launching SysCore. Its spawn helper
+0x6a9e–0x6b09 installs extra descriptors consecutively from 3 using rdup.
SysAvControl +0x383df selects descriptors 3/4, +0x38480 reads the selected
36-byte request, and +0x38590 sends its 16-byte completion on the same socket.
Topology: launcher ↔ AV fd 3; SysCore fd 3 ↔ AV fd 4.
Module hashes match S24's SysCore/SysAvControl inputs; mini-syscore SHA-256:
`2e30b6f08391448d6f18a4a251856e1b46bf144cabb081f63d5f135b71acea39`.

**Historical scope, superseded 2026-10-25.** The earlier native socketpair
launcher proposal and its owned-peer VM checks belong to the stashed experiment.
The owner requires the original mini-syscore. Neither that launcher nor a native
imitation participates in the implementation or runs below.

## mini-syscore boot

Owner decision 2026-10-25: the target boot starts **`/mini-syscore.elf`**.
Until its storage mounts work, S24 defaults to **`--launch direct`**;
**`--launch mini`** opts into this original supervisor. See
[retail storage](t2-retail-storage.md) for the storage plan and failure conditions.
mini-syscore owns both service launches and their descriptor setup. Direct mode retains
the old independent `--pre /SceSysAvControl.elf:3` + SysCore comparison; it does
not repair the inherited AV descriptor. Mini mode rejects `--pre` and `--prog`
to prevent accidentally mixing these topologies. Image staging now includes both
root executables; run staging also carries their original bytes on the private
ISO so older S24 images work. `--firmware` selects the decrypted input tree.

All addresses below are **READ** VAs relative to mini-syscore's `0x400000`
load base, unless another module is named. Inputs are the decrypted 11.00
**userspace** ELFs and their statically linked libraries; no retail kernel image
was read. mini-syscore and SysAvControl are static ET_EXEC images with
PT_SCE_PROCPARAM and PT_TLS, entry `0x400080`. The existing Sony image/TLS
loader runs them without substituting a native executable or dynamic libkernel.
SysCore subsequently requires its normal firmware libraries, system profile,
and `libkernel_sys.sprx` loader selection.

### Kernel and environment inventory

| Requirement | Evidence and current disposition |
|---|---|
| Console/session | **READ** +0x169d–0x16f4 opens `/dev/console` O_RDWR, gets/creates a session (310/147), issues TIOCSCTTY `0x20007461` through 54 and dup2 (90) to 0/1/2. **MEASURED** console open/dup work; child TIOCSCTTY gets EPERM and is tolerated. Sony console/deci devices and their jail drains must exist. |
| Resident memory | **READ** +0x1705 passes 3 (`MCL_CURRENT + MCL_FUTURE`) to 324. Failure only logs. **MEASURED** old table ENOSYS. This change wires native 324/325; native jail `allow.mlock` limits remain, so 324 now gives EPERM. No false success or privilege bypass. |
| Identity/application info | **READ** +0x1767 gets its own PID and sets application metadata using the linked kernel wrapper; 587 succeeds in the VM. Existing exact-path system profiles apply at exec. |
| Event flags | **READ** +0x1330 creates `SceSysCoreReboot` (0x121, zero), `SceBootStatusFlags` (0x121, zero), `SceSysCoreSuspend` (0x101, zero). The old kernel's synthetic boot flag collided with the second create. The change below permits a real creator. No readiness bits are preset. In particular the original mini is a **READ SPLASH producer**, e.g. +0x2278/+0xc41 set 0x2000; the older boot-flags note's producer speculation is narrowed by this evidence. |
| Budget | **READ** +0x183a queries the ptype-2 limits (570), +0x1892 creates `system budget` with 11 entries (568). **MEASURED** creation gets EOPNOTSUPP; execution continues. Full resource accounting remains unsupported, not silently granted. |
| Spawn synchronization | **READ** +0x6570 allocates a 16 KiB stack, creates kqueue (362), serializes through `SceSpawnMtx` and `SceMiniSysCoreProcSpawnSema` (549/551/552/553/555), rforks (251) with 0x1030 = RFPROC + RFMEM + RFCFDG, then registers EVFILT_PROC EXEC/EXIT using 363. The child starts with an empty fd table and pulls parent descriptors using 603. Parent waits for exec/exit before freeing the shared argument/stack storage. These existing kernel implementations suffice in the measured AV spawn. |
| Socket handoff | **READ** +0x4f80 makes two Unix stream socketpairs (135), +0x501b–0x5045 supplies two ends to AV. +0x50a5 retains the opposite ends; +0x412c–0x416d supplies one to SysCore. +0x6a9e–0x6b09 uses 603 and, if needed, dup2 to place extra fds consecutively at 3. `send`/`recv`/`select` (133/29/93 or linked wrappers) must carry the real 36-byte request/16-byte response, including EOF/short-transfer/error semantics. No synthetic completions. |
| Storage before SysCore | **READ** normal mode first checks `/dev/da0x8` (+0x2322), `/dev/da0x4.crypt` -> `/system`, `/dev/da0x5.crypt` -> `/system_ex` (exfatfs, +0x2378/+0x23a7). Later paths include `/dev/da0x9.crypt` -> `/system_data` (UFS), `/dev/da0x13.crypt` -> `/user`, `/dev/da0x12.crypt` -> `/update`, `/dev/da0x0.crypt`/`da0x1.crypt` -> `/preinst`/`preinst2`, and `/dev/da0x3.crypt` -> `/eap_vsh`. Rescue/event-log paths require `/dev/da0x6x2.crypt`. +0x54d0 checks a node with stat (188), retrying 1000 times at 10 ms. Mount helpers issue nmount (378), clean-flag/metadata ioctls, sync (36) and unmount (22). |
| Writable and temporary trees | **READ** +0x1c85 mounts tmpfs on `/system_tmp` with `size=262144`, `mode=755`, `inodes=512`; recovery paths also mount tmpfs on `/system_data`, `/user`, `/mnt`. **MEASURED** `/system_tmp` nmount returns EINVAL. Current confined mount adapter supports nullfs/devfs, not tmpfs/exfatfs/UFS. S24's unpacked directories do not supply the retail block nodes or these mounts. Creating empty files at these paths or returning success for a directory already present would not establish the required storage contract. |
| Registry/hardware | **READ** registry control start at +0x13d0/+0x2b2d uses 532; its error logs and continues. +0x44d0 uses `/dev/hid` ioctl `0x8004484f`; +0x4b60 retries `/dev/bt`, then issues `0x8004622a`. Boot-phase reporting uses `/dev/icc_power`, `0xc0019901` (+0x4400), and logs failures. Diagnostic/boot branches additionally use `/dev/iccnvs4` (pread at 0x67, diagnostic byte), `/dev/idata`, `/dev/geom.ctl`, `/dev/sflash0s1.cryptx40`. Their presence is not evidence of functional hardware. **MEASURED** `/dev/bt` and `/dev/idata` absent; AV continues with existing headless HDMI/DCE/ICC adapters and registry failures. |

**MEASURED syscall census**, `mini-baseline/trace.txt`, includes the parent
and the AV child while it still has the mini execname. This is a reached-path
inventory, not proof all branches were exercised:

- Files/process/session: 4, 5, 6, 20, 54, 59, 90, 147, 188, 240, 251, 310, 324,
  362, 363, 378, 484.
- Runtime/threads/signals: 165, 340, 416, 432, 466, 477, 557.
- Sony services: 99 (netcontrol), 113/114 (socketex/close), 135 (socketpair),
  202 (sysctl), 532, 538, 549, 551, 552, 553, 555, 568, 570, 587, 603, 610.
- **READ** later supervision also needs wait/waitpid (7), kill (37), reboot
  (55), system suspend (621), signal-frame return (417), sync/unmount/getfsstat (36/22/395),
  send/receive/select and the existing 614/561/562 suspend APIs. **MEASURED**
  `mini-fixed` reaches 37 and 55 as ENOSYS on the storage failure path, and
  wait4 successfully reaps its AV child during harness cleanup.

### Sysctls (READ; 202 is the common transport)

| Name | Site/purpose and evidence boundary |
|---|---|
| `kern.usrstack` (numeric 1.33), `kern.smp.cpus` | Static pthread startup +0x40d1e–0x40d7b reads the stack address (8 bytes) and CPU count (4 bytes). Both native paths work in the measured VM. |
| `machdep.idps`, `kern.sdk_version` | Linked kernel predicates (+0x3ce60, +0x3cb50 family): console/SDK classification; existing synthetic retail IDPS/SDK adapters. Actual console IDPS is not copied. |
| `machdep.curr_manumode`, `kern.init_safe_mode`, `kern.backup_restore_mode` | +0x18e8/+0x1dc9 and linked getters: manufacturing/safe/restore branch selection. Existing normal-zero answers are **ASSUMED**. |
| `machdep.bootparams.is_main_on_standby` | Linked getter +0x3e930: 4-byte scalar. **MEASURED** absent, caller chooses non-standby fallback. |
| `kern.crashdump.dumpmode`, `kern.crashdump.dumpinfo` | +0x1ece/+0x1f20: dump-mode branch and a 16-byte descriptor. **MEASURED** dumpmode absent, normal path chosen; dumpinfo not reached. No invented dump values. |
| `kern.dmem.init_swap` | +0x2a94 reads a four-byte status into an initially zero integer (new pointer NULL/length zero). Not reached before the storage failure. No successful swap initialization is claimed. |
| `kern.cam.wait_internal_hdd_attached`, `kern.cam.wait_external_hdd_resume` | +0xd8e/+0xe2b resume waits; buffers contain native integer state, error paths inspect errno. Not reached; readiness must reflect actual storage. |
| `vfs.ufs.mnt.user.mount_progress_permil`, `vfs.ufs.mnt.ext0.mount_progress_permil`, `vfs.ufs.mnt._extra_.mount_progress_permil` | Linked UFS helper +0x256e1–0x25742: integer progress, not a generic boot-ready latch. Not reached. |
| `machdep.tsc_freq`, `kern.proc.ptc`, `vm.budgets.mlock_avail/total`, `kern.dmem.game_budget_limit`, `vm.kern_heap_size` | Linked timing/budget helpers (+0x3b607–0x3c9f0); presence in the static library is **READ**, not a required successful read on the observed launch path. |

### Authinfo/profile and PID/init semantics

**MEASURED retail fixture**, `t2_authinfo_services.expected:153–171`:
`/mini-syscore.elf` is **already** in `runtime/policies/authinfo.toml` and its
generated kernel policy. No duplicate or new assumed identity was added.
Authid `0x3800000000000022`; caps
`[0x40001c0000000000, 0x800000000000ff00, 0, 0]`; attrs
`[0x4000400080000000, 0x8000000000000000, 0x0010000000000000,
0xf0000000ffff4000]`; the 587 tail is zero. ptype=2 remains **ASSUMED** because
retail 610 reports `rc 2 failed 1`; flags=0x20 for 612 are also **ASSUMED**.
Exact executable path selection is the existing compatibility policy. Protect
the root executables along with `/system` and `/system_ex`.

**MEASURED retail**, `t2-boot-flags.md` and `t2_syscore_threads.expected`:
mini PID 1, AV 36, SysCore 38. **READ** its main/spawn paths use getpid
for their own metadata and descriptor-source PID. The statically linked
pthread initializer **does check `getpid()==1`** at +0x40c31–0x40c3f:
PID 1 additionally calls setsid, revokes `/dev/console` (56), opens it,
sets login to `root` (50), and issues TIOCSCTTY; failures assert. The jailed
child skips that extra init-only block and reaches ordinary startup; revoke
and setlogin remain missing and would matter if run as PID 1. No getppid
syscall was found in this bounded reading. The descriptor-source PID is
captured at +0x65df and passed to 603, not hardcoded as 1. **MEASURED VM**
mini runs as PID 1056, parent harness shell 1013, and spawns AV 1059.

This does **not** make its init role independent of PID 1. **READ** shutdown
at +0x34dc–0x34e6 sends `kill(1, SIGUSR2)`; other recovery paths also target
1. Signal handlers are installed for SIGUSR1/SIGUSR2 (+0x17b6/+0x17e2) and
SIGHUP (+0x180e). +0x4c20 blocks/unblocks that set around the main wait loop;
+0x352e waits for any child, processes native status, and singles out the
recorded SysCore PID. The kill-all helper +0x4cc0 uses `kill(-1, SIGKILL)`
and reaps children. A non-init jailed mini does not adopt orphaned descendants,
does not get native PID-1 signal/exit protection, and cannot use those literal
PID-1 signals as self-signals. The kernel must not redirect PID 1 to this
executable by filename or grant it host-init privileges. Full Sony signal
frames/417, 37/55/621 and retail shutdown semantics remain gaps; this task does
not implement a global reboot or a fake init process.

**READ power/suspend:** the SIGHUP handler +0x8c0 sends the 36-byte system
suspend event to AV over the launcher's endpoint, waits for a 16-byte reply,
then prepares/suspends SysCore and AV with 614/561 (+0xa54–0xab7). It syncs
and stores HDD identity, requests system suspend through 621 (linked wrapper
+0x40870 -> raw stub +0x44580), waits for CAM storage resume, verifies HDD identity and remounts `/eap_vsh`, resumes
AV then SysCore through 562, sets SPLASH and sends AV's system-resume event
(+0xc66 onwards), finally sets `SceSysCoreSuspend`. This is real userspace
supervision; a working initial socketpair alone does not validate it.

### Minimal implemented kernel changes and tests

**READ/MEASURED:** enable native 324/325 in the syscall contracts/table; retain
FreeBSD privilege and memory limits. Guest `freebsd_state.c` asserts both
calls are EPERM in the default jail. The original mini itself demonstrates
324's new EPERM result. 325's new assertion is build-tested, not separately
executed in these firmware runs.

**ASSUMED compatibility bridge:** preserve the zero-bit boot registry fallback
for direct launches, but let a listed ptype-2 system creator replace an
unobserved, unused zero-bit placeholder with a normal creator-owned flag.
The original mini creates 0x121 and gets real delete/exit semantics. A title,
wrong ptype, nonzero initial bits, existing opener, or previously observed flag
cannot replace it; simultaneous creators publish exactly one object. Domain
references pin garbage collection across concurrent exit. Host tests compile
the production handler and cover those cases, real creator exit, stale openers,
and allocation cleanup. This bridge is not a retail privilege measurement.

The remaining mount/storage, registry-control and signal/power gaps above are
explicit follow-up work. They cannot be replaced with speculative kernel success
returns merely to force the SysCore launch.

## S24 re-run — supervisor to fill

**MEASURED worker runs (2026-10-25):** private artifacts in
`/private/tmp/mini-s24/`; shared S24 image/object outputs were not written.
`mini-baseline` used the existing S24 image in snapshot mode for 20 seconds.
`mini-fixed` used a freshly compiled module on a private qcow2 overlay for
75 seconds; a later `mini-final` repeats with the final domain-lifetime fix.
`status.txt: ok` means collection completed, **not** successful SysCore boot.
The attempted late-module load in `mini-kernel` was refused (boot preload is
required); `--module` now installs only into a private overlay, powers it off,
and boots it with the replacement before running Sony code.

`mini-fixed/trace.txt:101` records successful `SceBootStatusFlags` creation
(handle 2); :112–113 records pairs 4/5 and 6/7. :121–122 records AV child
1059 pulling parent 1056 fds 5/7 into 3/4; :124–128 records original AV exec
and exec-success. The final descriptor inventory identifies both AV 3/4 as
Unix stream sockets, mini's surviving peer endpoints as 4/6, and parent/child
relationships above. No native launcher supplied them.

**Failure remains before SysCore exec:** `/dev/da0x8` stat returns ENOENT
(:129–130 onwards); the original code reports failed system-partition mounts
and enters rescue (`terminal.txt:1212–1213`). Later `/dev/da0x6x2.crypt` is
also absent (:1801), and 37/55 return ENOSYS on rescue/kill-all handling.
SysCore is neither attempted nor present; thus no SysCore-fd3/AV-fd4 exchange,
AV completion or AppInfoLock release is claimed. AV has six threads including
its IPC dispatcher and retains the original two socket descriptors.

Supervisor acceptance still needs a real storage/environment solution for the
original mini mount path, then a new S24 label with **both** original services,
SysCore fd 3 / AV fd 4 identity, the actual AV completion and AppInfoLock
release. Neither the unpacked firmware tree nor the owned-peer experiment
establishes those later milestones.

**MEASURED final run:** `mini-final` collected 45 seconds with the final module
SHA-256 `9732db0e35fa8d70276f1756f84f877257749c009bd85ac17c746fd952a212d6`.
`setup.txt:74–76` verifies the original mini hash above, SysAvControl
`dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7`, and
SysCore `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb`.
`trace.txt:99,112–128` repeats successful real boot-flag creation, both
socketpairs, both rdup transfers, and AV exec-success. `terminal.txt:1201–1202`
again reports partition failure/rescue; :1794 reports the absent event-log
partition. No SysCore exec attempt appears. Cleanup reports `left=0`.
DTrace reports reduced buffer sizes, with no reported drops or runtime errors.

Reproduce against an existing S24 image (all writes in the private output tree):

```sh
MAKEOBJDIRPREFIX=/private/tmp/mini-s24 python3 tests/orbis/syscore_explore.py \
  --out /private/tmp/mini-s24 --private-lock run --label mini-repeat --launch mini \
  --image ~/src/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --module /private/tmp/mini-s24/module/orbis.ko --wait 45 --workaround userdirs
```

**Validation:** Orbis host suite **640 tests, 8 skipped, PASS** (includes five
S24 harness tests and 36 production EVF tests); contracts host suite **117
PASS**; contracts check **PASS** (365 syscall records, 34 structs, policy
fixtures checked); production module compile/link with actual kernel ABI and
warning flags **PASS**; `git diff --check` **PASS**. No retail console was
contacted, no changes were committed, and no Beads commands were run.
