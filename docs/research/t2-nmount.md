# T2 — confined Orbis nmount (378) and unmount (22)

2026-10-24; PS4 11.00; branches `t2/nmount`, extended by `t2/nmount2` and `t2/sandboxview`.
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
are refused, as are other destination shapes. Source lookups remain jailed; destination components refuse
symlinks. Nosuid/nocover, mount publication identity tracking and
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

## S24 r56: type-0 application views

**MEASURED OpenProspero:** `obj/s24/runs/r56-jailtree/terminal.txt:154–178`
reaches NPXS20001 initialization with sandbox type zero. The first launch uses
`B=/mnt/sandbox/NPXS20001_000` and `R=yqDfRmVrtg`; the destination is
`B/R/...`, not a fixed title-wide common/priv path. Later attempts have other
10-character random components (for example `lxWbi7OZt1` and `GaxDu0hRYD`).
Neither that random word nor `NPXS20001` is a kernel authorization token.
The trace summary counts **11,480** ShellCore nmount requests, with **861**
EINVAL failures: 287 launches × 40 requests, of which three fail per launch.
Terminal reports and klog identify the three as `/system/common/cert`,
`/system/priv/bgdc_ro`, and `/system_ex`; klog names rejected option `ro`.
The other 37 requests include app0 and devfs plus 35 successful directory views.

**READ Sony userspace, in our own words:** ShellCore initializeMountRoot at
+0x31f2c5 walks ten 16-byte entries at +0x139a5b0: common and priv roots
under `/preinst`, `/preinst2`, `/system`, `/system_data`, and `/user`.
Type zero includes both common and private entries (private entries are
skipped for sandbox types greater than one). +0x3198a0 enumerates actual
child directories, skips dot entries/non-directories, and supplies each
source and `/<random>/common/<child>` or `/<random>/priv/<child>` to the
mount helper. This is a directory-dependent table, not a hardcoded list of
certificate/bgdc aliases. Empty or absent roots add no mounts. The supplied
run reaches `/system/common`, `/system/priv`, `/system_data/common`,
`/system_data/priv`, `/user/common`, and `/user/priv`; the preinst roots add
no reached child views. The 18-entry table at +0x139a490 is separate root
layout/filtering data, not eighteen unconditional nullfs requests.

+0x316d00 creates the destination recursively (mode 0775) before building
`fstype`, `fspath`, `target`. For source prefixes `/system/`, `/system_ex`,
and `/preinst`, +0x316ee7…+0x317030 adds key `ro` (length 3 including NUL)
with a **NULL pointer, zero-length value**. It is not the string `"true"`.
The syscall flag argument remains zero. No `nosuid`, budget or role option
is supplied on these reached type-0 routes. The requested flags are therefore
RW by default, or RO through this extra iovec pair; mandatory adapter nosuid
is additional policy. ProcessStarter's earlier app0 route still uses six
entries and flags zero, without `ro`, despite its `/system_ex/app/...` source.
Devfs still uses four entries, flags zero and no source. The trace records
counts/flags for failures, paths through mkdir and terminal reports, and
aggregate nmount totals; it **does not dump every successful request's iovecs**.
Options for those requests are READ reconstructions, not measured iovec bytes.

The following is the complete **38-view reached set** for the first r56
launch. All are nullfs with `target=<source>`, flags zero; RO rows add the
empty `ro` pair (eight iovecs), RW rows have six. Destinations are relative
to `B` defined above. The accompanying [replay table](../../tests/orbis/nmount_views.csv)
records each mkdir's physical trace line and five separately labeled static
continuations. In addition, app0 is `/system_ex/app/NPXS20001 -> B/app0`
(RW, six iovecs, flags zero), and the source-less devfs is at `B/dev`.

