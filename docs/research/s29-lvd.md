# S29.3 — Kernel-driven vnode md and the LVD name

Investigation for op-hdt.38, 2026-11-01. No LVD implementation or runtime experiment.
Scope: the FreeBSD checkout at `~/src/orbkit-dev/freebsd-src`, HEAD
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7` (the checked project pin), and our
`kernel/sys/compat/sce`. No retail kernel input.

**Conclusion:** md can be driven entirely from kernel context without a userspace
`mdconfig` process. Its attach/detach routines are private, but the control cdev
accepts a kernel `md_ioctl` and explicitly supports an adjacent kernel pathname.
FreeBSD's mount-root code already uses that convention. Recommend retaining md as
the backend and using the exported GEOM slicer to publish a real `lvdN` provider;
this also supplies the later image-offset boundary. This fits ADR-016 decisions 4
and 6 and ADR-010 without a FreeBSD patch or another process/module/protocol.

## 1. Kernel attach/detach entry and calling context

**READ:** In FreeBSD `sys/dev/md/md.c`, all of these are `static`:

| Function | Role |
|---|---|
| `mdctlioctl` (1940) | Control cdev handler; unpacks `md_ioctl`, dispatches, copies scalar results back. |
| `kern_mdattach`, `kern_mddetach` (1797, 1828) | Acquire/release `md_sx` exclusively around the operation. |
| `kern_mdattach_locked`, `kern_mddetach_locked` (1716, 1808) | Validate and configure/destroy a unit; assert exclusive `md_sx`. |
| `mdnew`, `mdinit` (1282, 1317) | Allocate a unit/worker and publish its GEOM provider. |
| `mdcreate_vnode`, `mddestroy` (1441, 1536) | Open/retain the backing vnode and tear down the provider/worker/vnode. |

`mdctl_cdevsw` and `status_dev` are static too. There is no exported vnode-attach
API or public `md_req` interface for our module to link against. `g_md_class` is
global, but is not an attach/detach interface. Source:
[md.c](https://cgit.freebsd.org/src/tree/sys/dev/md/md.c?id=03d26200a599dfab5dfe4a1b5f1d2356d6210ef7#n1715).

**READ:** Calling the live cdevsw's `d_ioctl` through a referenced mdctl cdev is
possible: it is the ordinary driver function-pointer interface, even though the
underlying function is static. The handler accepts `addr` as a kernel pointer;
it does not `copyin` the outer structure. For attach, allocate a zeroed contiguous
buffer of `sizeof(struct md_ioctl) + path_length + 1`, put the NUL-terminated path
immediately after the structure and set `md_file = (char *)(mdio + 1)`.
`mdctlioctl` recognizes that exact pointer equality and selects `UIO_SYSSPACE`.
A separately allocated kernel path would be treated as `UIO_USERSPACE` and fail.
Keep `md_label = NULL`: a non-null label is still passed to `copyinstr`.

Set `md_version = MDIOVERSION`, `md_type = MD_VNODE`, `md_options = MD_AUTOUNIT`
(plus `MD_READONLY` when appropriate), validated byte `md_mediasize`, and the
validated sector size. Successful attach updates `md_unit` in that same kernel
structure. Detach uses a fresh zeroed structure with version and owned unit set;
`md_mediasize = 0`, `md_options = 0`. Do not use `MD_FORCE` for normal unmount
cleanup: `kern_mddetach_locked` returns `EBUSY` while the md provider is open.
`mdnew` allocates a free native unit from a pool beginning at zero; the first
retail LVD number is **UNKNOWN**, so return the allocated number rather than
claim retail numbering. The 40-byte Sony envelope is translated to this native
request; it is not a native `md_ioctl`.

**READ:** `sys/kern/vfs_mountroot.c:575–640`, `parse_dir_md`, allocates the adjacent
path, opens mdctl with `kern_openat`, calls `kern_ioctl` with kernel attach/detach
buffers, then closes it. This is an existing kernel consumer, not an inference
from userspace `mdconfig`. It establishes the buffer convention; it runs during
root mounting, not in a jail.
[Mount-root caller](https://cgit.freebsd.org/src/tree/sys/kern/vfs_mountroot.c?id=03d26200a599dfab5dfe4a1b5f1d2356d6210ef7#n575).

**Recommended cdev acquisition:** during personality initialization in prison0,
resolve `/dev/mdctl` and retain its vnode (or an opened file reference, removing
any temporary fd before returning). Refuse/roll back initialization if that
trusted lookup is unavailable; do not expose mdctl in the Sony jail to make a
per-request lookup work. For each operation, obtain the live switch/cdev with
`devvn_refthread`, call `dsw->d_ioctl(dev, MDIOCATTACH/MDIOCDETACH,
(caddr_t)mdio, FREAD | FWRITE, curthread)`, then `dev_relthread`. Handle a null
switch as `ENXIO`. Retain the vnode until personality teardown and coordinate
module lifetime; do not cache a bare cdevsw pointer across calls. These exported
reference functions protect against concurrent cdev destruction
(`sys/kern/kern_conf.c:179–245`, declarations in `sys/sys/conf.h`).

**Credentials and locking:** pass the actual calling thread (`td == curthread`)
and retain its jailed credentials for attach. `mdcreate_vnode` uses `vn_open`
and the calling thread's namei root; `UIO_SYSSPACE` changes string address space,
not namespace or access permissions. `mdsetcred` takes `crhold(td->td_ucred)` and
the worker uses those credentials for backing-file I/O. No prison0 credential
substitution is required for the md handler itself. There is no `priv_check`
or jail authorization in `mdctlioctl`: normally mdctl's root-only `0600` devfs
node supplies admission. Direct dispatch bypasses that admission, so our LVD
handler must require the admitted Orbis system caller, track prison ownership,
validate lengths/paths, and refuse other units at detach. Use the admission and
held-root approach already in [sce_mount.c](../../kernel/sys/compat/sce/sce_mount.c),
not host-path string concatenation. Subsequent FFS mounting has its separate,
existing credential bridge; do not make md retain those borrowed credentials.

Enter md ioctl with no vnode lock, GEOM topology lock, fd-table lock or spin
mutex held. Its internal order is `md_sx` then, transiently, GEOM topology;
attach does vnode operations and detach sleeps waiting for provider destruction
and worker exit. `mdctl_cdevsw` has no `D_NEEDGIANT` flag and needs no caller-held
Giant. Our registry should mark an entry attaching/detaching and retain it while
dropping its lock across these operations; GEOM callbacks must not need that
lock. Never invoke md detach from a GEOM event callback while holding topology:
it needs GEOM events to finish. Wait for provider tasting/publication outside
topology (`g_waitidle(curthread)` is an existing barrier), and verify success
before returning a device number. No private md lock or softc access is needed.

## 2. `/dev/lvdN`, devfs, and the mount-source string

**READ:** `mdinit` creates a provider named `mdN`. GEOM DEV's static `g_dev_taste`
creates its cdev (`root:operator`, `0640`) with `make_dev_s`, then creates any
provider aliases with `make_dev_alias_p` (`sys/geom/geom_dev.c:346–425`). Exported
`g_provider_add_alias` only adds to the alias list; it does not itself create a
late cdev alias on an already tasted provider (`geom_subr.c:637`).

A direct `make_dev_alias_p(..., md_cdev, "lvd%u", N)` can create an alias after
tasting, but devfs implements `SI_ALIAS` entries as **symlinks to the parent's
name**, not independent character vnodes (`sys/fs/devfs/devfs_devs.c:611–627`).
Consequently unhiding only `lvdN` leaves a broken link if `mdN` is hidden. An
alias design needs both the exact `lvdN` and its exact `mdN` target visible in
the owning jail; a devfs ruleset cannot rename or create the device by itself.
Do not add `md*` or mdctl to the jail's allowlist. Our present
[ruleset 100](../../config/devfs.orbis.rules) hides those nodes.

**Recommendation:** make a one-slice GEOM provider with the actual name `lvdN`,
on top of md, using the exported slicer routines below. GEOM DEV then supplies
the character device directly. Unhide that provider in the Sony jail and leave
md/mdctl hidden. The current single Sony jail can use a narrowly named LVD rule;
multiple Sony prisons would need separate per-prison rules for owned units.
GEOM DEV supplies native device access, not our personality/ownership check;
LVD control and the mount adapter remain responsible for admission. No second
BIO implementation or forwarding cdev is needed.

**READ:** FFS obtains `fspec` from the mount's `from` option and calls
`vfs_mountedfrom(mp, fspec)` (`sys/ufs/ffs/ffs_vfsops.c:381,717`). Thus mounting
with `from=/dev/lvdN` records **`/dev/lvdN`** in `f_mntfromname`, even when that
path resolves through a devfs alias. Using `/dev/mdN` internally would instead
record `/dev/mdN`; a later alias does not rewrite it. Preserve the caller's
`from=/dev/lvdN` string when translating `fstype=pfs` to `ffs`.

`kern_do_statfs` applies `prison_enforce_statfs`; the latter changes fsid and
mountpoint visibility, not `f_mntfromname` (`vfs_syscalls.c:272–298`,
`kern_jail.c:4197–4250`). The FreeBSD-11 statfs conversion copies that source
name. Hence the Sony unmount helper can parse `/dev/lvd` plus decimal N from
its 88-byte source field at `+0x128`. A different spelling requires its supplied
fallback number, as recorded in [S29's unmount evidence](s29-savedata-backend.md#unmount-and-detach).
This is source-derived behavior, not a guest measurement.

## 3. Read-write FFS on vnode md on FFS

**READ:** This is the purpose of md's vnode backend; there is no prohibition on
an FFS backing file or an FFS filesystem above it. `mdcreate_vnode` opens a
regular file `FREAD|FWRITE` unless read-only, marks its vnode `VV_MD`, retains
the open vnode and credentials, then unlocks it (`md.c:1441–1520`).
`g_md_start` queues BIOs; each unit's `md_kthread` drains that queue with its
queue mutex released before doing vnode I/O (`md.c:490–506,1220–1270`). This
breaks synchronous call-stack recursion through the two filesystem instances.

`mdstart_vnode` (`md.c:899–1034`) uses `UIO_SYSSPACE` and BIO offsets as file
offsets. It locks the backing vnode for `VOP_READ`/`VOP_WRITE`, brackets writes
with `vn_start_write`/`vn_finished_write`, uses `IO_SYNC` by default, and handles
`BIO_FLUSH` with `VOP_FSYNC(MNT_WAIT)`. It handles deallocation through
`vn_deallocate`; without `MD_CACHE` it advises `POSIX_FADV_DONTNEED` after I/O
to reduce double caching. There is no need to add another file I/O worker.

md explicitly addresses recursive buffering: the vnode worker sets
`TDP_NORUNNINGBUF`; `vfs_bio.c:2347–2396` avoids async running-buffer throttling
for `VV_MD` vnodes or such threads, and `getnewbuf` treats `VV_MD` as metadata
for buffer reserves (`vfs_bio.c:3368`). These are concrete protections against
the lower file write waiting for buffers whose upper md writes it must finish.

**INFERRED design limits:** use an acyclic stack, with the image on the existing
`/user` filesystem, never on the md filesystem it backs. Do not carry a locked
backing vnode or an outer mount suspension through attach/mount/detach. Keep
default synchronous md writes; do not add `MD_ASYNC` to hide latency. Preallocate
the image before formatting, reject duplicate writable attachments of the same
backing vnode, and do not truncate or independently modify an active image.
`VV_MD` is a flag, not an exclusive attachment lease. Unmount the inner FFS,
release the slice, detach md, then allow the outer `/user` mount to go away.
The source supports this layering; stress, ENOSPC and forced teardown behavior
remain unmeasured here.

## 4. Nonzero image offsets

**READ:** vnode md has no backing-file-offset option. `md_ioctl.md_base` is not
one: `MD_IOCTL2REQ` does not copy it, `md_req` has no vnode base offset, and
`mdstart_vnode` uses `bp->bio_offset` directly. `md_mediasize` limits exported
length but does not move byte zero. See `sys/sys/mdioctl.h`,
`md.c:953,1916–1936`.

Two existing GEOM mechanisms can supply a bounded view:

| Mechanism | Offset support and kernel surface |
|---|---|
| gnop | `g_nop_create` accepts `offset` and `size`, validates sector alignment and bounds; `g_nop_start` adds `sc_offset` to cloned BIO offsets. Create/destroy routines are static and the control path is gctl; it also brings failure/delay configuration and normally a `.nop` suffix. (`sys/geom/nop/g_nop.c:195–286,334–459`.) |
| GEOM slicer | Exported `g_slice_new`, `g_slice_config`, `g_slice_destroy_geom` in `sys/geom/geom_slice.h`; a tiny class in our existing module creates one slice with a chosen provider name. Generic `g_slice_start` performs bounded BIO forwarding and adds the slice offset. (`sys/geom/geom_slice.c:179–182,233–283,351–440,514–568`.) |

The slicer is the smaller direct kernel integration. Create md over the backing
file, then configure slice `[offset, offset + length)` as `lvdN`. For saves the
offset is zero; for later package images it is the descriptor's nonzero offset.
Validate positive length, supported sector size, alignment, overflow and
`offset + length <= backing_size` in our adapter: `g_slice_config` has an
explicit bounds-check XXX and md attach does not compare requested media size
against the file's `va_size`. Do not rely on either to validate the Sony range.
This only adds the byte-range view; it does not implement package decoding or
decryption from ADR-016 decision 5.

## 5. Recommended implementation boundary

Keep `/dev/lvdctl` and its Sony envelopes, ownership registry, md dispatch and a
minimal GEOM slice class in `orbis.ko`, under `sys/compat/sce`. Use only
explicitly created slices, with no automatic tasting of arbitrary md providers.
Use `MD_AUTOUNIT`, return that unit as N, and retain prison, backing identity,
unit, slice and lifecycle state until detach completes. md is already in the
inherited amd64 GENERIC configuration (`sys/amd64/conf/GENERIC:317`); no new
userspace helper or separately built backend is needed.

After validated attach, wait outside topology for the `lvdN` cdev to exist,
then deliver N; copyout failure must roll back the slice and md unit. Mount
translation verifies the owned unit and uses `from=/dev/lvdN`. Unmount must
succeed before detach, matching the observed helper. For detach, first check
the LVD provider's open/access counts under topology, refusing `EBUSY`; generic
`g_slice_destroy_geom` itself does not check busy state. Remove the slice,
release topology, wait for its consumer/access references to drain, then issue
non-forced `MDIOCDETACH`. The slicer keeps a read access on its md parent, so
detaching md first would return `EBUSY`. Keep enough registry state for explicit
cleanup/retry if a later stage fails; never report successful detach while a
unit remains. Unload refuses live units and drains callbacks before dropping
the retained control vnode/class.

**Assessment:** the existing cdev route is usable cleanly, with explicit buffer
and reference rules; it is not an exported md attach API. There is no evidence
here requiring ADR-016 to replace md. The proposed slicer is GEOM glue, not a
new vnode backend; implementation size is **ASSUMED** to be a few hundred lines
for control validation, ownership/lifecycle and provider setup, excluding tests.
If the supervisor requires a direct linkable md API instead of cdev dispatch,
the smaller alternative is a small FreeBSD API wrapper around the existing
handler/locked attach machinery (tens of lines plus a declaration), not copying
md's vnode/BIO engine. That would require an authorized FreeBSD change and an
ADR-016 decision-6 amendment; neither is made in this investigation.

Validation here is source inspection only. No VM or console commands were run.
