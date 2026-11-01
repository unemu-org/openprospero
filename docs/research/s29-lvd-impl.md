# S29.3 — LVD save attachment implementation

op-hdt.38, 2026-11-01. Implements section 5 of [s29-lvd.md](s29-lvd.md),
ADR-016 decision 4 and its 2026-11-01 amendment. No retail kernel input.

**READ:** The 40-byte attach/detach envelopes and nested 56-byte regular-file
save descriptor come from [S29's userspace evidence](s29-savedata-backend.md#lvd-attachment-argument).
`0x14` selects writable, `0x1c` read-only; type 5, one descriptor, offset zero,
equal lengths and block sizes. Detach follows successful unmount and supplies
only the unit at `+4`. No PFS formatting, mounting or package support is added.

**READ (native source):** `sce_lvd.c` retains a prison0 mdctl vnode, dispatches
through `devvn_refthread`/`dev_relthread` with the original caller's thread and
credentials, and places the kernel path immediately after `struct md_ioctl`.
md uses `MD_AUTOUNIT` and, when requested, `MD_READONLY`. A manually created,
untasted GEOM slicer publishes the real `lvdN` provider. Its retained initial
parent read is tracked by one consumer-index flag under topology and released
exactly once on teardown, orphan or spoil. The per-geom orphan/spoiled wrappers
retain it until publication, including before, during and after the attach-time
getattr; the attach path then drops it and rejects a withering geom with ENXIO before
slice configuration. Spoil still calls `g_slice_spoiled` to set G_CF_ORPHAN.
Provider access checks and withdrawal share topology; publication and
destruction waits run outside it. Native md explicitly sets its provider's
`stat` to NULL; LVD never dereferences it. Cleanup records the provider pointer,
name, media size and md's `GEOM::ident` at attach. The slicer consumer pins the
provider while held; a registry identity tag on the geom also lets the drain
wait for the geom itself after the washer removes its consumer. Before md detach,
a temporary consumer rechecks provider pointer/name/size and the recorded ident.
Native `g_io_check` requires read access for BIO_GETATTR, so the probe holds a
temporary read across the synchronous query, retains it through orphan/spoil,
and releases both access and consumer before MDIOCDETACH. Absent/replaced
providers and units owned by a newer registered slice are left alone. Query
errors retain CLEANUP; ENOENT from detach is accepted only after the identity
no longer matches. `MDIOCQUERY` cannot supply a kernel path here: the pinned
`kern_mdquery_locked` unconditionally uses copyout for MD_VNODE, even with
md_file NULL or adjacent kernel storage. Per the review decision, GEOM identity
and media size replace that query without changing FreeBSD. Host root can still
replace mdN between the final check and MDIOCDETACH, or reuse the provider
address for the same backing vnode and size; this host-root-only TOCTOU is
accepted. A path string alone would not close that race.
md's `GEOM::ident` is compared with the held backing vnode's fsid/fileid before
publishing, detecting a path replacement during md's second lookup. Registry
identity uses `VOP_GETLOWVNODE` so nullfs views cannot bypass the writer check.

**READ (boot ordering):** The preloaded personality registers at `SI_SUB_EXEC`,
before `start_init` calls `vfs_mountroot` and mounts devfs. Consequently LVD load
registers a `mountroot` callback to complete initialization in prison0 before
init executes. Only successful mdctl resolution publishes `lvdctl`; failure
releases the vnode and logs the error. Unload drains/removes the callback and
releases the retained vnode. No jail-time host lookup or credential borrowing.

**ASSUMED policy:** Admit Orbis system jail root with the actual held jail root,
as in `sce_mount.c`; require O_RDWR. Accept absolute, MAXPATHLEN-bounded paths,
sector sizes 512..32768 (powers of two), positive sector-aligned length no
larger than the backing file. Nonzero image offsets return EINVAL. Sixty-four
registry slots retain prison, vnode, native provider identity, unit and lifecycle
state. Attach checks `prison_isalive` under the registry lock shared with
PR_METHOD_REMOVE and returns ENXIO if the caller's prison is dying. A slot
claimed before removal is marked by the hook; none can be claimed after it.
Any attachment of a backing vnode that already has a writable attachment,
and any writable attachment of an already attached vnode, returns EBUSY.
Read-only plus read-only remains allowed; ATTACHING, DETACHING and CLEANUP
entries keep reserving the vnode unless orphaned. Foreign detach returns EPERM,
missing unit ENOENT, open provider EBUSY. Stream refusals match sbl_srv; unknown
requests log shared unsupported ENOTTY. md/mdctl stay hidden in devfs ruleset
100. Its LVD allowlist assumes the current single Sony jail; control ownership
is enforced separately from GEOM's native data-device access.

**ASSUMED lifecycle:** The Orbis ioctl transport gives the driver the user's
output address so a failed attach copyout withdraws the slice and detaches md.
No forced detach. Unslice drains GEOM events outside topology before each busy
check, with at most ten attempts separated by one tick. A LIVE unit whose detach
fails only that check returns to LIVE; failed rollback and failures after
withdrawal remain in CLEANUP, including a busy geom that disappears on the
next attempt and a withering geom that is still open. These entries block
unload and permit owner retry; failed rollback logs its unit. Publication and slice-drain retries are bounded
at five seconds. Images must not be truncated or independently modified while
attached; layering must remain acyclic, as in the design note.

**READ (dying prisons):** An `osd_jail` PR_METHOD_REMOVE hook only marks the
prison's entries orphaned and queues a timeout task under allprison_lock. The
task runs non-forced cleanup outside that lock on a private taskqueue created
at load with taskqueue_create/taskqueue_start_threads (one thread), retrying
EBUSY at one-second intervals for at most ten attempts. It must not run on
`taskqueue_thread`: md detach sleeps waiting for GEOM DEV's destroy_dev callback
on that shared queue, otherwise deadlocking it and md_sx. Orphans no longer
reserve writers or match an ioctl's owner. The host-only `kern.sce.mount_lifecycle=1` release also checks
`prison_isalive`. Release first attempts eligible descendants in priority/depth
order, skips EBUSY mounts for the rest of that pass, releases orphaned LVD units,
then retries remaining mounts once. This reaches LVD cleanup even when md holds
an image on the priority-2 UFS `/jails/sony/user`, while allowing mounted save
filesystems and unrelated descendants to unmount first. Each mount is attempted
at most once per pass; a priority/length/address cursor makes both passes
bounded. Persistent EBUSY or other errors keep lower-priority mounts and the
base for a later host release call. Orphan cleanup also runs before the base
nullfs unmount when there were no busy descendants. Successful cleanup releases
md's jailed backing vnode and credentials and the registry's vnode and prison references.
Pending tasks block unload; unload deregisters the jail method and drains the
timeout task after cancelling it, including any finishing callback, and frees
the private queue before releasing mdctl.

**READ (raw-device admission gap, C6):** Ruleset 100 also governs every
application sandbox devfs, as well as the jail's `/dev`. A uid-0 title (known
gap op-gf6.25) can open any attached `/dev/lvdN` read-only through GEOM DEV,
without passing lvdctl admission. GEOM DEV refuses every raw FWRITE
open at the Sony jail's securelevel 3, including a writable `0x14` unit
between attach and mount; the guest probe asserts EPERM on O_RDWR. The older
claim of a raw-write window was incorrect. Read opens can still block a
writable mount or detach. For any unit, an open lvdN makes
the owner's detach return EBUSY. This records the gap only; no devfs or title
credential policy is changed.