| Source | Destination below B | Requested mode |
|---|---|---|
| `/system_tmp` | `system_tmp` | RW |
| `/system/common/cert` | `R/common/cert` | RO |
| `/system/priv/bgdc_ro` | `R/priv/bgdc_ro` | RO |
| `/system_data/common/mms` | `R/common/mms` | RW |
| `/system_data/priv/becore` | `R/priv/becore` | RW |
| `/system_data/priv/bgdc` | `R/priv/bgdc` | RW |
| `/system_data/priv/cache` | `R/priv/cache` | RW |
| `/system_data/priv/event` | `R/priv/event` | RW |
| `/system_data/priv/home` | `R/priv/home` | RW |
| `/system_data/priv/nui_data` | `R/priv/nui_data` | RW |
| `/system_data/priv/messages` | `R/priv/messages` | RW |
| `/system_data/priv/team_chat` | `R/priv/team_chat` | RW |
| `/system_data/priv/mms` | `R/priv/mms` | RW |
| `/system_data/priv/error` | `R/priv/error` | RW |
| `/system_data/priv/drm` | `R/priv/drm` | RW |
| `/system_data/priv/party` | `R/priv/party` | RW |
| `/system_data/priv/settings_app` | `R/priv/settings_app` | RW |
| `/system_data/priv/system_log` | `R/priv/system_log` | RW |
| `/system_data/priv/ime_data` | `R/priv/ime_data` | RW |
| `/system_data/priv/vshlog` | `R/priv/vshlog` | RW |
| `/system_data/priv/remoteplay` | `R/priv/remoteplay` | RW |
| `/system_data/priv/music_player` | `R/priv/music_player` | RW |
| `/system_data/priv/gls` | `R/priv/gls` | RW |
| `/system_data/priv/workaround_ctl` | `R/priv/workaround_ctl` | RW |
| `/system_data/priv/hid_config_service` | `R/priv/hid_config_service` | RW |
| `/system_data/priv/netev` | `R/priv/netev` | RW |
| `/system_data/priv/voice_and_agent` | `R/priv/voice_and_agent` | RW |
| `/system_data/priv/license` | `R/priv/license` | RW |
| `/system_data/priv/pbtc` | `R/priv/pbtc` | RW |
| `/system_data/priv/appmeta` | `R/priv/appmeta` | RW |
| `/user/common/playready` | `R/common/playready` | RW |
| `/user/temp/common_temp` | `R/common_temp` | RW |
| `/system_data/nobackup/temp/sqlite/system` | `R/sqlite` | RW |
| `/system_data/nobackup/temp/becore` | `R/becore` | RW |
| `/user/av_contents` | `av_contents` | RW |
| `/user/bgft` | `bgft` | RW |
| `/user` | `user` | RW |
| `/system_ex` | `system_ex` | RO |

**READ continuations, not reached in r56:** after successful `/system_ex`,
NPXS20001's type-0 ShellUI route constructs the following normal views. The VM
checks these independently before replaying the reached set: some are nested
inside an alias of their own source, which native nullfs can reject as a
self-cover (EDEADLK). The general authorization rule does not bypass native
filesystem safety checks or turn redundant mounts into success.

| Source | Destination below B | Requested mode |
|---|---|---|
| `/system_ex/common_ex/lib` | `R/common_ex/lib` | RO |
| `/system_data/settings` | `system_data/settings` | RW |
| `/system_ex/vsh_asset` | `system_ex/vsh_asset` | RO |
| `/user/temp/fsroot_temp/NPXS20001_000` | `Temp` | RW |
| `/mnt/rnps` | `mnt/rnps` | RO (MNT_RDONLY=1, six iovecs, no `ro` pair) |

**READ detail:** +0x2e6870 indexes the application-type name table after
adding one; ShellUI is application type **1**, distinct from sandbox type **0**.
Consequently its normal Temp and read-only RNPS branches are relevant.
+0x315ec0 constructs Temp's source using `/user/temp/fsroot_temp/` and the
sandbox-root basename; +0x321ea6 mounts it at `B/Temp` after creating it.
+0x321f9e requests `/mnt/rnps` with syscall flags 1. `/user/appmeta` belongs
to a different application-type branch and is not a ShellUI view.

