# S35 — TemporaryData scratch storage

op-1y2.22.1, PS4 11.00. Clean-room userspace reading only; no Sony kernel
was read, dumped or disassembled. Host tests do not establish board acceptance.

ShellCore's `stat /dev/da0x8.crypt failed: 2` / `0x80c20006` precedes
`TemporaryDataMount` failure for CUSA05952. The previous storage experiment
deliberately exposed only raw partition 8 ([t2-retail-storage](t2-retail-storage.md)).

## Userspace contract

READ, offsets relative to the original 11.00 userspace images:

- ShellCore +0x3e5dbc and +0x3e61b0 call its linked `sceHddFormatPartition`
  (+0xd4f970) with count 1 and `da0x8.crypt`. The table at +0x13d8c80
  selects +0xd4fed0 (UFS) with parameter 0x2000. It does not choose exFAT.
- That helper stats the device, then calls `sceFsUfsMkfs`. The original
  `libSceFsInternalForVsh.sprx` implementation at +0x13600 opens O_RDWR
  through `sceKernelOpen`, fstats, and queries sector/media size through
  native ioctls `0x40046480` / `0x40086481`. Its +0x13f60 path calls
  +0x108e0 (`DIOCGDELETE`, `0x80106488`, offset/length pair) before writing
  the filesystem. Writes use helper +0x22ef0 and its `pwrite` import at
  +0x3b8. Formatting is userspace work, not a missing Sony format syscall.
- `sceFsUfsCheckCleanFlag` (+0x236c0) reads UFS2 magic, superblock location
  and clean byte. ShellCore +0x3e6100 reads exactly ten marker bytes from
  `/system_data/game/tempdata.dat`. Missing/short/changed marker, unclean
  filesystem or force flag selects format. After mount succeeds, ShellCore
  +0x3e5ecb onward writes the ten bytes itself. No marker is seeded here.
- The scratch mount is syscall 378: `fstype=ufs,fspath=/app_tmp,
  from=/dev/da0x8.crypt,budgetid=game`, eight iovecs, flags 0x10000000
  (ShellCore +0x3e62ff -> +0x3d6ea0). `budgetid` is consumed as metadata;
  native UFS receives no Sony options. LNC can expose the mounted directory
  through its existing sandbox nullfs path.

Orbdata at the contract lock `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`:

- `external/ps4libdoc/known-names.json#names`: `38oSSWu98Lk` names
  `sceFsUfsMkfs`, `fz18fmDwFBM` names `sceFsUfsCheckCleanFlag`, and
  `7bOLX66Iz-U` names `sceAppContentTemporaryDataMount`.
- `measured/ps4/libSceAppContent/core.json#functions.7bOLX66Iz-U` records
  the export at 0x1720.
- `measured/ps4/libkernel/kernel.json#kernel.stubs.found`: syscall 5 at
  0x2750, 54 at 0x970, 475 at 0x29b0 and 476 at 0x29d0.

These are references to ABI metadata. The internal control flow and argument
values above are READ evidence, not measurements attributed to orbdata.

## Implementation and authority

Keep the existing `da0x8` image, serial, baseline and disposable overlay
identity. Build it as clean empty UFS2 with makefs, expose `.crypt` as another
jail-local symlink to `label/da0x8`, and enable QEMU `discard=unmap` for this
provider. Partition 15 remains raw. The 64-MiB default capacity is still
ASSUMED, configurable with `RETAIL_SIZE_DA0X8`; no retail geometry or title
space requirement has been measured by this change.

Pinned FreeBSD `geom_dev.c:g_dev_open` refuses all writable disk opens at
securelevel >=2; the Sony jail is at 3. `sce_tempdata.c` therefore adapts
Orbis open(5) only for the exact path and O_RDWR (optional O_CLOEXEC).
It requires the Orbis system class, jailed uid 0, an actual jail root and
no capability mode. Lookup uses original jail credentials and filtered devfs.
Only a held character vnode named `label/da0x8` qualifies. The adapter opens
that exact vnode through native `vn_open_vnode`, borrowing prison0 only for
the call, with original credentials passed for access checks. The file is
allocated with jailed credentials. Native devfs owns its operations, reference
and close lifetime. A device thread reference spans validation, native open
and per-file destructor registration, including the unlocked vnode interval.
A guard at the backing DISK provider serializes all access acquisition under
GEOM topology: it refuses existing readers/writers and blocks every new
consumer until final close or device destruction. This includes native
read-only mounts and separate cdevs for the underlying disk. The supported
layout is the existing whole-disk LABEL -> DISK chain; other layouts fail
closed. A pinned GEOM consumer retains provider/geom lifetime through removal,
and method installation/restoration waits for in-flight native access calls.
The existing SCE module handler registers the guard class through native
`g_modevent` as its last fallible load step. The class init callback enables
admission after cold boot's deferred registration. Unload refuses every live
guard geom, including an unpublished pin waiting for native access to finish,
and disables admission under topology before unregistering the empty class.
Each admitted cdev is retained with `dev_ref` until unload, deduplicated across
opens. After closing admission and releasing topology, unload drains native
devfs destructor completion before dropping these references or unregistering
the class. A small adapter in `kernel/sys/fs/devfs/sce_tempdata_devfs.c` uses
the same `cdevpriv_mtx`/`cdp_fdpriv_dtrc` wait as FreeBSD's `destroy_devl`,
without destroying the shared GEOM device. Native devfs decrements this count
after the callback returns, covering the destructor epilogue as well as its
cleanup; a module-owned counter released inside the callback cannot do that.
Early failures before destructor registration return synchronously through
the Sony syscall and remain protected by the module's Sony-process busy check.
If another module teardown step vetoes unload, the handler reloads the class.
All other opens remain native. No global securelevel or jail mount permission
changes. This is an ASSUMED confinement policy, not a measured
retail access-control rule.

`sce_mount.c` admits the exact scratch UFS/game pair through its existing
mount tracking and teardown. It resolves and pins the source cdev with jailed
credentials. Because native FFS exports only a pathname mount interface, the
adapter starts an unpublished read-only mount and checks its actual UFS cdev
against that reference. A mismatch goes through native rollback before
publication. A writable request then promotes that same mount; native FFS
checks the newly resolved source against the mounted device before acquiring
write access. Path replacement at either lookup cannot redirect writes. This
uses the native initial mount and update paths, rather than copying FFS's
private mount implementation. No freebsd-src edits, filesystem implementation,
daemon, format-success stub or title marker workaround is needed.
The sysvec installs the open wrapper using the existing boot-time handler
replacement mechanism (also used for 53/324/325/431). The native open_args
ABI, generated syscall name and DTrace IDs stay intact; existing audio, pad
and title-launch diagnostics need no changes.

## Proposed ADR-015 amendment (supervisor applies)

Partition 8 is a disposable plain UFS2 scratch provider exposed under both
`da0x8` and `da0x8.crypt`. ShellCore owns scratch formatting through original
userspace newfs, native GEOM ioctls and pwrite, and owns the ten-byte marker.
The Orbis personality narrowly admits its verified scratch writable open at
jail securelevel 3 and the fixed UFS/game mount at `/app_tmp`. Provider
snapshots include scratch. No crypto or console-owned marker is fabricated.

Architecture chapter 07 should list this exception alongside the existing
system-only mount adapter. Neither architecture nor ADR files are edited here.