**READ / ASSUMED PFS boundary (op-hdt.40 review N1–N4):**
[s29-nmount-pfs.md](s29-nmount-pfs.md) uses the existing registry for PFS
mount admission. N3 validates owner/non-orphan/LIVE under the exclusive lock,
increments `mounting`, and unlocks before native mounting. Completion decrements
the counter under the exclusive lock on both success and failure. Detach and
orphan release treat a nonzero count as EBUSY, retaining the slot and md unit
against automatic reuse until native provider access takes over or mounting
fails. PR_METHOD_REMOVE only marks/defer queues work and never waits for the
mount; the existing orphan task accepts/retries EBUSY within its bounded
budget. This avoids taking allprison_lock from mountcheckdirs while holding
the registry lock in the opposite order from prison removal.

N2 adds MNT_UNTRUSTED to PFS mounts only: the jail can alter the ordinary
backing file before attach, regardless of raw-device securelevel restrictions.
Native ffs then checks block numbers; retail UFS/exfatfs flags stay unchanged.
Concurrent modification of an attached backing file remains unsafe and is an
accepted P4 gap under op-c1b, outside MNT_UNTRUSTED's protection. N1 admits
exactly one component below `/mnt/pfs/`, refusing nested fspath with EPERM, so
a forced save unmount cannot leave another save stranded below it. N4 uses
the formatter's FS_DOSOFTDEP, without FS_SUJ, per the ADR-016 amendment and
[s29-mkfs.md](s29-mkfs.md). Unclean new images can mount read-write with flags
zero and rebuild summaries; leaked blocks/inodes wait for fsck. Older images
without the flag require reformatting.