The same function conditionally supplies `/update -> B/update` when its
platform-mode checks permit it (RW, six entries, flags zero). Removable
storage entries depend on attached devices; none is established by r56.
Developer/host, parent application, other-title special cases and other
sandbox types in this function are not NPXS20001's measured view inventory.
They must not be counted as successful or reached r56 mounts. No absent
runtime device paths or optional mode values are invented here.

**ASSUMED compatibility policy, implemented:** a non-title Sony system
profile, effective uid zero, mounted jail root and matching process/jail/ABI
lookup roots are still required. Nullfs destinations must have the spelling
`/mnt/sandbox/<nonempty name>_<exactly three decimal digits>/<nonempty suffix>`;
the suffix can have any depth. Sources can be any existing jailed directory
that passes the existing hostile-name validator. The earlier `/data ->
/user/data` pair remains the sole nullfs exception outside that destination
shape. The direct sandbox devfs rule remains as documented above. Input
strings, including both nullfs paths, retain all prior hostile-name refusals.
Destination spelling is checked before component-by-component NOFOLLOW
resolution and vnode ancestry validation against the held sandbox root.
The checked destination vnode is mounted directly. Source symlinks remain
jailed, and stop uses mount identities.

Only an empty `ro` value is newly accepted, for nullfs; a nonempty value,
duplicate key, `rw`, `budgetid`, `role`, export and other unknown fields are
refused. RO from either that option or MNT_RDONLY is preserved; existing
MNT_NOEXEC/MNT_NOSUID input bits remain supported, and nosuid/nocover are
always supplied. The caller creates **all destination directories beforehand**,
as LNC does; missing source/destination yields native lookup failure, a
non-directory yields ENOTDIR. The syscall creates no directories. Tracking,
explicit unmount identity checks and child-before-parent jail-stop cleanup
are unchanged. Native jailed mount privileges remain disabled.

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
  The r56 section above establishes the reached empty-`ro` route; budget
  and role branches are still separate conditional routes. Unknown options are refused rather than silently discarded.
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
`target`/`from`, optionally the zero-length `ro` flag; duplicate names, duplicate source aliases, missing fields,
embedded NULs, unterminated or overlong strings, extra options and unsupported
flags give EINVAL. Bad pointers give EFAULT. Directory aliases require
`nullfs`; other complete source-bearing type requests give EOPNOTSUPP.
The source-less devfs exception and stricter shape are described above.
The r56 destination-shape restriction above also applies to directory aliases.
Absolute non-root paths are required;
explicit dot components, recursive `jails` components, the literal `/dev`
namespace, backslashes, whitespace and control bytes give EPERM. Remaining
name lookup and mount errors propagate.

The filesystem receives kernel-owned options and only validated flags
(read-only, no-exec, nosuid), plus mandatory **nosuid and nocover**. Source
lookup uses the process's jailed `p_pd` directories, including absolute
symlink targets. Destination lookup walks one component at a time with
**NOFOLLOW**, starting at the held jail root and then the held
`/mnt/sandbox` vnode. Symlink components return ELOOP. The `/user/data`
exception also refuses destination symlinks. After resolution, an ancestry
walk through parent vnodes and `mnt_vnodecovered` must reach the held root;
an ancestor moved outside it during lookup is refused. The exact referenced
vnode is passed to the mount adapter; its global pathname is only a statfs
label and is never resolved again. `nocover` refuses mount roots and stacking.

**READ native FreeBSD mechanism:** `vfs_domount()` checks `PRIV_VFS_MOUNT`,
and `vfs_domount_first()` checks the jail's filesystem allow flag. A MAC
grant alone cannot bypass the prison denial. `sys_orbis_nmount()` duplicates
the current credential, changes only that duplicate's prison reference to
prison0, and borrows it in **the calling thread only** for `sce_mount_vnode()`.
This narrow adaptation of native `vfs_domount_first()` retains the VFS
publication, rollback, sequence-counter and event protocols while accepting
the checked vnode directly. The original credential is restored on return.
Process credentials, other threads, jail parameters, jailed source lookup
roots and native syscall dispatch are untouched. Native jailed mount/unmount
remain refused; no general jail mount permission is granted.

