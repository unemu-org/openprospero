# T2 retail storage for the original mini-syscore

Owner decision, 2026-10-25: present virtual disks with the retail device names,
backed by images made from the decrypted firmware tree. The **original**
`/mini-syscore.elf` must issue the mounts through our nmount implementation.
There are no retail disk keys: presenting plain images under `.crypt` names is
an explicit compatibility choice. The census below records step 1 research; the Implementation section records
the subsequent ADR-015 step 2 changes and supersedes the historical proposal.
S24 defaults to `--launch mini` since r77 (2026-10-25); `--launch direct` remains for comparison.

## Evidence and limits

- **MEASURED** means an observation of the local decrypted input or an existing
  OpenProspero guest run. It never means a successful retail storage probe here.
- **READ** means userspace instructions, arguments and branches in decrypted
  firmware 11.00. No kernel image or encrypted retail disk was examined.
- **ASSUMED** marks a proposed image layout, emulation choice, or unverified
  interpretation. Unknown retail geometry and persistent data are called out.

**MEASURED** input hashes below are relative to
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00`.
Mini addresses are offsets from `0x400000`; other module addresses are ELF VAs.
The census includes literal internal boot devices and the reachable mount/check
helpers, with conditional recovery, external-storage and later title paths
separated below. It is not proof about dynamically constructed paths in every
possible title or firmware module.

| Userspace input | SHA-256 |
| --- | --- |
| `mini-syscore.elf` | `2e30b6f08391448d6f18a4a251856e1b46bf144cabb081f63d5f135b71acea39` |
| `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| `system/priv/lib/libSceFsInternalForVsh.sprx` | `bc467713182d689cce86bf696d4fdc190d07c465fe7cff3a10e77ef351bfdee4` |

Reproduce the static inspection with `llvm-objdump -d --no-show-raw-insn` on
these ELFs, resolving RIP-relative strings through their PT_LOAD file mappings;
use the call sites and helper ranges below, rather than attributing behavior
from an isolated string. Linked SCSI libraries contain many generic format and
crypto error strings which are not evidence of a boot operation.

