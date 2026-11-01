# S29.5 — PFS save nmount adapter

op-hdt.40, 2026-11-01. Implements ADR-016 decision 2 in the existing Orbis
22/378 adapter. No retail kernel input, Beads commands, commits, VM commands
or console commands were used.

**READ:** [ADR-016](../adr/ADR-016-save-and-package-images.md) chooses native
UFS2 on an LVD provider for saves, without encryption. Its consequence 1 permits
native `ufs` statfs/getfsstat answers. The input pairs and flags come from
[S29's mount sequence and PFS argument](s29-savedata-backend.md#mount-syscall-sequence):
20 iovecs containing exactly the following ten pairs, with NUL-terminated names
and string values (lengths include the NUL).

| Option | Admitted value | Adapter record / semantics |
|---|---|---|
| `fstype` | `pfs` | Selects native `ufs` / ffs; adapter-owned save record. |
| `from` | `/dev/lvdN` | Canonical unsigned decimal N; must be a LIVE attachment owned by this prison. Passed unchanged to ffs, including its statfs source label. |
| `fspath` | Exactly one component under `/mnt/pfs/` | Existing directory beneath the caller's jail root; no symlink components. |
| `sigverify` | `0` | Validated-option bit; no signature verification. |
| `ekpfs` | 64 lowercase hexadecimal characters (65 bytes with NUL) | Validated-option bit only. The temporary 65-byte copy is explicitly wiped on success or failure; no key in the record, native mount options, logs or disk writes. |
| `mkeymode` | `SD` | Validated-option bit; no encryption or key selection. |
| `budgetid` | `system`, `game`, `miniapp` | Copied into the mount record; no resource-accounting effect. |
| `playgo` | `0` | Validated-option bit; no PlayGo behavior. |
| `disc` | `0` | Validated-option bit; no disc behavior. |
| `errmsg` | Writable 255-byte output buffer | Probed/cleared before mounting; bounded, zero-padded error text on failure when the output pair can be recovered. Never retained in the record. |

**READ:** [S29 unmount evidence](s29-savedata-backend.md#unmount-and-detach)
shows that `sceFsUmountSaveData` selects flags zero or `0x80000` according to
its fourth argument, parses `/dev/lvdN` from statfs and detaches only after a
successful unmount. [S28](s28-savedata-create.md#ordered-server-and-creation-path)
records LNC's subsequent nullfs publication of the mounted save in the title
sandbox. [S29.3](s29-lvd-impl.md) describes LVD ownership, lifecycle and existing
raw-device exposure limits; this change does not change that device policy.

**ASSUMED implementation policy:** Admission stays identical to the existing
exfatfs/UFS syscall paths: Orbis system process, uid 0, jailed, with its actual
held jail root on a distinct mount. Titles and native jailed mount calls gain
no privilege. PFS admits only nmount flags zero or `MNT_RDONLY` (1). Missing,
duplicate, unknown or malformed pairs, `target` in place of `from`, unsupported
values and flags return EINVAL. Destination policy violations return EPERM,
as in the existing adapter; lookup and native mount errors propagate.
Malformed iovec envelopes and admission failures are refused before input is
copied, so cannot receive errmsg output. Invalid output pointers return EFAULT;
wrong output lengths return EINVAL.

**ASSUMED implementation policy (N3 review correction):** LVD lookup validates
attachment, prison ownership, non-orphan status and LIVE state under the
registry exclusive lock, increments a per-entry `mounting` counter and drops
the lock before any VFS work. It returns ENOENT for missing units, EPERM for
foreign/orphaned units and EBUSY for transitional/cleanup entries. Every exit
after acquisition releases the unit's counter under the exclusive lock. Detach
and orphan release return EBUSY while the counter is nonzero, keeping the slot
and native md unit reserved against automatic reuse. Multiple pending mounts
hold separate counts. After success, native provider access keeps the unit
busy against non-forced detach; after failure it is available again.
PR_METHOD_REMOVE only marks orphaned and defers cleanup: it never waits for a
pending mount. No registry lock crosses `sce_mount_vnode` / `mountcheckdirs`,
which may acquire allprison_lock. Orphan cleanup retries EBUSY within its
existing bounded task budget. No GEOM or md changes are needed.

**ASSUMED implementation policy:** The destination walk holds `/mnt/pfs` and
checks destination ancestry against that vnode, using the existing no-symlink
walk and held-vnode mount helper. The three native pairs are only `fstype ufs`,
`fspath` (the existing native label) and the caller's unchanged `from`.
Writable mounting is the default; read-only is requested only by flag 1.
Existing `MNT_NOSUID` and `MNT_NOCOVER` protections remain. N2 adds
`MNT_UNTRUSTED` only for PFS, enabling native ffs block-number checks for
jail-controlled image bytes; retail UFS/exfatfs keep their existing flags.
Flag construction uses 64 bits, retaining both native high-bit flags.
N1 rejects nested paths such as `/mnt/pfs/a/b` with EPERM before lookup or
LVD acquisition. Exactly one component prevents forced unmount from stranding
a nested save mount; MNT_NOCOVER refuses an already mounted destination.

**READ / ASSUMED policy (N4 review correction):** The ADR-016 unclean-stop
amendment selects `FS_DOSOFTDEP` without `FS_SUJ`, matching `newfs -U` in
[s29-mkfs.md](s29-mkfs.md). Native ffs can accept an unclean formatted save
read-write with flags zero, warn and rebuild summaries. Leaked blocks/inodes
remain until fsck, an accepted gap. Previously formatted images without the
flag need reformatting; this change does not retrofit them or force mounts.
MNT_UNTRUSTED does not make concurrent writes to the mounted backing file safe;
that remains the accepted P4 gap under op-c1b. Securelevel 3 blocks raw LVD
write opens even before mounting (the stale C6 wording is corrected in
[s29-lvd-impl.md](s29-lvd-impl.md)).

**ASSUMED implementation policy:** A pending mount record stores the validated
PFS option mask and budget name. The mask records the fixed accepted values
from the table without retaining the key. Publication attaches it to the native
mount pointer/fsid. Failure cancels pending records; successful unmount events
remove published records. Busy failures retain them. Unmount requires a root
vnode for the held mount identity and the record's owning prison. Flags
`0x80000` translate directly to native `MNT_FORCE`, only for PFS records; other
adapter-owned filesystems still refuse force with EINVAL. All other nonzero
unmount flags remain EINVAL. The existing nullfs sandbox path accepts
`/mnt/pfs/<name>` as its jailed source and
`/mnt/sandbox/<title>_000/savedata0` as its destination, with its own separate
record; unmount the alias before unmounting/detaching the save.

**MEASURED (host only):** `test_nmount.py` executes production option parsing,
shape validation and both syscall entry points with checked native doubles
under ASan/UBSan. It checks all ten pair encodings, exact values, key bounds and
case, output-buffer faults and error reporting, admission before copies,
LVD lookup errors, actual three-pair translation and mount flags, cancellation
and credential/lookup-lock restoration. The existing record test exercises
production metadata reservation, publication/cancellation/unpublication,
prison/fsid identity, force eligibility and busy lifetime. Existing destination
walk tests cover symlinks and ancestor renames. `test_lvd.py` executes the
production accessor, including LIVE/missing/foreign/orphan/transitional states
and counter lifetime, alongside its existing backend regressions. The N3 host
regression invokes PR_METHOD_REMOVE with an extra destination-directory use
reference while mount acquisition is pending and no provider access exists;
the hook completes, cleanup returns/retries EBUSY, and completion permits
cleanup. These checked host doubles run under ASan/UBSan; pinned-header
compilation enables WITNESS/INVARIANTS, but a live WITNESS guest run is unmeasured. The real pinned
kernel headers and both modules compile successfully.

**MEASURED (compilation only):** `tests/orbis/images/nmount.c` builds with the new
`pfs` mode, invoked by `nmount_guest.sh` through the admitted ShellCore fixture.
Its `pfs-prepare` mode creates/preallocates its own image and formats through
pfsctldev. The prison0 guest script runs `fsck_ffs -n` on the fresh image, then
patches only `fs_clean` to zero in the primary superblock at 65536 (field byte
209, checked against the pinned struct fs by the formatter host harness).
`pfs-unclean` attaches that image through lvdctl and mounts with flags zero
and all ten READ pairs; it never reformats the patched image. The first pass
writes and reads a file, verifies statfs source `/dev/lvdN` and type `ufs`, exercises LNC's
savedata0 alias, unmounts with zero flags and detaches. A second attach/mount
finds that file and unmounts with `0x80000`; a third read-only attach/mount
checks persistence and EROFS on writes. Cleanup does not unlink an attached
image. The image runner requires the PFS completion marker, so a failed or
skipped mode cannot silently pass the nmount group. Guest execution, native
provider mounting, forced unmount and persistence remain **unmeasured** here.

**MEASURED validation commands after N1–N4 fixes (worktree root):**

| Exact command | Result |
|---|---|
| `python3 tests/orbis/test_nmount.py` | PASS: 8 tests, 0 failures. |
| `python3 tests/orbis/test_jail_mounts.py` | PASS: 13 tests, 0 failures. |
| `python3 tests/orbis/test_lvd.py` | PASS: 19 tests, 0 failures. |
| `python3 tests/orbis/test_mkfs.py` | PASS: 8 tests, 0 failures. |
| `python3 tests/orbis/test_sbl_srv.py` | PASS: 5 tests, 0 failures. |
| `python3 tests/orbis/test_file_allocate.py` | PASS: 7 tests, 0 failures. |
| `python3 -m unittest discover -s tests/orbis -p test_sce_preload.py -v` | PASS: 1 test, 0 failures. |
| `python3 tools/contracts/contracts.py check` | PASS: 366 syscalls, 43 structs. |
| `python3 tests/vhost/build_nodraw.py --out /private/tmp/s29-nmount2-modules` | PASS: `orbis/orbis.ko` and `opgpu/opgpu.ko`. |
| `git diff --check` | PASS. |

**MEASURED:** Total: 61 host tests, zero failures. Existing guest-builder
ResourceWarnings and formatter-host unused-function warnings remain nonfatal.