**ASSUMED resource policy:** at most **512 pending or published mounts per
jail**, comfortably above the measured 38 views plus earlier mounts per
launch for several concurrent applications. Reservation and counting share
one mutex. A record holds a prison reference so jail identity cannot be
reused; failure and successful unmount return the slot. Exhaustion returns
**ENOSPC**, using the measured callers' existing mount-error propagation
path. EMFILE would misdescribe a per-process descriptor limit; this bound
and error choice are compatibility policy, not measured retail limits.
Host tests race 32 requests for the last slot, check independent jail budgets,
and exercise cancellation, publication and unmount recovery.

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
measured caller requires them. Structured cleanup is tested independently
with hostile mount names; destination symlinks are now refused.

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
guest additionally refuses benignly spelled symlinks onto hostile names and
checks that stop removes every jail mount while the external host sentinel
mount survives. The smaller jail creates its source-confinement destination
and checks its underlay and unmounted state after each refused source. It compiles the production adapter against generated native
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

## Sandbox-view validation (2026-10-24)

**MEASURED FreeBSD, our Sony-typed fixture:**

- `TMPDIR=/private/tmp python3 -m unittest discover -s tests/orbis`:
  **582 tests, OK, 5 skipped**. Final fixture refinements also passed all
  **6 focused nmount host tests**, including ASan/UBSan production helper
  checks, native kernel-header compilation and guest probe compilation.
- `python3 -m unittest discover -s tools/contracts`: **112 tests, OK**.
  `python3 tools/contracts/contracts.py check`: **365 syscalls, 34 structs, OK**.
  `git diff --check`: passed.
- **42 module translation units compiled and linked**, using the existing
  real OPENPROSPERO kernel flags with all outputs under `/private/tmp`.
  No upstream FreeBSD, build patches or pins were changed.
- `TMPDIR=/private/tmp PERSIST=1
  IMAGE=/private/tmp/op-sandboxview/openprospero.qcow2
  QEMU=/private/tmp/op-fs-sandbox/qemu-offline.py python3 tests/orbis/run.py
  --out /private/tmp/op-sandboxview --no-build --no-image --only nmount`:
  **10/10 runner checks, 681 guest assertions, zero failures**. Exit **5**
  means passing partial coverage, not the full merge gate. Clean shutdown
  completed with uptime **1m1s** and no panic.
- All **38 reached views** mounted, exposed their source content, rejected
  stacking, enforced requested RO/RW behavior, explicitly unmounted, then
  remounted for stop cleanup. The **5 READ continuations** were tested
  independently, including the six-iovec MNT_RDONLY RNPS request. Host mount
  records confirmed nosuid and requested modes for every reached view.
  Both earlier aliases, filtered devfs/device I/O, title/non-root refusal,
  outside-jail and absolute-symlink source confinement, outside-sandbox
  destination refusal, malformed names/options, unknown options, and
  missing/non-directory inputs passed. Native jail mount privileges stayed
  disabled. Stop removed every owned descendant, preserved the foreign host
  sentinel, and restart/replay/second stop had no stale mounts.
- The scratch installer supplied `/data` and `/user/data` in the underlay,
  matching current mkimage's layout responsibility; the lifecycle no longer
  provisions them dynamically. The CSV is installed by the normal payload
  builder, and the guest refuses a missing/incomplete inventory.
- The QEMU wrapper removed networking. The scratch payload UFS, writable
  qcow2 overlay and payload staging were deleted after shutdown. The backing
  image was read-only and unchanged. Logs remain in `/private/tmp/op-sandboxview/`.

Final module SHA-256:
`85780f827a4d373491bdcfe8c813b2e40af91b8b7debcd7d1afd7f4196c8a009`.
Final nmount probe SHA-256:
`caa30fbc09e3b6c75e3cf907e70c0df23ebd4994c62c8ce284c3e5b8c631fb4e`.