The N3 host regression holds an extra destination-directory use reference,
acquires a mount pin before provider open, invokes PR_METHOD_REMOVE under the
checked allprison lock, and checks that marking completes and cleanup retries
EBUSY until the pin is released. Multiple pins and failed-mount release are
also covered. N1/N2 host checks reject `/mnt/pfs/a/b` and assert untrusted
flags only on PFS. The N4 guest script formats, checks fresh-image fsck,
patches primary fs_clean to zero from prison0, then mounts PFS with flags zero
and round-trips a file. Guest execution, including live WITNESS, is unmeasured;
host doubles use ASan/UBSan and header checks define WITNESS/INVARIANTS.

**MEASURED (host only):** `test_lvd.py` runs production validation, admission,
registry, md dispatch, slice creation/destruction and module initialization
against checked native doubles under ASan/UBSan, plus real pinned kernel-header
syntax checking and both freestanding guest builds. It covers descriptor/path
faults, all reserved fields, bounds, duplicate writers, capacity, ownership,
busy accesses, backing-identity mismatch, failed publication/copyout, retained
rollback and non-forced cleanup retry. Review regressions cover repeated
orphan/spoil callbacks, other open accesses and in-flight getattr, WITHER before
configuration, vanished/reused md identities (including pointer reuse), both
writer orders and RO+RO, two-sided reservations in ATTACHING/DETACHING/CLEANUP,
a real failed-copyout CLEANUP reservation, pending retaste access cleared only
by g_waitidle (before the first and each later busy check), LIVE restore,
withering-busy CLEANUP and busy-then-gone plus failed md detach, NULL-stat
attach/detach, waiting for a consumerless withering geom, attach refusal after the prison removal hook, private-queue deferred dying-prison
cleanup and retry exhaustion, host fallback, mount-release ordering/error
propagation and pending-task unload refusal. Guest probes are wired into
build.py and run.py for preallocation, byte reads/writes, busy detach, node removal, read-only
attach, foreign-prison refusal, title/native admission and hidden md devices.
The guest also checks both writer orders, RO+RO, and attach/write/close/immediate
detach with no intervening syscall. That guest probe cannot reach the retaste
race for events posted by its own user thread: ast_geom drains them before
close returns. The pending-retaste host double supplies the regression for
events posted by another/kernel thread. Jail restart with a live unit cannot be
exercised by this guest test: it cannot remove and recreate its own jail or run
the host mount lifecycle worker. Orphan/spoil and forced md reuse likewise need
host GEOM control and are covered by host doubles. Stress/ENOSPC and real jail
destruction remain unmeasured. The full gate's guest run reported by the owner
panicked immediately after sbl_srv with kernel fault address 0x28, matching the removed NULL-stat
`device_number` access. This revision uses only host validation and compilation;
no VM or console commands were used.

**MEASURED (second review validation):** The seven requested host suites passed
57 tests, zero failures (LVD 16, mkfs 8, sbl_srv 5, file_allocate 7, preload 1,
nmount 7, jail_mounts 13). Preload uses unittest discovery because its file has
no main entry point. Contracts check passed (366 syscalls, 43 structs); the
pinned no-draw build produced both orbis.ko and opgpu.ko under
`/private/tmp/s29-lvd3-modules`. `git diff --check` passed.

**MEASURED (op-hdt.40 N1–N4 validation):** The eight requested host suites
passed 61 tests, zero failures: nmount 8, jail_mounts 13, LVD 19, mkfs 8,
sbl_srv 5, file_allocate 7, preload 1. Exact commands and gate results are in
[s29-nmount-pfs.md](s29-nmount-pfs.md). Contracts passed (366 syscalls,
43 structs), both no-draw modules built in `/private/tmp/s29-nmount2-modules`,
and `git diff --check` passed. No bd, commit, VM or console commands were run.

## S24 save2/save3 (2026-11-01)

**MEASURED** (private `/Volumes/Dane/orbkit-dev/private/s29-save-r2`, `-r3`; observer
`tests/experiments/s29_lvd_envelope.d`): the title's CREATE mount now passes the save keys,
preallocation and formatting, and ShellCore's attach failed with `EINVAL`. The observed
envelope is `+0x00 0`, `+0x04 0`, `+0x08 0x1000`, `+0x0c 0x1000`, `+0x10 0x14`, `+0x12 5`,
`+0x14 1`, `+0x18 0x300000`, `+0x20` a descriptor pointer; the descriptor is `+0x00 1`,
`+0x02 1`, the image path, offset 0, length `0x300000`, the rest zero. The descriptor type is
**1** for a regular file (READ F `0x7bc1`: 2 only for a character device); the earlier note and
the check had it inverted. The check now requires 1. The format request in the same run is
length `0x300000`, `+0x30 0x400`, block size `0x8000`, `1, 3, 1`, flag bytes `1 0 1 1 1 0 0 0`,
matching the READ layout.
