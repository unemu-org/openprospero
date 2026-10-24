# T2 — confined Orbis nmount (378) and unmount (22)

2026-10-24; PS4 11.00; branches `t2/nmount`, extended by `t2/nmount2`.
No retail kernel code was read.
**READ** means original Sony userspace under
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00`, described below in our own words.
**MEASURED** means the supplied S24 records or explicitly identified FreeBSD
VM results. **ASSUMED** marks compatibility policy, rather than retail semantics.

## Complete S24 r50 call census

Capture: `~/src/orbkit-dev/obj/s24/runs/r50-ipmi46/{trace,terminal}.txt`.
There are **285** individual `nosys 378` events: **1** from SysCore (PID 1050)
and **284** from ShellCore (PID 1056). There are exactly two source/destination
pairs. Every occurrence is listed, with physical trace and terminal lines,
in [t2-nmount-calls.csv](t2-nmount-calls.csv). The CSV matches each process's
ordered events to its ordered terminal reports; it does not infer a shared
clock for terminal output. All original calls fail with errno 78 / ENOSYS.

| Caller and purpose | Option pairs, in order (READ) | Flags / iovec count (READ) | Occurrences and paths (MEASURED) |
|---|---|---|---|
| SysCore: publish the writable data directory under the user tree | `fstype=nullfs`, `fspath=/user/data`, **`target=/data`** | `0`, **6** | Once: trace:1104 / 6410 ms; terminal:8 |
| ShellCore ProcessStarter, reached through the LNC ShellUI launch: make the unpacked system application directory visible as its sandbox's app0 | `fstype=nullfs`, `fspath=/mnt/sandbox/NPXS20001_000/app0`, **`target=/system_ex/app/NPXS20001`** | `0`, **6** | 284 attempts: trace:5677 / 12755 ms through :334661 / 318878 ms; terminal:158 through :19919 |

`from` is **absent** in both original reached iovec arrays. It is the native
nullfs synonym to which this adapter translates `target`; accepting it directly
is ASSUMED compatibility policy. `flags` is the third syscall argument, not an
iovec option. The trace did not copy iovecs: option names, types, counts and
flags above are READ reconstructions of the matching userspace path, not
measured iovec dumps. Repeated terminal reports name the same NPXS20001 pair;
there is no third mount hidden among the retries. r45's earlier 51 failed
app0 attempts are consistent with this longer run, not an additional call
shape ([r45 E6](t2-diag-r45.md)).

The key lengths in both arrays are seven bytes including NUL. Values include
NUL too: SysCore's type/source/destination lengths are 7/6/11; ShellUI's are
7/25/32. Each amd64 iovec occupies 16 bytes. No tmpfs request is established
by this capture.

## S24 r54: application sandbox devices

**MEASURED OpenProspero:** `obj/s24/runs/r54-sbx/trace.txt:5623,7473,8674`
shows ShellCore pid 1057 calling 378 with four iovecs and flags zero, returning
EINVAL. `klog.txt:1` reports the old minimum-count rejection.
`terminal.txt:168–172` identifies `fstype=devfs`, `target=(null)`,
`fspath=/mnt/sandbox/NPXS20001_000/dev`, then processMount/mount error
`0x80020016` and initializeMountRoot error `0x80940006`. The destination
is created immediately before the call and removed after failure.

| Option pairs, in order (READ) | Source | Destination (MEASURED) | Flags/count (READ and MEASURED) |
|---|---|---|---|
| `fstype=devfs`, `fspath=/mnt/sandbox/NPXS20001_000/dev` | **None**: neither `target` nor `from` exists | `/mnt/sandbox/NPXS20001_000/dev` | `0`, **4** |

**READ Sony userspace, in our own words:** in the same 11.00 ShellCore image
fingerprinted below, initializeMountRoot calls its sandbox-type query at
+0x31ef60, then supplies the `devfs` and `/dev` strings (+0xf0dfea,
+0xf0dff0), a NULL source and zero flags to +0x3169b0 at +0x31efd0.
That helper appends `/dev` to its application's sandbox root and calls
processMount at +0x316ad8. ProcessMount (+0x316d00) creates the destination,
adds the terminated `fstype` name/value, then `fspath` name/value. The NULL
source skips its `target` pair; the non-union branch, unset budget selector
(-1) and false role flag add no other pairs. +0x317245 sends the vector to
the nmount import (+0xe1e420). The key lengths are 7/7 and value lengths
6/31 bytes including NUL, respectively; amd64 iovecs are 16 bytes.
No original code listings or bytes are reproduced here.

**READ conclusion:** the requested retail filesystem here is **devfs**,
the application's device namespace. This request neither mounts the sandbox
root itself nor requests tmpfs, a source-backed nullfs root, PFS or a package
filesystem. The root directory was already prepared. Devfs setup precedes
the type-dependent root-table mounts. **MEASURED-CONSOLE** in
[t2-fs-sandbox-type.md](t2-fs-sandbox-type.md#retail-probe-result-2026-10-24):
the owner's 607 probe returned sandbox byte zero for NPXS20001; that probe
does not measure retail devfs contents or privileged ShellCore's full reply.

**ASSUMED compatibility policy / ADR-010:** use native **devfs**, with
its `ruleset` option supplied internally from a locked snapshot of the original jail's
`pr_devfs_rsnum` before borrowing mount credentials. Zero (unfiltered) is
refused with EPERM. Host-configured ruleset 100 is the existing Sony device
policy; native devfs also applies per-prison device visibility on lookup.
No userspace ruleset/source controls or general jail mount permission are
added. This uses the existing FreeBSD filesystem, with no new service.
Retail device contents are not claimed equivalent to the implemented subset.

Only exactly `fstype=devfs` plus `fspath`, with flags zero, is admitted.
The destination must pass the existing path validator and have the form
`/mnt/sandbox/<one nonempty component>/dev`; this component is not a new
title-identity claim. Extra/duplicate fields, source aliases and all flags
are refused, as are other destination shapes. Namei remains jailed even
through symlinks. Nosuid/nocover, mount publication identity tracking and
busy-unmount behavior are the same as for directory aliases. Lifecycle
cleanup admits owned devfs in addition to owned nullfs, removes children
before fixed devfs/root, and still refuses either filesystem when foreign.
All other filesystem requests retain their prior refusals.

**MEASURED FreeBSD candidate check:** the initial nullfs-over-jailed-`/dev`
candidate passed mount, filtering and open checks, but `/dev/null` writes
failed. Native device file operations consult the opened vnode's device
identity; this revision's nullfs upper vnode does not supply it. That
candidate was discarded. Native devfs is required for functional device I/O;
the final VM validation below includes an actual null-device write.

## Userspace reading and conditional callers

Addresses are image-relative ELF virtual addresses; the separate runtime
load bias must be added when debugging the running process.

- **READ SysCore +0x9fd…+0xa83:** after creating `/user/data`, builds three
  pairs on its stack and calls its nmount import at +0x90840 with count six
  and zero flags. The literal at +0x92296 is `target`, not `from`. The source
  and destination literals are +0x92290 and +0x92270. Its error report names
  those directories and the ordinary errno.
- **READ ShellCore +0x3d6ae0…+0x3d6d0a:** the ProcessStarter mount helper
  prepares the destination directory, builds `fstype`, `fspath`, `target`
  from its string arguments and forwards its flag argument. The no-package
  application path at +0x3dfa27/+0x3dfb8b supplies zero flags; the normal
  directory-backed system-application branch selects `nullfs`. The report
  after the import names the source and destination seen in S24. Other
  callers of this helper also use flags 1 (read-only) or 4 (no-exec); the
  adapter preserves those native meanings.
- **READ ShellCore's embedded SceLncService helpers +0x313720 and +0x316d00:**
  also construct mount vectors. The former selects `target` for non-union
  aliases and `from` for unionfs. The latter may additionally attach `ro`,
  `budgetid=bigapp/miniapp`, or `role=data`, depending on its arguments.
  These are separate conditional routes, not additional observed S24
  requests. Unknown options are refused rather than silently discarded.
- **READ original libkernel_sys +0x18a0:** its exported NID
  `3YnXspQNyw8` makes syscall **378** with the three incoming arguments;
  the failure branch enters its common errno path. It supplies no fstype,
  path rewriting, implied flags, or extra option pairs. Both executable
  import symbols name that NID. The supplied ordinary `libkernel.sprx`
  and `libkernel_web.sprx` have no export with this NID; their similarly
  positioned functions are not nmount wrappers. The system runtime is the
  provider loaded by S24 (trace:387, :1457 onward).

For completeness, direct calls to that import in these two executables were
also inspected. The following is a **READ static call-site census**, not a
claim that these conditional operations happened in S24. `argument` means
no concrete runtime value exists in the supplied records. The first table
and CSV are the complete concrete invocation inventory.

| Image-relative call site | Constructed request / purpose, outside the two reached uses |
|---|---|
| SysCore +0x13da | `fusefs`; `fspath` and optional `from` from arguments, flags 0. Opens `/dev/fuse`; its template includes empty `private`, `__private`, `allow_other`, `sync_unmount`, `__sync_unmount`, plus the key `subtype=` with value `dummy`, and key `max_read=` with value `262144`. These are FUSE-specific options, not directory aliases. |
| SysCore +0x1b2d, +0x1c82 | `ufs`, `fspath=argument`, `from=discovered HDD path`, flags `0x10000000`; disk filesystem setup helpers. |
| ShellCore +0x1a814c | `ufs`, `/mnt/ext_tmp`, external-device `from`, `alloc_policy=zone`, `nocrypt=yes`, flags `0x10000000`; AutoMounter's external-HDD probe. |
| ShellCore +0x2045ce | `ufs`, `/mnt/backup/system_data`, `from=/dev/da0x9.crypt`, flags `0x10000001`; DataTransfer backup view. |
| ShellCore +0x2047b8 | `ufs`, `/mnt/backup/user`, `from=/dev/da0x13.crypt`, `alloc_policy=zone`, `nocrypt=yes`, flags `0x10000001`; user backup view. |
| ShellCore +0x30e1c3 | Argument vector/count/flags, with a special `fspath` rewrite below `/mnt/`; LNC's generic vector forwarding helper. |
| ShellCore +0x3138ad | LNC string helper described above; argument fstype, destination, source, flags. |
| ShellCore +0x317245 | LNC service helper described above; argument fstype/paths/flags and conditional budget/role/ro options. |
| ShellCore +0x3d6d0a | ProcessStarter helper described above; three pairs and forwarded flags. Includes the measured app0 path. |
| ShellCore +0x3d6fac | `ufs`, argument `fspath`/`from`, `budgetid=argument`, flags `0x10000000`; ProcessStarter's disk-backed application view. |
| ShellCore +0x3d712a | `unionfs`, argument `fspath`/`from`, flags 1; ProcessStarter's overlay helper. |
| ShellCore +0x42d1a3 | `ufs`, argument `fspath`/`from`, flags `0x10000000`; RNPS application's UFS check/mount helper. |
| ShellCore +0x441ea0, +0x442057 | `ufs`, restore destinations selected by arguments, `from=/dev/da0x9.crypt` or `/dev/da0x13.crypt`; flags `0x10000000` plus conditional read-only bit. User variant also uses `alloc_policy=zone`, `nocrypt=yes`. |
| ShellCore +0x58e993 | External FAT-family helper: argument fstype/paths/flags; `large=yes`, `timezone=static`, `async`, `ignoreacl`, and conditional directory/file masks. |
| ShellCore +0x5fc07b | `ufs`, argument destination, `from=/dev/mdN[.crypt]`, flags `0x10000000`; memory-disk filesystem setup. |
| ShellCore +0x60d38c | Six-element vector from storage-manager state, flags `0x10000004`; storage remount/retry path, with runtime vector contents absent from S24. |
| ShellCore +0x60e2f5 | `ufs`, `/mnt/ext0`, external crypt-device source, allocation/crypt/removable options; external-storage mounting. |
| ShellCore +0xd97897 | `exfatfs`, `/system_ex`, `/dev/da0x5.crypt` or `/dev/da0x5b.crypt`, FAT-family size/timezone/mask options; alternate system storage. |
| ShellCore +0xd9bc7d | Argument fstype/from/fspath, `dirmask=511`, `fixed_create_time=argument`, timezone/UTC-offset options, flags 0; FAT-family mount helper. |

This is four SysCore and eighteen ShellCore direct import call sites. Runtime
values of conditional device/budget paths are intentionally not invented.
Neither a `tmpfs` literal elsewhere in a module nor a dormant disk helper
justifies substituting tmpfs for one of the observed nullfs directory aliases.
Disk filesystems, FUSE, unionfs, PFS/package mounts, budget options and storage
remounts remain unsupported. They fail closed with an error and the standard
rate-limited diagnostic if called; there is no fallback filesystem.

## Adapter and privilege scope

**ASSUMED policy, implemented in `sce_mount.c`:** only a Sony process with an
existing non-title authinfo profile, effective uid zero, and a jail may use
378 or 22. The jail's root must be a filesystem mount point; process root, jail
directory and alternate root must all match that jail root. This matches the
existing sony nullfs-root lifecycle. An ordinary-directory jail is refused.
The existing path-based authinfo trust model remains: a supervisor must
protect system executables from replacement. This change does not establish
cryptographic identity or repair the current shared writable root layout.

The adapter copies a bounded even vector (4–8 entries) and every name/value
before mounting. Directory aliases accept exactly `fstype`, `fspath`, and one of
`target`/`from`; duplicate names, duplicate source aliases, missing fields,
embedded NULs, unterminated or overlong strings, extra options and unsupported
flags give EINVAL. Bad pointers give EFAULT. Directory aliases require
`nullfs`; other complete source-bearing type requests give EOPNOTSUPP.
The source-less devfs exception and stricter shape are described above.
Absolute non-root paths are required;
explicit dot components, recursive `jails` components, the literal `/dev`
namespace, backslashes, whitespace and control bytes give EPERM. Remaining
name lookup and mount errors propagate.

The native mount receives kernel-owned strings and only the validated flags
(read-only, no-exec, nosuid), plus mandatory **nosuid and nocover**. Both source
and destination lookups use the process's jailed `p_pd` directories. Absolute
symlinks and parent traversal inside symlink targets still resolve against
that root. Paths are never prefixed with a host string and re-resolved in
the host namespace. `nocover` prevents mount stacking and covering the root
or devfs, including through changed symlinks: requiring a mounted jail root
is what makes that protection apply to the jail root itself.

**READ native FreeBSD mechanism:** `vfs_domount()` normally checks
`PRIV_VFS_MOUNT`, and `vfs_domount_first()` checks the jail's filesystem allow
flag. A MAC grant alone cannot bypass the earlier prison denial.
`sys_orbis_nmount()` instead duplicates the current credential, changes only
that duplicate's prison reference to prison0, borrows it in **the calling
thread only** for `kernel_mount()`, then restores the original credential
and drops the duplicate on both success and failure. The filesystem name,
paths and flags have all been validated before that scope. The process
credential, all other threads, jail parameters, jailed lookup roots and
native syscall dispatch are untouched. Native jailed mount/unmount remain
refused. No general `allow.mount`, `allow.mount.nullfs` or `allow.mount.devfs`
is granted.

## S24 r51 cleanup and data-tree correction

Capture: `~/src/orbkit-dev/obj/s24/runs/r51-nmount-icc/{trace,terminal}.txt`.
**MEASURED:** trace:1103–1104 shows `mkdir("/user/data", 0777)` returning
EEXIST, then trace:1105 shows the `/data` -> `/user/data` nmount returning
ENOENT. The destination exists. The run's `files.txt` contains `/user/data`
and its children but no `/data` tree. Its `s24.conf` has no workarounds;
`guest.sh` supplies `/data` only under the optional `userdirs` workaround.
Together with the image/lifecycle setup this identifies the missing **source**
`/data`, rather than a missing target or an nmount path translation failure.

Chapter 07 assigns writable directories to the supervisor/jail tree, not
kernel path emulation. `mkimage.sh` installs `orbis-jail.sh` as the boot jail
lifecycle. Its prepare worker now creates `/data` and `/user/data` **through
the mounted jail root**, before starting Sony processes. This is ordinary
persistent writable storage in the existing step-1 shared nullfs tree;
preexisting contents survive recreation. No tmpfs substitute, dump mutation,
or mkdir in the syscall is introduced. The full supervisor tree described
in chapter 07 remains separate work. The VM probe no longer creates either
directory, so a missing source can no longer be hidden by its fixture setup.

**MEASURED:** LNC reports `unmount : 0x4e(0x8002004e)` for
`/mnt/sandbox/NPXS20001_000/app0` at terminal:173, followed by
`remains in FsSandbox root` at :182. The old dispatch withholds syscall 22.
The UNIMPL trace's zero arguments do not establish the actual unmount flags.

**ASSUMED unmount policy:** system Sony jail root and identical process/jail/
alternate-root requirements as nmount; titles and non-root system callers
get EPERM before any user-memory access. Only zero flags are accepted
(EINVAL for force, by-fsid, recursive, deferred or other flags). The path
uses the same bounded absolute-path validation as nmount and native jailed
namei, including absolute symlink confinement. Bad pointers give EFAULT;
lookup errors propagate. A non-mount-root leaf, jail root, the fixed `/dev`, or any
foreign mount is refused with EPERM. Mount 21 remains withheld/ENOSYS.

The locked resolved vnode must name an adapter-owned mount object **and**
its recorded fsid. A reference is taken before releasing the vnode; no
second pathname lookup or textual mount-table match selects the mount.
Only the calling thread borrows the temporary mount credential for
`dounmount()`, then restores its jailed credential on success and failure.
Busy mounts return EBUSY and remain tracked. Successful unmount events erase
the record; a foreign replacement at the same path does not inherit ownership.
The host lifecycle still releases aliases left at jail stop. Native jailed
mount/unmount remain refused, and no jail allow flags change.

The privileged image now asserts EPERM for title-profile 378/22, and EFAULT/
EINVAL argument validation for a system profile at the SysCore policy path
in the nmount group. All its other privileged-call assertions are retained.
The nmount probe exercises both measured aliases through busy failure,
unmount, absent-content verification and remount, plus foreign replacement,
non-root denial, root/devfs denial, malformed arguments and smaller-jail
symlink confinement. The runner retains its unknown-type/traversal log checks; dedicated low-rate
probes separate them from the shared diagnostic throttle's refusal burst.
The production identity helper runs under ASan/UBSan
against foreign roots, non-root leaves and a reused mount object with a new
fsid. The lifecycle host test verifies directory provisioning before jail
creation and data preservation across stop/recreate.

## Lifecycle

The `/etc/orbis-jail` wrapper uses the host-only
`kern.sce.mount_lifecycle` control. The adapter preallocates a tracking record
before mounting; the native mount-publication event records the actual mount
object and filesystem ID. The unmount event removes that identity before it
can be reused. Preparation checks structured kernel mount records for stale
mounts. Release validates the whole snapshot, refuses foreign descendants
(including unowned nullfs), and removes adapter-owned descendants before the
fixed devfs and root mounts. Each removal uses a held mount object reference;
no mount-table text, octal decoding or host pathname lookup participates.

Busy mounts are retried within the existing 90-second deadline. The last
completed error remains available if the next retry is interrupted. The lock,
timeout, descendant reaping and prohibition on forced unmounts remain.
Foreign fixtures must be removed by their owner before jail stop. The adapter
also refuses backslashes, whitespace and control bytes in input paths: neither
measured caller requires them. Structured cleanup remains safe when benign
input symlinks resolve to such names.

## Validation

The `nmount` runner group uses our own Sony-typed executable at the real
SysCore/ShellCore policy paths, saves/restores any original binaries, and
performs the READ option shapes against small marker files. These are
FreeBSD guest measurements of this implementation, not a successful original
Sony service boot. It checks content, duplicate mounts, read-only enforcement,
title denial, malformed vectors, unknown options/type/flags, traversal,
recursive host prefixes, native errors and continued native jail restrictions.
An additional jail with a dedicated nullfs root and an external host sentinel
checks both absolute source/destination paths, an escaping symlink and a root
symlink. A plain-directory jail is refused. Stop/recreate removes every alias,
and both measured requests work again; the final restored jail has no aliases.
The calling thread also remains unable to set the hostname after mount success
and failure. Low-rate refusals are checked for kernel diagnostics.

Host lifecycle tests additionally exercise mount identity with backslashes,
whitespace and newlines, foreign mount refusal, child ordering, busy unmounts,
creation rollback, query failures, deadlines, worker reaping and restart.
`test_nmount.py` executes the production string/path helpers under ASan/UBSan,
including full-buffer unterminated values and copy faults whose diagnostics
must stay terminated. Injected backup and partial-install failures check that
only completed backup decisions are restored, including absent originals. The
guest additionally mounts through benign symlinks onto hostile names and checks
that stop removes every jail mount while a symlink-directed host sentinel mount
survives. It compiles the production adapter against generated native
vnode headers, compiles the Sony probe and verifies that contract 378 selects
this runnable group. The full module is compiled and linked with the existing
OPENPROSPERO kernel build flags entirely in `/private/tmp`.

**MEASURED initial validation (FreeBSD VM, 2026-10-24, before review fixes):**

- `python3 -m unittest discover -s tests/orbis`: **560 tests, OK, 5 skipped**.
  None of the four new nmount tests was skipped.
- `python3 tools/contracts/contracts.py check`: **365 syscalls, 34 structs, OK**.
- `git diff --check`: **passed**.
- Module: **40 translation units compiled and linked** with the existing
  real OPENPROSPERO kernel build flags; no upstream source modification.
- `TMPDIR=/private/tmp PERSIST=1 IMAGE=/private/tmp/nmount-vm/openprospero.qcow2 python3 tests/orbis/run.py
  --out /private/tmp/nmount-vm --no-build --no-image --only nmount`:
  **10/10 runner checks and 74 probe assertions passed**, including all, explicit
  unknown-type/traversal diagnostics, smaller-jail confinement, same-thread
  privilege restoration, and stop/restart cleanup. Exit **5**, as expected
  for a passing focused run. The probe is our own Sony-typed program; the
  original services' integration rerun remains the supervisor's section below.
- At most two scratch images existed together (read-only payload UFS plus
  writable qcow2 overlay over the existing read-only base). Both were deleted
  after verification. No network device was contacted.

Built module SHA-256:
`c6a1d0decf3bf19b0cc70685cb534d0f870ceeee5e84fcbf57f70cf73fb4032d`.
Built Sony probe SHA-256:
`2c93653b7a4ac06d903a1b0e910bd5158715f7891df43c0156776192d7b68cf6`.
The focused runner intentionally returns 5 for a passing partial run; only
its selected live contract is evaluated, not the full merge gate.

**MEASURED review-fix validation (2026-10-24):** 562 host tests passed
(5 skipped), 112 contract unit tests passed, contract check passed (365
syscalls, 34 structs), and `git diff --check` passed. The full 40-unit module
build passed. The focused `nmount` VM run passed 10/10 runner checks and 94
probe assertions, including hostile canonical destination names and survival
of the host sentinel mount. The runner returned 5 for the passing partial run.
Scratch payload and overlay images under `/private/tmp` were deleted.

Review module SHA-256:
`6989b00fd9223a36c41ededd90073da415ae43dcea4003301563682fa9da413e`.
Review probe SHA-256:
`b5de700dee24efa6f4082941e6a88a4c2266d3e5a5638983492f3a246210b5c5`.

**MEASURED r51 follow-up validation (2026-10-24):**

- `python3 -m unittest discover -s tests/orbis`: **563 tests, OK, 5 skipped**.
- Contract unit suite: **112 tests, OK**; `python3 tools/contracts/contracts.py check`:
  **365 syscalls, 34 structs, OK**. `git diff --check`: **passed**.
- Production module: **40 translation units compiled and linked** with the
  existing OPENPROSPERO kernel flags, in `/private/tmp`.
- Focused VM: `TMPDIR=/private/tmp PERSIST=1
  IMAGE=/private/tmp/nmount-fix-vm/openprospero.qcow2 python3 tests/orbis/run.py
  --out /private/tmp/nmount-fix-vm --no-build --no-image --only privileged --only nmount`:
  **11/11 runner checks, 191 guest assertions, zero failures**. Exit **5** is
  the expected passing-partial result. The original unknown-type/traversal
  diagnostic assertions remain enabled. Clean shutdown completed without a
  panic, and both live contracts (22 and 378) passed their named checks.
- The disposable overlay had `/data` deliberately removed before the test
  boot; jail preparation supplied it and `/user/data` before the probes.
  Stop/recreate retained the data while removing every adapter alias.
- Scratch payload UFS and writable overlay were deleted after QEMU exited.
  Logs remain under `/private/tmp/nmount-fix-vm/`. The base image was read-only.

Follow-up SHA-256: module
`6bc13e021970743d294f45aaf38c7d05d1487973e8c0da2a90f0568ce84c08e0`;
nmount probe
`b4ad14e2669440733d1203064fd96f0892be9b117c86b2cf3b688b175d437c0d`;
privileged probe
`7fa75747601442b4026d0a8172c327a5541d559f207bc6feba85fb778219f586`.

## Original Sony integration status

S24 r51 reached real app0 mounts and then syscall 22 cleanup failures, and
exposed the missing `/data` source described above. The focused VM fixtures
validate these fixes; original Sony startup after these corrections has not
been rerun here. ShellUI launch and the next service failure require that
separate integration capture.

Successful mount fixtures do not establish ShellUI launch, graphics or T2
acceptance. New request shapes need their own userspace evidence and tests.

## nmount2 validation (2026-10-24)

**MEASURED FreeBSD / host**, scratch `/private/tmp/op-nmount2`:

- `TMPDIR=/private/tmp python3 -m unittest discover -s tests/orbis`:
  **580 tests, OK, five skips**. The six nmount host tests are not skipped.
  Production shape/string helpers run under ASan/UBSan; production cleanup
  checks owned devfs, foreign devfs/nullfs, identity reuse and child ordering.
- `python3 -m unittest discover -s tools/contracts`: **112 tests, OK**.
  `python3 tools/contracts/contracts.py check`: **365 syscalls, 34 structs,
  OK**. `git diff --check`: passed.
- All **42** module translation units compile and link with the existing
  OPENPROSPERO kernel flags, using read-only FreeBSD source/build inputs.
- Focused command:

  ```sh
  TMPDIR=/private/tmp IMAGE=/private/tmp/op-nmount2/openprospero.qcow2 \
    QEMU=/private/tmp/op-fs-sandbox/qemu-offline.py PERSIST=1 \
    python3 tests/orbis/run.py --out /private/tmp/op-nmount2 \
      --no-build --no-image --only nmount
  ```

  **10/10 checks, 243 guest assertions, zero failures**; exit **5** is the
  expected passing partial run, not a full merge gate. The fixture checks
  device I/O, hidden host memory/I/O/disk nodes, Sony devices, zero-ruleset
  refusal, extra/source/ruleset/duplicate/malformed options, flags and path
  restrictions. Smaller-jail native devfs and absolute destination symlink
  tests pass, including refusal to cover the jail root. Busy removal retains
  ownership; successful unmount restores the underlying directory. Native
  jailed mounts/unmounts remain refused and thread privileges are restored.
  Stop removes every owned descendant, restart has no stale mounts, and all
  three request shapes succeed again. Existing nullfs tests remain enabled.
  Native devfs statfs masks flags other than MNT_IGNORE, so the mount-table
  check verifies its type; the adapter still supplies mandatory nosuid/nocover.
- Clean shutdown, uptime **one minute**. The QEMU wrapper removes network
  devices/backends and adds `-nic none`. Scratch payload UFS and writable
  qcow2 overlay, plus private payload staging, were deleted. The backing
  image and normal build outputs were not changed. Logs remain in the scratch
  directory: `host-tests.log`, `contract-tests.log`, `contracts-check.log`,
  `module-build.log`, `vm-run.log`, `results.log`, `console.log`, `cleanup.log`.

Final module SHA-256:
`55d9788103d53ad86dd668ef597c51066a9e7c350609966d78d189ec831e7f63`.
Sony-typed nmount fixture SHA-256:
`3e70c0aaf36773afd557e78017b31f2b57397db79469e98d25b465a725a7fe15`.

## S24 re-run — supervisor to fill

No original Sony S24 re-run was performed for `t2/nmount2`. Record the run
directory, ShellCore pid, four-iovec devfs result, subsequent processMount
requests, cleanup results and next launch boundary here. In particular, do
not infer successful initializeMountRoot or ShellUI launch from our synthetic
FreeBSD fixture. Root-table nullfs requests reached after this devfs mount
may require separate evidence and policy review.

## Proposed chapter 07 amendment (not applied)

> Orbis syscall 378 admits bounded, validated nullfs directory aliases from
> Sony system profiles running as root in the personality jail. Titles cannot
> mount. The jail retains `allow.mount=false`: only this adapter borrows mount
> credentials for its native kernel mount, with jailed source and destination
> lookup roots preserved. Both r50 directory-alias requests use `target`: SysCore
> aliases `/data` at `/user/data`, and ShellCore's ProcessStarter aliases
> `/system_ex/app/NPXS20001` at `/mnt/sandbox/NPXS20001_000/app0` for ShellUI.
> LNC also requests a source-less devfs at its application's sandbox `/dev`;
> that exact zero-flag shape mounts native devfs with the jail's nonzero ruleset.
> Native nullfs supplies the content view and requested read-only/no-exec
> semantics; nosuid and nocover are mandatory. Unknown types/options, unsafe
> paths and remount flags are refused with diagnostics. No tmpfs, unfiltered-device,
> unionfs or package-filesystem fallback is implied.
>
> Orbis syscall 22 permits system Sony jail root to remove only an adapter-
> tracked mount identity reached through jailed namei, using zero flags.
> Titles, foreign mounts and force/by-fsid requests are refused. The lifecycle
> provisions persistent `/data` and the `/user/data` mountpoint before launch.
>
> The jail root is itself a mount point. Its lifecycle wrapper owns all
> adapter-created descendant nullfs/devfs mounts by mount identity, removes them
> before devfs/root at stop, retries ordinary busy unmounts under its existing deadline, and refuses stale
> mounts at restart. The current shared host-file layout and system-identity
> provisioning remain separate supervisor responsibilities.

## Input fingerprints (SHA-256)

| Input | SHA-256 |
|---|---|
| S24 r54 trace.txt | `a615acfcbcc2983480910ea4016a95ec78c0285fa44504a209fe0433c227688b` |
| S24 r54 terminal.txt | `b87fab62af2ffce7c57d6960d93b466749896b0dd0b4f32231028ae9d957bd29` |
| S24 r54 klog.txt | `65ee8ced1b21e421820d6d212680a1fdde798f27a522933497cb0c51516557f8` |
| S24 r51 trace.txt | `d8fe806d29ff600bcf0fc4aae4238f753d4dc7313864089b4b870fdf2fdb5d8d` |
| S24 r51 terminal.txt | `5cb8a459598bf7e5f5182ab9937f2b0e4981414f8b287d37bc3e9c8eb1e80448` |
| S24 r50 trace.txt | `b0829d6093c24f5329ffbd6acd31459a7410533de8f28f771932ea3e187a2158` |
| S24 r50 terminal.txt | `49d47006022348fd3f0f9343a65d45eb8a133dd0613c73dc2f86aca699ee9268` |
| SceSysCore.elf | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| SceShellCore.elf | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| libkernel_sys.sprx | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| libkernel.sprx | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