## S24 re-run — supervisor to fill

No original Sony S24 re-run was performed for `t2/sandboxview`. The supplied
r56 run is input evidence from before this change. Supervisor: record the
new run directory, ShellCore pid, cert/bgdc_ro/system_ex results and RO flags,
post-system_ex continuation results (including native self-cover errors),
cleanup, and next launch boundary here. The focused synthetic FreeBSD fixture
does not establish successful original initializeMountRoot or ShellUI launch.

## Sandbox review hardening validation (2026-10-24)

- Host suites: **583 Orbis tests** (five pre-existing skips), **71 experiment
  tests**, **112 contract-tool tests**; focused nmount tests rerun after the
  final VFS adapter change. ASan/UBSan traversal doubles deterministically move
  an ancestor outside the sandbox during lookup and require refusal. Quota
  doubles race 32 requests for the last slot and verify exhaustion, independent
  jails, cancellation and unmount recovery.
- All **42 module translation units** compiled and linked using the real kernel
  flags. Native VFS publication, rollback, devctl and mount events are retained
  in the vnode-taking adapter without changing FreeBSD sources or patches.
- `python3 tools/contracts/contracts.py check` and `git diff --check`: passed.
- Focused VM: **10/10 runner checks, 684 guest assertions, zero failures**;
  exit 5 denotes passing partial coverage. The complete view replay, source
  confinement with an existing destination, symlink refusals, filtered devfs,
  stop/restart and second replay passed. Clean shutdown; no panic.
- Scratch was confined to `/private/tmp/op-sandbox-review`; disk images and
  payload staging were deleted after shutdown. Logs remain there. No original
  Sony launch was rerun and the changes remain uncommitted.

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
> For application views, nullfs accepts any existing directory inside the jail
> at a caller-created destination spelled `/mnt/sandbox/<name>_<3 digits>/...`,
> at any depth; the rule does not enumerate source paths, titles or random words.
> LNC's ten common/private enumeration roots and fixed views remain userspace
> policy. Its zero-length `ro` option becomes MNT_RDONLY, alongside the syscall
> read-only bit. Unknown or valued flag options fail closed. The only nullfs
> exception outside the sandbox shape is `/data -> /user/data`. Source symlinks
> remain rooted in the jail. Destination components refuse symlinks, ancestry
> is checked against a held sandbox root, and the checked vnode is mounted.
> Native nullfs supplies the content view and requested read-only/no-exec
> semantics; nosuid and nocover are mandatory. Unknown types/options, unsafe
> paths and remount flags are refused with diagnostics. No tmpfs, unfiltered-device,
> unionfs or package-filesystem fallback is implied.
>
> Orbis syscall 22 permits system Sony jail root to remove only an adapter-
> tracked mount identity reached through jailed namei, using zero flags.
> Titles, foreign mounts and force/by-fsid requests are refused. The image
> underlay supplies persistent `/data` and the `/user/data` mountpoint before
> launch; LNC creates its application view mountpoints before each nmount.
>
> The jail root is itself a mount point. Its lifecycle wrapper owns all
> adapter-created descendant nullfs/devfs mounts by mount identity, removes them
> before devfs/root at stop, retries ordinary busy unmounts under its existing deadline, and refuses stale
> mounts at restart. The current shared host-file layout and system-identity
> provisioning remain separate supervisor responsibilities.

## Input fingerprints (SHA-256)

| Input | SHA-256 |
|---|---|
| S24 r56 trace.txt | `39bdb1bf50a78fb8d67f7936fc29d5705e8bf18aa4f318879e24f7eaf1092cc3` |
| S24 r56 terminal.txt | `ae4c21cfbb567ad659f84dfea56a4549aaa5ce3658e4c08aebbc2930fc748068` |
| S24 r56 klog.txt | `cb200d35d63ccf7e75638dac22db6a0fcd79538ba03693804f098c06cfab6c80` |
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