**MEASURED OpenProspero:** the earlier private S24 runs
`/private/tmp/mini-s24/runs/mini-fixed` and `mini-final` reach AV exec, fail to
find the storage, and enter rescue without attempting SysCore exec. See
[t2-syscore-av-socket.md](t2-syscore-av-socket.md#s24-re-run--supervisor-to-fill)
for trace locations and limitations. No new VM or retail probe was run for
this documentation-only step.

## Exact mini mount arguments

**READ**, mini helper +0x4d10 (exfat), +0x5590 (checked UFS), +0x25420
(user preflight), and main sites listed next. The notation below specifies
**ordered key/value pairs**, flattened into alternating iovecs: N pairs means
`iovcnt=2*N`. Every quoted string includes its terminating NUL in `iov_len`
(`strlen+1`), including keys. `""` has a non-NULL address and length 1;
`NULL/0` has a NULL address and length 0. These are different inputs.

```text
E(device, destination, flags), iovcnt=18:
  "fstype"    "exfatfs"
  "fspath"    destination
  "from"      device
  "large"     "yes"
  "timezone"  "static"
  "async"     ""
  "ignoreacl" ""
  "dirmask"   "511"
  "mask"      "511"

U(device, destination), iovcnt=6, flags=0x10000000:
  "fstype" "ufs"
  "fspath" destination
  "from"   device

P (user preflight), iovcnt=16, flags=0x10000000:
  "fstype"          "ufs"
  "fspath"          "/user"
  "from"            "/dev/da0x13.crypt"
  "alloc_policy"    "zone"
  "nocrypt"         NULL/0
  "compressedfile"  NULL/0
  "inhibit_rebuild" NULL/0
  "dry_run"         NULL/0

F (final user mount), iovcnt=12, flags=0x10000000:
  "fstype"         "ufs"
  "fspath"         "/user"
  "from"           "/dev/da0x13.crypt"
  "alloc_policy"   "zone"
  "nocrypt"        "yes"
  "compressedfile" "yes"
```

For example `fstype` has length 7, `exfatfs` 8, `dirmask` 8, `511` 4,
`timezone` 9 and `static` 7. Do not substitute fstype `exfat`, decimal mode
`755`, POSIX mount options, or a NULL value for E's empty strings.
The exfat helper can omit both mask pairs (iovcnt 14); all the normal internal
calls below supply `"511"`. Retain the numeric vendor flag `0x10000000`;
this research does not assign it a native FreeBSD meaning. Flag value 1 is the
read-only mount bit; it is absent from U/P/F.

P is called with helper argument `0x3000`, selecting both `inhibit_rebuild`
and `dry_run`; successful preflight is explicitly unmounted before F.
F retries by dropping trailing pairs: counts **12, 10, 8, 6**, successively
without `compressedfile`, `nocrypt`, then `alloc_policy`. Each retains the
same syscall flags. A working implementation should support the full initial
request rather than depending on a degraded fallback.

## Normal boot order and internal device inventory

**READ** normal mode means no manufacturing, safe-mode or backup/restore
selection. Relevant inputs include `machdep.curr_manumode`,
`kern.init_safe_mode`, `kern.backup_restore_mode` and diagnostic NVS state.
`R` below is **1** normally. It becomes **0** only when both the
`machdep.rcmgr_intdev` getter (+0x3d7b0) and DIPSW 0 predicate (+0x26d30)
are true. This is not simply an IsDevKit test.

| Order / mini site | Device or source | Destination and exact request | Contents / access |
| --- | --- | --- | --- |
| 1, +0x1c85–1da4 | memory | `fstype=tmpfs,fspath=/system_tmp,mode="755",size="262144",inodes="512"`; count 10, flags 0 | Volatile, writable; failure logged. |
| 2, +0x229d | original AV ELF | Launch AV before disk setup | No storage substitution in the launcher. |
| 3, +0x2322, +0x2336 | `/dev/da0x8`, `/dev/da0x15` | Existence checks only, no mount here | Both required. Purpose/size of 15 is not established by these checks; do not label it swap from inference. |
| 4, +0x2378 | `/dev/da0x4.crypt` | E -> `/system`, flags R | Firmware `system/`; normally read-only. |
| 5, +0x23ac | `/dev/da0x5.crypt` | E -> `/system_ex`, flags R | Firmware `system_ex/`; normally read-only. |
| 6, +0x2460 | `/dev/da0x9.crypt` | U -> `/system_data` | Writable persistent system data; **not supplied** by this firmware tree. |
| 7, +0x2485, +0x27cd | `/dev/da0x13.crypt` | stat, clean check; P at +0x2839 when initialized; F at +0x2fa4 | `/user`, writable; persistent user/registry/application state is **not supplied**. |
| 8, +0x29f7 | `/dev/da0x14.crypt` | U -> `/eap_user` | Writable EAP data, **not supplied**. |
| 9, +0x2a40 | `/dev/da0x12.crypt` | E -> `/update`, flags 0 | Writable update staging, **not supplied**; a formatted empty staging FS is a proposal, not measured retail contents. |
| 10, +0x2a94 | sysctl | Read four-byte `kern.dmem.init_swap` status; new pointer NULL | Not an integer-zero write. Failure logs and continues. No size of partition 15 follows from this. |
| 11, +0x31b2 | memory | `fstype=tmpfs,fspath=/mnt,size="524288",inodes="2048"`; count 8, flags 0 | Volatile writable mount; used on the normal path too. Registry and BT setup follow. |
| 12, +0x3a71–3b7e | `/dev/da0x0.crypt` | E -> `/preinst`, flags R | Firmware `preinst/`; normally read-only. |
| 13, same sequence | `/dev/da0x1.crypt` | E -> `/preinst2`, flags R | No `preinst2/` in local input. A blank formatted FS is **ASSUMED**, requiring validation. |
| 14, +0x3c32 | `/dev/da0x3.crypt` | E -> `/eap_vsh`, flags 0, **conditional** | Requires intdev plus the IDPS predicate at +0x3ce60; skipped with intdev 0. No local contents. |
| 15, +0x3edb onward | original SysCore ELF | Normal service launch, socket fd 3 | Reached only after the storage/environment gates; see socket note. |

**READ** `find_hdd` (+0x54d0) does stat (syscall 188), then up to 1000
10-ms retries. Success is enough for this check: it does not test the node's
size, device type, partition GUID, encryption metadata or directory contents.
The mount helpers also wait for device presence. A regular file may satisfy
stat but does not implement subsequent block I/O or a filesystem mount.
Failure of the mandatory disk/mount checks takes teardown/rescue branches;
failing later preinst mounts can dismantle earlier mounts and reach standby
power-off. Do not treat the first successful `/system` mount as boot success.

**MEASURED local content**, regular-file byte sums, **not** image capacities:

| Firmware directory | Files | Bytes |
| --- | ---: | ---: |
| `system/` | 1027 | 686682008 |
| `system_ex/` | 725 | 395391191 |
| `preinst/` | 144 | 66958009 |

`preinst/common/font`, `preinst/priv/systembgm`, `preinst/priv/ime` exist.
`preinst2`, `system_data`, `user`, `update`, `eap_user`, `eap_vsh` do not.
Root `mini-syscore.elf`, `SceSysAvControl.elf`, and safe-mode executables stay
in the jail root; they are not a reason to put the entire firmware tree on
each partition. File counts do not establish required ownership, ACLs,
extended attributes, registry seeds or writable-state schemas.

## What `.crypt` and initialized storage must satisfy

**READ** normal mini passes the listed `.crypt` names to stat/open/nmount;
these internal mount sites do not create a crypt provider or install a key.
Keyed GEOM-crypt routines linked into mini concern external-storage paths;
their presence does not prove an internal boot key exchange. The plain
backing alias is **ASSUMED** compatibility with this reached path, not retail
encryption emulation. The UFS option `nocrypt` is a separate filesystem option
and does not turn an encrypted retail disk into plaintext.

**READ** `sceFsUfsCheckCleanFlag` (+0x25770) opens read-only and queries
`DIOCGSECTORSIZE` (`0x40046480`, four-byte output). It validates sector geometry
(nonzero, at least 512, bounded by `0x20000`), then reads
superblock data at byte **65536** (search table at VA `0x468da4`: 65536, -1).
The read size is `floor((sector_size + 0x55f) / sector_size) * sector_size`;
candidate offsets not divisible by the sector size are skipped. It checks magic
**0x19540119 at buffer+0x55c**, superblock-location metadata including +0x3e8,
and uses the byte at +0xd1 as the clean flag. A clean return is **exactly 1**;
zero, malformed metadata, short reads and errors fail the mandatory normal
mini UFS gates. A real consistent filesystem is required; writing these
three fields into a zero file is not a valid image. Whether native UFS2
creation also satisfies Sony zone/compression extensions remains unverified.
There is no fixed total-capacity or free-space threshold identified in mini's
normal mount path. There are geometry, clean-state and mount-success checks.

**READ** +0x27e5 reads **one byte at offset 0x22** from `/dev/iccnvs4`.
Zero selects initialized-user preflight P. Nonzero, missing device or a short
read goes to +0x2f22, which opens it read/write and **writes zero at 0x22**,
then takes the alternative user mount path. Thus clean UFS alone is not enough:
provide a coherent initialized NVS fixture, and do not silently use a missing
NVS node as normal initialization. Other diagnostic NVS fields must agree with
normal mode; arbitrary all-zero device behavior is not evidence of that.

**READ** no automatic mkfs call was found in mini's normal internal mount
failure branches: dirty/empty UFS is rejected into rescue. Its linked mkfs
(+0x204a0; wrapper +0x1fff3) is used by external-storage initialization
(+0x1f62d), not by these normal internal calls. Rescue, manufacturing and
backup/restore can take different actions and must remain unselected.
Do not infer safety for those modes from normal-path behavior.

**READ** suspend/resume additionally opens internal `.crypt` devices (9, 13,
6x0), uses media/sector ioctls (+0x5850: `DIOCGMEDIASIZE=0x40086481`, u64,
and `DIOCGSECTORSIZE`, u32) and CAM/ATA disk identity (+0x5900 onward).
It saves/checks `/system_data/hdmeta.dat` and `/user/hdmeta.dat`.
Stable disk identity and suspend state will need their own implementation;
plain naming plus first-boot mounts does not establish resume correctness.

## Later SysCore and ShellCore consumers

**READ**, with normal-boot and maintenance behavior distinguished:

| Consumer/site | Device, check or mount | Access, options, contents and consequence |
| --- | --- | --- |
| SysCore +0x4eb2, helper +0x1bb0 | `/dev/da0x9.crypt` -> `/mnt`, conditional intdev/assist path | U's three pairs, count 6, flags `0x10000000`, writable. Not a second mandatory normal retail mount. |
| SysCore early main | `/data` -> `/user/data` | `fstype=nullfs,fspath=/user/data,target=/data`, count 6, flags 0; writable. Existing S24 measurement in [t2-nmount](t2-nmount.md). |
| SysCore +0xaeb/+0xb0b | `/dev/da0x6x0.crypt` | Optional DIPSW 0x60/feature-selected trim/debug path; not a filesystem mount. Do not implement discard as an unconditional success on unrelated host media. |
| SysCore +0x32abb | `/dev/da0x6x0` | Raw crash/last-log storage, opened read/write; 16-KiB buffer and 512-byte records. No firmware directory or fstype identified. |
| SysCore +0xf93 | `/dev/sflash0s0x0` | Read-only plus vendor open flag, size/sector queries, speaker payload read then `/dev/spk` load; optional failure logs. Flash contents absent from firmware directory image. |
| ShellCore +0x3e5d62, +0x3e62ff; helper +0x3d6ea0 | `/dev/da0x8.crypt` -> `/app_tmp` | Clean check, possible **format**, then `fstype=ufs,fspath=/app_tmp,from=/dev/da0x8.crypt,budgetid=game`; count 8, flags `0x10000000`. `game` is a NUL-terminated string, length 5, not a binary budget ID. Writable scratch, not a firmware subtree. |
| ShellCore +0x441db0/+0x441f10 | `/dev/da0x9.crypt`, `/dev/da0x13.crypt`, destination passed by caller | UFS remount helpers: three basic pairs; user variant appends `alloc_policy=zone,nocrypt=yes` (6/10 iovecs). Flags `caller_flags \| 0x10000000`; these are not evidence of a second unconditional boot mount. Dirty check may call fsck. |
| ShellCore +0x60d340 (constant iovecs at 0x13ab880) | `/dev/da0x14.crypt` -> `/eap_user` | `fstype=ufs,fspath=/eap_user,from=/dev/da0x14.crypt`, count 6, flags **0x10000004**; writable, with additional flag 4. EAP filesystem helper, not an extra partition. |
| ShellCore +0x204510–20484f | 9 -> `/mnt/backup/system_data`; 13 -> `/mnt/backup/user` | Data-transfer/backup mode only: same 6/10 pairs, flags **0x10000001** (read-only mount). Dirty state invokes fsck **before** mounting; selecting a read-only mount does not make this entire path read-only. |
| ShellCore +0x58eb2e, helper +0x58e790 | 5 -> `/system_ex` | Exact E template above, count 18, flags 0: update/debug writable exfat remount. Keep update modes unselected. |
| ShellCore title starter | `/system_ex/app/<title>` -> sandbox `app0` | nullfs, `target`, flags 0; measured NPXS20001 example in t2-nmount. No new physical partition implied. |

**READ destructive scratch path:** ShellCore +0x3e5d62 calls the clean check
on `/dev/da0x8.crypt`. Dirty/error results, an incoming force flag, or a changed
marker cause +0x3e5dbc to call `sceHddFormatPartition(1, ["da0x8.crypt"])`.
Marker helper +0x3e6100 opens `/system_data/game/tempdata.dat` read-only,
requires an exact ten-byte read, and compares those ten bytes against the
caller's title identity. Missing/short/mismatched marker selects reformat.
There is a separate explicit format entry at +0x3e61b0. To avoid formatting
in a controlled title run, the scratch filesystem must be clean, the marker
must contain the exact caller's ten bytes (including its padding/termination),
and the caller must not request force. Do not invent the marker from a guessed
nine-character title string. Later title changes may intentionally format this
scratch partition. `/app_tmp` needs its own disposable overlay even when the
initial image is valid. An empty byte image is particularly unsafe here.

**READ free space:** ShellCore +0x401560 calls statfs with a 472-byte buffer.
The returned availability calculation is
`min((u64[+0x10] * u64[+0x30]) & ~0x7ffffff, u64[+0xb0])`:
128-MiB rounding plus a second cap. Do not assume the Sony field at +0xb0 has
the native host's struct meaning. At +0x3c5b0e, the `/user` check requires
**256 MiB + max((requested_MiB << 20) - existing_size, 0) bytes**; when the
request is nonzero, the preceding code derives a path and subtracts its size
if stat succeeds, otherwise zero. A zero request skips that stat. Flag 0x40
selects the 256-MiB-only case. Shortage returns `0x80a40010`; the accompanying
"Hdd empty" message describes insufficient space, not an instruction to mkfs.
Install/download/title operations have additional request-dependent checks;
no single universal image size follows.
Firmware file byte sums and sparse image apparent length cannot replace
working statfs/budget accounting. Record the cap and geometry from retail.

## Conditional, recovery and dynamically discovered storage

**READ** these names must be accounted for without claiming that all are
mounted during normal boot:

| Name | Userspace role; fstype/mount status |
| --- | --- |
| `/dev/da0x6x2.crypt` | Event-log partition wait in mini's rescue/manufacturing/backup paths (+0x1c21, +0x20d9, +0x2c9e, +0x2e83/+0x2eb1) and shutdown (+0x437e). No normal nmount found. Linked `sceEventLogInit`/+0x3f150 and Flush/+0x3f160 return zero in this mini; actual writes use `/dev/evlg1` (+0x3f170), reads evlg0/1. No filesystem, size, raw log format or firmware directory established. Do not guess exfat or populate from text logs. |
| `/dev/da0x6x0`, `/dev/sbram0` | Mini crashdump selection (+0x1ece onward), controlled by `kern.crashdump.dumpmode`/dumpinfo; raw copy, not a normal mount. SysCore also uses raw 6x0 as above. |
| `/dev/sflash0s1.cryptx40` | Mini diagnostic branch +0x47b1 reads a 512-byte header; no normal internal FS mount. Do not expose real host flash. |
| `/dev/da0x16.crypt` | ShellCore SMR-HDD information routine +0x614dbf–614e0e checks existence and labels the drive NEW/ORIGINAL; no mount here. Capacity/content unknown, not a demonstrated mandatory mini partition. |
| `/dev/da0x4b.crypt`, `/dev/da0x5b.crypt` | ShellCore updater alternate-bank table at VA 0x13da7a0 associates them with `/system`, `/system_ex`, `exfatfs`, and work paths `/update/diff_work/system{,_ex}`. +0xd975a0 checks the standby system_ex bank; +0xd97690 mounts the active 5/5b bank at `/system_ex` with the exact E template, count 18, flags 0 or 1 according to its argument. These are update/bank operations, not extra normal mini mounts. |
| `/dev/da0x2` | ShellCore updater package-to-device resolver table at 0x13da460 (entry 7), used by +0xd9a4d0/+0xd9a630. Raw destination, no filesystem or normal boot mount established. Do not initialize it from an invented firmware subtree. The same table includes 0.crypt, 1.crypt, 3.crypt and 4b/5b.crypt. |
| `/dev/sflash0s1.cryptx1` | ShellCore +0xcf7730–cf7763 opens read-only in a bounded flash-data routine; no normal filesystem mount shown. |
| `/dev/sflash0s0x32b`, `/dev/sflash0s0x33`, `/dev/sflash0s0x38`, `/dev/sflash0s1.cryptx2b`, `/dev/sflash0s1.cryptx3b`, `/dev/sflash0s1.cryptx40` | ShellCore updater device-resolver table (0x13da460 and preceding entries), raw update destinations, not filesystems populated from extracted `system/`. Keep updater modes unselected. |
| `/dev/da1s1` | Optional intdev/IDPS-selected USB +0x3d0f: `fstype=exfatfs,fspath=/usb,from=/dev/da1s1,large=yes`, count 8, flags 0. |
| `/dev/exfatfs/ORBISMANU` | Manufacturing `/usb` source, exfatfs. Keep manufacturing mode disabled; not required firmware storage. |
| `/dev/es0.crypt`, `es%d.crypt`, `/dev/%s.crypt` | External HDD provider creation/verification and mount `/mnt/ext0`; mini external-storage paths and FsInternalForVsh. Keys/GEOM control are actually involved here. Omit external HDD in the first internal-storage target. |
| `/dev/da0`, `/dev/da_all`, discovered `/dev/da*` | Whole-disk enumeration/management in ShellCore/FsInternal, not another firmware mount point. Whole-disk formatting/partition management is out of the normal mini mount target. |
| `/dev/cd0`, `/dev/cd1`, `/dev/cd0H3`, `/dev/cd1H3` | Optical/package sources, ShellCore and FsInternal; optional media. |
| `/dev/lvdI`, `/dev/lvd%u`, `/dev/lvd%d`, `/dev/md%u.crypt`, `/dev/md%u%s`, `/dev/md%u` | Dynamically attached logical/file-backed package or application images. ShellCore RNPS UFS images also check `/ufs.ver`; failed version checks can recreate images. These are later workloads, not fixed da0 partitions to fabricate from firmware directories. |

**READ** control interfaces visible in this userspace include `/dev/geom.ctl`,
`/dev/xpt0`, `/dev/pass%d`, `/dev/mdctl`, `/dev/pfsctldev`,
`/dev/gsched_bds.ctl`, `/dev/gsched_is.ctl`. Generic CAM enumeration builds
`/dev/%s%d`. They are control/attachment APIs, not directory-backed boot
partitions. Their presence in linked code is not permission to expose host
providers. Exact optional image formats and mount requests need a separate
workload trace before those modes are enabled.
SysCore also names `/dev/fuse`, `/dev/fuse0`, `/dev/fuse1` (filesystem service
interfaces) and `/dev/kratos_sbram` (debug SRAM); these are not da0 partitions.

## Jail and kernel requirements for a future implementation

**READ repository:** `config/devfs.orbis.rules` hides disks today;
`tools/build/jail.conf` mounts a filtered devfs, sets `allow.mount=false`,
`securelevel=3`, `enforce_statfs=2`. A nullfs jail root does not automatically
make host submounts visible inside it. `kernel/sys/compat/sce/sce_mount.c`
currently accepts at most **8 iovecs** and its filesystem support is not the
18-iovec exfat or 16-iovec user-preflight contract above.

**ASSUMED implementation plan:** attach only private image providers to this
VM. Expose jail-local retail aliases for 0.crypt, 1.crypt, 4.crypt, 5.crypt,
9.crypt, 12.crypt, 13.crypt, 14.crypt, both **8 and 8.crypt**, and 15; add
3.crypt only for the selected dev mode. Model raw/log 6x0, 6x0.crypt and
6x2.crypt separately when their formats are established. A raw/crypt sibling
must share a deliberate backing/offset mapping, not unrelated zero files.
Partition naming alone does not establish the retail physical offsets.

Nodes need cdev/block-provider behavior: bounded reads, read/write permissions,
geometry ioctls, coherent read-only aliases, and real mountable backing
filesystems. Preserve writable overlays for system_data/user/eap_user/update
and scratch. Expose initialized `/dev/iccnvs4` and the existing power/event-log
interfaces independently of disk data. Create mount-point directories in the
jail root with appropriate ownership. Extend bounded nmount parsing and the
specific tmpfs/exfatfs/ufs operations, including preflight/unmount semantics,
in the Sony prison; validate source allowlists, destination containment and
all option lengths. Do not globally enable jail mounts or unhide host disks.
statfs/getfsstat must report the mounted jail filesystems and usable capacities;
`enforce_statfs` must not accidentally hide their required accounting. Actual
Sony filesystem-option compatibility remains a prerequisite, not solved by
renaming a host device.

## Read-only retail probe proposal (not executed)

Unknowns below cannot be filled from the decrypted firmware tree. Use a small
native **userspace** probe on an already normally booted retail unit; no kernel
image, writes, remounts, fsck, format, discard, crypt creation, or mode changes.
Record firmware/build, normal/safe/manufacturing mode and errors per operation.
Do not mount an unmounted partition merely to inspect it.

1. Call `getfsstat(NULL,0,MNT_NOWAIT)` (Sony syscall 395), allocate count plus margin using the
   **Sony 472-byte statfs ABI**, then repeat bounded `getfsstat(...,MNT_NOWAIT)`.
   Record count and each record's source, destination, fstype, flags, block
   size, total/free/available blocks and files, fsid and raw numeric fields
   (especially +0xb0). Call statfs (396) separately on `/`, `/system`, `/system_ex`,
   `/system_data`, `/user`, `/eap_user`, `/update`, `/preinst`, `/preinst2`,
   `/eap_vsh`, `/app_tmp`, `/mnt/ext0` when mounted. This establishes real
   capacities, reserve/budget behavior, active mounts and read-only flags.
   It does **not** recover original nmount iovec options from mount flags.
2. For the fixed internal names above, `lstat`/`stat` (stat is 188) and record existence,
   mode, rdev and size. `open(O_RDONLY)` only where permitted, issue only
   `DIOCGMEDIASIZE` and `DIOCGSECTORSIZE`, close. Record errno independently.
   Compare raw/crypt siblings, including 8 and 8.crypt. This resolves geometry
   and device aliases without inferring partition capacity from st_size.
   If 15's role remains unknown, report it unknown; do not activate swap.
3. Optional bounded metadata read, only on already existing internal providers:
   reproduce the clean helper's sector-sized pread at 65536 and report only
   magic, clean byte and superblock-location fields, not user file contents.
   Record whether `.crypt` reads present plaintext filesystem metadata. This
   tests the alias assumption, not keys or encrypted/raw equivalence. For
   raw event/crash partitions, size/sector results first; do not invent their
   layout or dump arbitrary records.
4. `stat` the missing-data directories above and selected known required seed
   paths; collect names, ownership/modes and sizes with a bounded directory
   walk, excluding private user file contents. For initialized-state checks,
   read only NVS byte 0x22 and the relevant diagnostic mode scalar(s), report
   offsets/values/errors. For a controlled title run, inspect only the ten-byte
   `tempdata.dat` identity and the already running title ID; do not start a
   title to provoke formatting. Establish the marker's exact padding.
5. Capture read-only mount-call tracing on a separately authorized future boot
   if exact **additional** ShellCore/optional-mode iovecs are needed. Ordinary
   getfsstat cannot reveal NULL versus empty options, retry sequences or
   title-dependent thresholds. No optional/maintenance mode should be entered
   just to complete this census. Persistent seed schemas, event-log format,
   EAP contents, preinst2 contents, RNPS version and Sony UFS extensions remain
   explicit unknowns until supported by that evidence.

Use a fixed allowlist, bounded buffers and bounded reads; report JSON/text
results through the existing read-only collection channel. The only ioctl
allowlist is the two geometry getters. Do not run a broad shell script which
calls repair utilities, accesses arbitrary user files, or opens nodes O_RDWR.

## Proposed image production (no builder changes in this step)

**READ repository:** `tools/build/mkimage.sh` is not protected by the owner's
`tools/build/patches` / `tools/pins` restriction. It currently builds the VM's
native UFS root using `makefs -t ffs` with version 2 and wraps it with `mkimg`;
firmware is staged into the Sony root. That root is distinct from the future
retail-named storage. This step leaves all builders and protected paths alone.

**ASSUMED future builder design:**

1. Produce a manifest per provider: retail name and sibling aliases, fstype,
   source subtree, total bytes, sector size, writable policy, expected mount
   options, seed provenance and content hashes. Keep capacities configurable
   until the retail probe supplies them. Compute file data plus metadata and
   free-space reserve; `/user` must clear the measured request-dependent
   accounting gates above. Do not present file payload totals as disk sizes.
2. Stage `system/`, `system_ex/`, `preinst/` into separate trees with their
   **contents at the filesystem root**. Create actual exfatfs-compatible
   images with an appropriate exfat writer; `makefs -t ffs` mislabeled
   `exfatfs` will not work. Validate that our future exfat driver accepts the
   exact E options. Keep original firmware inputs immutable.
3. Build consistent clean UFS images for 9, 13, 14 and later 8, with verified
   sector geometry and Sony mount-option compatibility. Native makefs UFS2
   is a candidate requiring a guest validation, not a proven replacement for
   zone/compressed Sony UFS. Seed required persistent state only from measured
   fixtures; stop with an explicit missing-fixture error where none exists.
   An empty formatted preinst2/update image is an explicit experiment, never
   silently represented as a measured retail image.
4. Keep log/crash/NVS seeds separate from filesystem images. Do not format an
   unknown event partition as UFS/exfat. Provide a coherent initialized NVS
   byte and normal-mode profile. Treat scratch marker/force behavior as a
   per-title concern; preserve a disposable base and overlay for each run.
5. Attach providers through a VM-private disk/partition mapping and expose
   their retail names in jail devfs; backing files alone under `/dev` are not
   enough. Partition offsets may be synthetic where userspace does not test
   them, but must be documented **ASSUMED**, stable, nonoverlapping and bounded.
   Never alias a retail name to the VM host/root disk by discovery order.
6. Validate offline filesystem structure without changing the source images,
   then boot the original mini with trace capture and fresh writable overlays.
   Require its actual mount successes, no rescue/format/fsck branch, AV and
   SysCore exec, and a getfsstat snapshot before making mini the S24 default.
   Add later ShellCore/title runs only after scratch and data seeds are safe.

This plan does not claim firmware alone contains enough persistent state for
a full ShellCore boot. Missing seeds, retail capacities, filesystem extensions
and raw log formats remain concrete research dependencies; the usable S24
path stays direct in the meantime.

Validation for this change: Orbis host suite **642 tests, 8 skipped, PASS**,
including the CLI default/mini opt-in and original staging/overlay tests;
`python3 tools/contracts/contracts.py check` **PASS**; `git diff --check`
**PASS**, with the new untracked document checked separately using
`git diff --no-index --check /dev/null docs/research/t2-retail-storage.md`.

## Implementation

ADR-015 supersedes the proposed exFAT-driver design above. Step 2 implements
plain UFS2 providers, including the `exfatfs` compatibility alias, in
`tools/build/retail-storage.py`, `retail-storage-guest.sh` and `sce_mount.c`.
No retail keys, owner-console data, invented registry files or persistent NVS
blob are inputs. Firmware subtrees are read without modification; their
contents, rather than the enclosing directory, become each filesystem root.

The following capacities are **ASSUMED**, deliberately synthetic and
configurable with `RETAIL_SIZE_DA0X<number>` (bytes or `k`/`m`/`g`, binary
multipliers). These are independent disks: there are no invented partition
offsets or claims about retail geometry. Sector size is 512 bytes.

| Provider | Initial contents | Default capacity |
| --- | --- | --- |
| da0x4.crypt | original `system/` | 1536 MiB |
| da0x5.crypt | original `system_ex/` | 1024 MiB |
| da0x0.crypt | original `preinst/` | 256 MiB |
| da0x1.crypt | empty UFS2 | 64 MiB |
| da0x9.crypt | empty UFS2 | 512 MiB |
| da0x13.crypt | empty UFS2 | 2048 MiB |
| da0x14.crypt | empty UFS2 | 128 MiB |
| da0x12.crypt | empty UFS2 | 256 MiB |
| da0x8, da0x15 | zero-filled raw providers, purpose/format unknown here | 64 MiB each |

`makefs -t ffs -B little -o version=2 -o density=16384` creates the eight
filesystems. The builder rejects images unless the primary superblock at
65536 has UFS2 magic at +0x55c, `fs_sblockloc=65536` at +0x3e8 and clean byte
1 at +0xd1. These checks supplement real filesystem generation; they never
patch superblocks. Ownership is **ASSUMED** 0:0, subtree modes and symlinks are
preserved, and empty filesystem roots use 0755. The JSON manifest records
capacity/provenance, serial, source subtree, sector size and source-file
SHA-256 values. Inode density leaves free inodes even for empty images.
Capacities remain subject to the request-dependent statfs limits above.

`RETAIL_FIRMWARE=/path/to/11.00 tools/build/mkimage.sh <out>` also produces
`<out>/retail`. S24's `image` command sets this automatically, stages
`preinst/` alongside the existing direct-launch trees, and keeps the original
root mini and AV executables. For a focused build using an existing native
VM image, invoke `python3 tools/build/retail-storage.py <firmware> <retail-dir>
--makefs <bootstrapped-makefs>`. Outputs and decrypted inputs stay outside Git.

S24 `--launch mini --retail-dir <retail-dir>` attaches all ten providers with
explicit QEMU serials (`op-<retail-name>`) and per-disk `snapshot=on`. The
prison0 setup matches those serials, rejects duplicates, partitioned disks (including GPT-root aliases) and
mounted source disks, and creates transient GEOM labels with `glabel create`. Jail-local
`/dev/da0x*.crypt`, `/dev/da0x8` and `/dev/da0x15` are relative devfs links to
the exact `/dev/label/<name>` cdevs. Ruleset 100 exposes only those fixed
labels and the parent directory; underlying virtio disks, GPT/diskid aliases
and the root provider remain hidden. Source selection never uses enumeration
order. The configuration ISO also has its own serial because additional
explicit devices can change its disk number. Setup verifies every retail
link resolves to a character device inside Sony before launching mini.

The raw 8 provider deliberately has **no** `da0x8.crypt` filesystem alias.
Mini only checks raw 8/15 existence. ShellCore's later scratch formatting
workflow and ten-byte title marker are not implemented or fabricated by this
step; exposing zero raw 8 as a supposedly clean scratch filesystem would
misrepresent it. Suspend identity, crash/event logs and conditional EAP/dev
mode storage remain outside this normal boot experiment.

The kernel keeps the existing system-personality, jailed-root checks,
actual-prison-root requirement, vnode destination walk, mount tracking and
owned-only unmount/cleanup. It does not enable general jail mount privileges.
Disk requests require a fixed source/destination pair from the table above;
unknown options, duplicate keys, embedded NULs, unterminated or oversized
values, unsupported flags and arbitrary device sources fail. Parsing is
bounded at 18 iovecs. Both E variants (14/18 iovecs) consume `large=yes`,
`timezone=static`, empty-string `async`/`ignoreacl`, and optional paired
`dirmask=511`/`mask=511`. They mount native UFS **read-only**, including mini's
E(`/update`, flags=0), as required by ADR-015. Native statfs reports UFS.

U/P/F consume the numeric vendor flag `0x10000000` without giving it a native
FreeBSD meaning. `alloc_policy=zone`, `nocrypt` and `compressedfile` are
compatibility declarations only; there is no zone allocator, encryption or
compression. The latter two accept the observed NULL/0 flags or `yes` values.
`inhibit_rebuild` and `dry_run` accept only NULL/0. No rebuild/fsck is invoked.
`dry_run` performs a real **read-only** UFS mount, validating the filesystem;
mini owns the subsequent explicit unmount before F. U/F mount writable unless
the caller requests read-only. Mini's exact bounded `/system_tmp` and `/mnt`
tmpfs requests are supported as well. Mounted UFS/tmpfs objects participate
in the same identity-based teardown as existing nullfs/devfs mounts.

`iccnvs4` uses the existing ICC device lifecycle, descriptor holds and Sony
personality gate. Reading offset 0x22 yields the initialized byte **zero**;
0x23 is EOF, unrelated offsets fail with ENXIO and writes are refused. This
is a deliberately narrow immutable fixture, not arbitrary all-zero NVS.
No other diagnostic values are claimed. Writable filesystems initially have
only the UFS root directory: mini/SysCore must create their own directories,
registry settings and user state. Required seeds beyond this must be supported
by an actual userspace creation path or a future measured fixture, never an
owner-console copy. In particular, the builder does not seed `hdmeta.dat`,
`tempdata.dat`, users or registry databases.

### Focused implementation validation (2026-10-25)

**MEASURED OpenProspero**, private TCG VM, eight CPUs, original 11.00 mini,
no `--workaround`, clean backing-image snapshots. The base native image was
`~/src/orbkit-dev/obj/s24/image/openprospero.qcow2`; a replacement `orbis.ko`
was compiled/linked from this checkout into `/private/tmp/mini-s24/module`
and installed in a private boot overlay. No shared source, obj tree or image
was written. The focused command was:

```sh
MAKEOBJDIRPREFIX=/private/tmp/adr015/obj python3 tests/orbis/syscore_explore.py \
  --out /private/tmp/adr015 --private-lock run \
  --image /private/tmp/adr015/runs/mini-storage-serial/boot.qcow2 \
  --retail-dir /private/tmp/adr015/retail \
  --launch mini --label mini-storage-visible --wait 35
```

Results: `/private/tmp/adr015/runs/mini-storage-visible/`. `setup.txt` records
all ten serial/provider mappings and original ELF hashes. `trace.txt` records
successful raw 8/15 stats, both tmpfs mounts, **all eight retail filesystem
mounts**, and the **16-iovec P -> successful unmount -> 12-iovec F** sequence,
without dropping final user options. `iccnvs4` opens successfully and the
initialized path is selected. `final.txt` independently records actual UFS
mounts: system/system_ex/preinst/preinst2/update read-only and
system_data/user/eap_user writable. Native `df` from inside Sony sees usable
capacities, including **1,855,216 KiB available on /user**. Existing
`enforce_statfs=2` prints mount names as `[restricted]` and hides non-root
mounts from getfsstat enumeration; this is a remaining reporting limitation,
not a failure of pathname statfs or a reason to expose host mounts globally.

AV exec succeeds at trace-relative ~704 ms. Mini creates two socket pairs;
the SysCore child receives **fd 3** via `orbis_rdup`, then successfully execs
`/system/sys/SceSysCore.elf` at ~13.3 seconds. This establishes progress past
the storage gates and the original supervisor's socket handoff. It does not
establish a complete service boot: SysCore subsequently dies with **SIGILL**,
RIP `0x8001e900b`, mapped to `libSceSysmodule.sprx+0x100b`; `cores.txt` records
the registers and backtrace. Registry initialization reports
`sceRegMgrCntlStart failed 800d0219`; `kern.dmem.init_swap` remains missing,
and the parent later waits for absent `da0x6x2.crypt`. No raw log format is
invented to bypass that wait. AV remains alive until harness teardown.
The writable `/user` and `/system_data` trees remain empty in `files.txt`:
this run supplies no evidence that additional disk seed files are needed,
and failed registry service initialization is not resolved by copying console
data. See `terminal.txt`, `deci.txt`, `klog.txt` and `trace.txt` for context.

Two earlier diagnostic attempts found and fixed harness bugs: the ISO had
moved away from vtbd1, and the label directory needed its own devfs unhide
rule. The final run verifies links inside the jail before launching firmware.
The full original normal mount contract has therefore been exercised by mini
itself; a substituted mount-test executable was unnecessary.

Validation includes ASan/UBSan execution of the production parser and ICC
handlers, compilation against native FreeBSD kernel headers, real makefs
images (including escaped filenames/symlinks and empty filesystems), raw-zero
checks, serial/snapshot argument checks, and missing/duplicate/mounted-disk
refusals. Full host suite: **645 tests, 8 skipped, PASS**; contracts check: **PASS**;
`git diff --check` plus separate new-file whitespace checks: **PASS**.

## Mounted exec identity versus direct launch (2026-10-25)

**Result:** the `libSceSysmodule+0x100b` SIGILL was an executable-identity
regression at a native-filesystem/nullfs boundary. It was not an argv, empty
environment, fd-3, auxv, or rfork ABI assertion. Correcting the generic vnode
walk makes the original mini path select the existing SysCore system profile
and runtime. The policy values, firmware bytes, launch arguments, credentials
and jail permissions are unchanged.

### Which assertion fired

**READ, userspace only:** `libSceSysmodule.sprx+0x1000` is a fatal wrapper;
after its diagnostic call it executes `ud2` at +0x100b. The failing caller's
return address +0x2fdd identifies the fatal `0xa0020102` path at +0x2faa–2fd8.
In the preload loop, +0x3126 calls the module loader and +0x312b tests its
return for zero. On failure, +0x3139 calls +0x1b60, which returns true exactly
for module ID **3 (Fios2)**; +0x3140 then branches to that fatal path. The
adjacent predicate at +0x1b90 recognizes ID 4. Thus the exact condition here is
**a failed load of a mandatory preload**, specifically Fios2, not an illegal
CPU instruction in ordinary module code.

**MEASURED before fix:** `mini-identity-before/trace.txt` and the earlier
`mini-storage-visible/trace.txt` show the title `libkernel.sprx`, repeated 612
flags **0**, a failed 594 load of `/app0/sce_module/libSceFios2.prx` with
ENOENT, `mdbg_service(3, 0xa0020102)`, then SIGILL. The core retains module ID
3 in r13. The title runtime/flags select this application preload path;
SysCore is a system executable and should get the already configured system
runtime/preload instead. Existing 612 value 0x20 remains the explicitly
**ASSUMED** compatibility choice documented in `t2-proc-type-flags.md`.

### Exec comparison

**MEASURED:** optional `--exec-snapshot` adds bounded, read-only FBT observation
at `orbis_exec_setregs`, after the loader and native descriptor/argument setup,
before returning to userspace. It records up to 8 argv strings, 32 environment
strings, 32 auxv entries (stopping at AT_NULL), descriptors 0–11, all 72 appinfo
bytes, all 136 authinfo bytes and the Sony process prefix. Native CTF supplies
native structure layouts; the Sony prefix is generated from this checkout's
header. The initial failed run also records 598's procparam address/size.
The rebuilt module's Orbis syscall probes did not emit records in these
follow-up runs; their exec comparisons use FBT snapshots, SDT module maps,
procstat and firmware logs, rather than interpreting absent syscall records
as success. No DTrace runtime faults or drop reports were observed.

| SysCore input/state | Original mini, before fix | Direct launcher control | Original mini, after fix |
| --- | --- | --- | --- |
| argv | executable path, decimal AV pid (argc 2) | executable path only (argc 1) | same mini contract (AV pid 1325) |
| envp | NULL at exec; envc 0 | inherited guest login environment, envc 15 | still envc 0 |
| initial fds | 0/1/2 Sony console, read/write; 3 Unix stream socket installed by mini's rdup | 0 `/dev/null`, 1/2 harness output file; no fd 3 | same mini contract, fd 3 retained |
| appinfo | 72 zero bytes | 72 zero bytes | 72 zero bytes |
| authinfo | default/title: authid 0, caps[0] 0x2000000000000000, other words zero | exact existing SysCore profile, authid 0x3800000000000007 | full 136-byte blob matches direct |
| effective 610 type / 612 flags | 0 / 0 | 2 / 0x20 | 2 / 0x20 |
| runtime, handle 8193 | title `libkernel.sprx` | `libkernel_sys.sprx` | `libkernel_sys.sprx` |
| sandbox word at SysCore exec | empty | empty | empty |
| cwd / root | inherited `/tmp/s24w`, Sony prison root | `/tmp/s24w`, Sony prison root | unchanged; pwd_rdir equals pr_root, ABI root equals pwd_rdir |
| process creation | mini's rfork 0x1030 = RFPROC + RFMEM + RFCFDG; explicit stdio/socket installation, then exec with envp NULL | native jexec/exec from the harness, normal inherited descriptors/environment | same mini rfork and exec sequence |

The direct environment is guest-local: LOGNAME/USER=root, LANG=C.UTF-8,
PAGER=less, MAIL=/var/mail/root, the guest PATH, XDG_RUNTIME_DIR,
ENV=/root/.shrc, OLDPWD=/root, PWD=/tmp/s24w, TERM=vt100, HOME=/root,
SHELL=/bin/sh, MM_CHARSET=UTF-8, BLOCKSIZE=K. Mini's children inherit none of
these environment strings. Keeping that difference still boots SysCore after
the vnode fix; no environment variable was invented to bypass the assertion.

Auxv has the same loader/executable scalars: AT_ENTRY=0x434f50,
AT_BASE=0x800000000, AT_PHENT=56, AT_PHNUM=10, AT_PHDR=0,
AT_PAGESZ=16384, AT_NCPUS=8, AT_USRSTACKBASE=0x7fffffffc000 and a 2-MiB
AT_USRSTACKLIM. AT_ARGC/AT_ENVC correctly differ (2/0 versus 1/15), with
corresponding vector/stack addresses. The runtime variants share a base
address, so matching AT_BASE alone did not establish matching runtime code.

**READ plus measured mapping:** all runs execute the identical SysCore ELF
SHA-256 already listed above, at base 0x400000. Its PT_SCE_PROCPARAM is 96
bytes at relative VA 0xd8000 (mapped 0x4d8000), with the same relocation
inputs and SDK word 0x11008001; its file-byte SHA-256 is
`9fbe882d5aea0aaec4d728cb1c453098f670ab4868c3fe97b2d319fd0af038d0`.
The failing title runtime's 598 calls return 0x4d8000/96. The system runtime
does not emit an equivalent observed 598 call here; equality of its initial
process-parameter mapping follows from the identical mapped executable,
not from an invented 598 measurement or a claim about later mutable bytes.
Appinfo is freshly zeroed at exec; only explicit budget membership and the
sandbox word have transfer paths. Mini's failed budget creation did not
supply an explicit budget overriding the image policy.

### Generic kernel correction and regression tests

`sce_authinfo_policy` resolves the executable and prison root to backing
vnodes before its ancestor walk. With a separate UFS `/system` mounted on a
nullfs Sony root, crossing the UFS mount returned a **nullfs covered vnode**.
Walking that vnode's view parents included `/jails/sony` before reaching the
backing root, so the constructed path missed `/system/sys/SceSysCore.elf` and
silently selected the default title profile. Direct launch from the root
underlay did not cross this mixed boundary and matched correctly.

`sce_authinfo_relpath` now applies VOP_GETLOWVNODE to every referenced covered
vnode before continuing the walk. It still requires reaching the caller's
backing prison root, checks doomed/unmounted crossings, releases all vnode
references and defaults on errors. This fixes native filesystems above
nullfs views generally, including system_ex/app0 source identity, without a
mini-name rule, inherited-authinfo shortcut, extra policy entry, string-prefix
jail stripping, or broader native privileges. 607 shares the same resolver.

The new native-filesystem-over-nullfs regression failed against HEAD before
the fix. Tests exercise backing roots `/` and `/tree`, listed and unknown
executables, failed/missing lower-vnode results, outside-root sources and
reference balance. A second regression feeds this mount topology through the
production authinfo and actual imgact runtime-selection block, proving system
runtime selection while unknown children retain the title runtime. Existing
mount, nested-nullfs/ShellUI, chroot, rename and unmount tests remain passing.

### Focused re-runs and current service boundary

**MEASURED OpenProspero**, private TCG VM, 8 CPUs; no `--workaround` flags.
The new module was compiled/linked into `/private/tmp/mini-s24/module/orbis.ko`
and installed using `--module` in a private boot overlay. The existing shared
native image, firmware input, FreeBSD source and protected build paths were
not changed. Results are under `/private/tmp/adr015/runs/`:

| Run | Launch and duration | Result |
| --- | --- | --- |
| `mini-identity-before` | HEAD boot overlay, mini, exec snapshot, 20 s | reproduces title profile and Sysmodule SIGILL |
| `mini-identity-fixed` | replacement module, mini, exec snapshot, 60 s | all requested services exec and survive to harness teardown |
| `direct-identity-control` | same replacement-module boot overlay, direct default, exec snapshot, 60 s | SysCore starts with correct system profile; waits in IPMI connect because AV was not started; no child service exec |
| `direct-identity-av` | same overlay, direct plus explicit `--pre /SceSysAvControl.elf:3`, exec snapshot, 45 s | comparable service boot with AV present; no inherited mini socket fd |

The fixed mini run uses the original ADR-015 image providers in fresh QEMU
snapshots and the original mini/AV bytes. Its `final.txt` records:

| Component | Fixed original mini path | Direct with explicit AV prelaunch |
| --- | --- | --- |
| SysCore | exec ~13.2 s, system preload completes, main/service dispatcher alive (28 threads); original fd 3 present | main/service dispatcher alive (28 threads), no inherited AV socket fd |
| SysAvControl | mini execs it ~1.1 s; 5 threads, kqueue/AV-setting/IPMI waits at final snapshot | prelaunched by harness; 5 threads, comparable waits |
| GnmCompositor | exec ~14.3 s with `-release -dummy`; 3 threads, kqueue and camera waits; both compositor socket paths exist | exec succeeds; same arguments, 3 threads and socket paths |
| ShellCore | exec ~14.4 s; system profile/runtime, 253 threads, active service/job queues and IPMI waits | exec succeeds; 253 threads, comparable queues/waits |
| ShellUI | original NPXS20001 exec ~17.9 s through app0/chroot; measured authid 0x380000000000000f retained, nonempty launch word, 2 threads | NPXS20001 exec succeeds; same two-thread wait boundary |

In both service boots ShellUI's main thread waits in `sema_wait`, while
`ScePSMModuleLoader` waits in `ipmi_connect`/`ipmi_await`. This establishes
process/service startup, not a completed rendered UI. Existing unsupported
network-control/sysctl/device operations remain; no remaining wait is
misrepresented as resolved. None of these five processes dies from the old
Sysmodule SIGILL before harness teardown. During teardown a newly spawned
SceVencProxy produces a separate SIGBUS core; its late startup after sibling
kills is recorded in `trace.txt`/`cores.txt`, not treated as a complete-boot
result. The direct default remains direct;
the AV-prelaunch control is explicitly separate from that default.

The now-running firmware creates first-boot state itself: `files.txt` includes
`/user/data/sce_logs/log.bin`, user temporary/appmeta/bgft directories, and
`/system_data/priv/system_log/database/sl_performance.db` and related system
directories. The backing images started empty; none of this state was seeded
from an owner's console. The earlier empty-tree result describes the failing
pre-fix run only.

Validation: full host suite **648 tests, 8 skipped, PASS**; native kernel-header
compilation and replacement-module link **PASS**; contracts check **PASS**;
`git diff --check` and the new observer-file whitespace check **PASS**. Private trace/core details stay
outside the repository; only addresses, conditions and observations are recorded
here, not Sony disassembly or binary bytes.

## S24 re-run (r77-mini, 2026-10-25)

Run `obj/s24/runs/r77-mini`, image from branch commit 381099a, `--launch mini`. MEASURED: the original
mini-syscore mounts the retail-named partitions, launches SceSysAvControl and SceSysCore with the
fd 3/4 socket pair, and the whole stack comes up as in direct mode: SysAvControl sets DISPLAY 0x8,
SysCore 0x2/0x40/0x200, GnmCompositor 0x4, ShellUI passes PSM initialisation. The run ends at the
same boundary as direct mode: SysCore's daemon watchdog requests shutdown because VdecProxy and
VencProxy dump cores (op-mol.30). From here mini-syscore is the S24 default.
