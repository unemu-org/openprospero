# S28: durable RegMgr currents (op-hdt.9)

Owner approved the design on 2026-10-31. Implementation on `s28/title`.
Evidence labels: **READ** means repository or original 11.00 userspace inspection;
**MEASURED (HOST)** means a local automated check; **ASSUMED** means our
compatibility policy or an unverified inference. No retail Sony kernel was read
or analysed, and no Sony binaries, bytes or disassembly were added here.

## Evidence and scope

**READ (owner-supplied 2026-10-31 userspace research):** ShellUI's setup predicate
reads `SYSTEM_initialize`, ID `0x02040000`, through `Registry.GetInt(key, fallback
1)`. A stored nonzero current bypasses setup. Restoring a selectable account also
requires the USER currents (the USER template across 16 slots) and filesystem
state, including `/system_data/priv/home/user_list.dat`, which is already on disk.
Persisting just the setup flag cannot reconstruct a selectable user.

**READ (same research):** mini-syscore enumerates registry backing files through
532 operations `0x0e`/`0x0f`. ShellCore uses `0x33` BackupNeedMem, `0x34` PullData,
and `0x35` PushData with `/user/tmpBackupReg.dat` and
`/user/tmpDataTransferReg.dat`. The 11.00 libSceRegMgr exports no Sync API;
CntlStart (`0x37`) and CntlStopHdd (`0x10`) exist, but their semantics are unproven.
None of these observations identifies the retail kernel's backing store.

**READ:** [t2-regmgr.md](t2-regmgr.md), [s27-user.md](s27-user.md), and
[t3-system-error-dialog.md](t3-system-error-dialog.md) establish the existing
policy, measured USER InitVals, typed setter envelopes, and result-word
IsInitOK contract. The last note records that the original library converts a
syscall transport failure through errno to a kernel error. We use that existing
error channel for persistence failures, without inventing a retail RegMgr error.

**ASSUMED:** the disk layout, attach policy, durability contract and error mapping
below are OpenProspero's own format and behaviour. This work persists every
current admitted by the existing overlay: 216 USER fields in each of 16 slots,
plus the seven legacy integer settings (3,463 keys). It does not expand setter
admission, change InitVals, synthesize users, or replace original account files.

## Attach point and jail ownership

**ASSUMED, implemented:** attach lazily on the first valid admitted current read,
admitted setter, or well-formed IsInitOK (`0x11`) query. A setter first snapshots
and validates its input. Initial-value reads, nonmutable compiled current reads,
the measured all-ones special key, and malformed/unimplemented operations do not
require a store. Thus callers can use InitVals before storage mounts, but cannot
mistake a mutable current default for a loaded persistent value.

The domain is still jail OSD on the highest jail below prison0. Child jails and
application chroots share that domain. Initial lookup is the single component
`system_data` relative to that jail's retained `pr_root`, never the process cwd,
inner chroot, or host root. The backend requires a UFS mount whose source is
`/dev/da0x9.crypt` or `/dev/label/da0x9.crypt`. An unmounted underlay, another
filesystem/source, or prison0 returns native `EAGAIN`; missing mount is retryable
on the next access. Other lookup/I/O errors remain explicit errors.

After attachment the domain retains the settings directory vnode until teardown.
`settings` is created root-owned mode 0755 if missing; an existing directory must
be on the same filesystem, root-owned, and not group/world writable. Fixed-name
lookups beneath it use kernel credentials, with no user file descriptors and no
symlink traversal. Generation/temp files must be regular, root-owned, single-link
files. New files have mode 0600. The normal lifecycle supplies one owning Sony
jail tree per mounted store; mounting the same store into independently active
Sony trees is outside that ownership model. Unmount/remount while the domain is
live is not a detach or reload API; end the owning jail tree first.

IsInitOK publishes result-word zero only after both generations have been
examined successfully. A storage failure returns native errno with the result
word untouched. The library translates that failure; it is not readiness.

## Bounded on-disk format

**ASSUMED, implemented:** files in `/system_data/settings` are
`openprospero-regmgr.0`, `openprospero-regmgr.1`, and a single reusable
`openprospero-regmgr.tmp`. Each complete generation is exactly 64,097 bytes:

| Offset | Size | Encoding / meaning |
| --- | --- | --- |
| 0 | 8 | ASCII `OPREG001` magic |
| 8 | 4 | little-endian version, 1 |
| 12 | 4 | little-endian exact file size, 64097 |
| 16 | 4 | little-endian policy layout fingerprint |
| 20 | 4 | little-endian IEEE CRC-32 of the entire record, this field zeroed |
| 24 | 8 | little-endian nonzero monotonically increasing sequence |
| 32 | 517 | policy-index presence bitmap, 4,132 positions plus padding |
| 549 | 63,548 | seven integer slots followed by compiler-bounded USER storage |

The layout fingerprint is IEEE CRC-32 over every sorted policy entry's ID, type,
capacity, and overlay offset, each encoded as a little-endian 32-bit word. It
binds bitmap positions and storage offsets to the compiled layout. Layout
changes need a deliberate migration/version decision. InitVals and default
currents remain in the immutable generated policy; the file holds overrides
and presence only. Marker currents remain unavailable until written.

Validation requires exact length, version, fingerprint, nonzero sequence and
CRC; no presence bit may address padding or a nonmutable policy. String values
must contain NUL and have zero padding thereafter. Readers check file size
before reading a fixed-size buffer. File contents never control allocation,
copy lengths, offsets, or loop bounds. The record has no native structure padding.
The domain holds two fixed records (live and transaction/load scratch) under a
compile-time 130 KiB bound. Per-call value snapshots are at most 1,024 bytes;
there is no record-sized kernel stack buffer or allocation proportional to disk
contents. CRC detects accidental damage, not malicious modification by privileged
code that can edit the filesystem.

## Generation selection, commit and fault rules

**ASSUMED, implemented:** a sleepable exclusive `sx` lock serializes load,
read snapshots, disk transactions, sequence choice and in-memory publication.
The prison mutex covers only OSD lookup/publication, never allocation, user
memory or VFS work. A syscall reference pins its domain through final copyout;
OSD removal and losing first-allocation races release their references normally.
A final domain with a directory vnode is destroyed on FreeBSD's existing system
taskqueue, because OSD destructors run under non-sleepable object/list locks and
vnode inactive processing can sleep. Module teardown deregisters OSD and drains
the system taskqueue before its callback code can disappear. No private worker
thread is added. All copyin/copyout occurs outside both locks.

Load selects the valid generation with the greatest sequence. Exactly one valid
generation recovers with a warning containing slot and sequence, even when its
peer is absent. Both missing means a fresh registry and compiled defaults.
Any existing generations with none valid return `EIO` and latch failure for the
domain; one corrupt existing generation and an absent peer also fail. Equal
sequences with different valid contents are ambiguous and fail with `EIO`.
Ordinary I/O errors are propagated even if the other generation is valid;
failed reads are never treated as absence or safe corruption recovery. A stale
temp is ignored on load, including an interrupted first-ever update.

For each accepted setter:

1. Snapshot caller input, validate type/size/string, and retain the domain.
2. Under `sx`, load if needed and copy the live record to scratch. Apply the
   complete current, mark it present, increment sequence and seal the record.
3. Write/truncate only the fixed temp file, fsync it, then rename it over the
   inactive/older generation. The other valid generation remains untouched.
4. Fsync the settings directory, then publish scratch as live and release `sx`.
5. Copy out the success result word. Return syscall success only if it succeeds.

The backend uses native UFS vnode operations, mount write accounting and the
mount rename lock. Creation of `settings` is followed by fsync of `system_data`.
No file I/O runs under a spin/mutex lock. Rewrites reuse the same buffers and
three names; successful transactions leave two generations and no temp file.

| Failure boundary | Behaviour |
| --- | --- |
| Invalid request, input fault, unreadable result word | No current/disk change; existing ABI error ordering retained |
| Store not mounted | `EAGAIN`; no volatile write or ready success; retry after mount |
| Temp create/write/fsync failure | Error, old live value/sequence retained; temp may remain and is ignored after restart |
| Crash after temp write/fsync but before rename | Previously committed generation loads; incomplete update is not acknowledged |
| Rename attempted and fails, or directory fsync fails | Original errno returned; latch `EIO` for subsequent mutable reads/writes/readiness until a new domain reloads disk |
| Sequence reaches UINT64_MAX | Reads work; further writes return `EOVERFLOW`, no wrapping or replacement |
| Final status copyout faults after durable commit | Return `EFAULT`; the durable current stays committed and reloads after reboot |

A rename error is conservatively uncertain because a filesystem can report an
error after modifying namespace state. We do not claim rollback across that
boundary. On reboot the checksummed generations decide which update survived.
Similarly, a final user result-copy fault cannot undo an already durable rename;
this explicitly changes the earlier volatile overlay's publish-after-copyout
rule. Retrying a scalar setter writes the same value with a new sequence. No
acknowledged write is intentionally kept only in RAM.

## Baseline harness and guest fixture

**READ, checked locally:** `syscore_explore.py --baseline` already includes both
`da0x9.crypt` (settings, registry and system account files) and `da0x13.crypt`
(user/home state) among the saved writable providers. Resuming creates separate
per-run qcow2 overlays over their standalone baseline qcow2 files and uses
`snapshot=off` for those private overlays. The baseline files are backing inputs.
The helper now refuses existing overlay destinations, including a symlink alias
back to the baseline, before `qemu-img create` can overwrite anything.

A resumed run's writes survive within that run's own overlay. A different run
from the unchanged baseline sees the baseline's original state. Export a new
baseline with the existing clean-shutdown procedure to carry those later writes
into another run. Old pre-persistence baselines contain no registry currents;
this implementation cannot infer them from `user_list.dat` alone.

**READ:** `regmgr_guest.sh` is staged into the ordinary test image and runs in
the registry gate group with its own disposable jail root. It refuses any existing data mount/provider and creates a fresh
32 MiB swap-backed UFS fixture with the expected label. It checks pre-mount
`EAGAIN`, seeds all seven legacy settings plus representative int/string/binary,
marker and maximum-string values in all 16 USER slots, recreates a top-level jail
to reload the actual files, damages one peer, then both peers, and checks recovery
and explicit failure. It then runs the normal raw policy fixture and removes its private jail,
mount and provider. Its `library` mode supplies a separate fresh UFS mount
in `sony` just before the final original-library check, after the gate's jail
lifecycle tests have finished.
The shared seed/verify cases also execute through production handlers on the host.
The `regmgr seed` / `regmgr verify` modes can be used on opposite sides of a real
reboot with retained data providers. Jail recreation checks reload, not physical
power-loss ordering.

## Validation and remaining boundaries

**MEASURED (HOST, 2026-10-31):** the handler suite passes format/CRC round trip,
all 3,463 admitted currents across reload, either-generation recovery and warning,
both corrupt and lone corrupt rejection, stale temp/crash before rename,
write/fsync/rename/directory-sync errors, pre-mount retry, ordinary read errors,
version/schema/length/bitmap/sequence bounds, equal-sequence conflicts,
concurrency, jail isolation/teardown, immutable InitVals and user-copy faults.
Only the VFS boundary is replaced by a POSIX filesystem double in these tests;
codec, generation selection, serialization and syscall handlers are production C.

**MEASURED (HOST):** offline qemu-img/qemu-io tests write distinct patterns to
both data providers, save/restore them, write new patterns into a resumed run,
compare every baseline/input hash, and resume again to verify original patterns.
They also reject overlay destinations that alias baseline files. No VM boot or
S24 run is involved.

**MEASURED (HOST):** the module is built using
`python3 tests/vhost/build_nodraw.py --out /private/tmp/openprospero-s28-regmgr-build`,
which uses the repository's captured pinned kernel compile flags and generated
headers. Output: `/private/tmp/openprospero-s28-regmgr-build/orbis/orbis.ko`.
`tools/check.sh kernel` could not acquire
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/image.lock` (sandbox excludes that
shared object directory); this is not a passed kernel gate. The module helper
writes only its output directory and reads the pinned source/build inputs.
The guest fixture is compiled and wired, but has not been executed in a VM here.
Actual power-loss recovery and ShellUI/account selection after reboot remain
unmeasured by this session. No S24 runs, commits, architecture edits or ADR edits.

**READ/open:** backup/restore `0x33`–`0x35`, backing-file enumeration/migration
`0x0e`/`0x0f`, and StopHdd/CntlStart semantics remain unsupported. They need
userspace-contract evidence and independent acceptance work; this format does
not impersonate their payloads or infer their effects. On-disk version/layout
migration has no automatic importer; unsupported existing layouts fail explicitly.

Proposed architecture amendment for the supervisor: describe RegMgr as a
kernel-owned durable current store on persistent `da0x9.crypt`, scoped to the
Sony jail tree, loaded before readiness and committed through bounded versioned
generations. Link this note for the ASSUMED format, attach and fault policy;
retain the open backup/migration/control-operation contracts. This paragraph is
amendment text only; workers do not edit `docs/architecture` or `docs/adr`.

## Review follow-up: native ERELOOKUP retries (2026-10-31)

The VFS backend retries mkdir, create and rename after internal `ERELOOKUP`,
dropping operation vnode references, locks and mount-write holds before checking
`sig_intr()` and repeating lookup. Rename retries do not mark persistence as
uncertain; interrupted retries return the signal error without latching EIO.
Real rename failures still latch. The new checked vnode backend runs production
store and commit code, injects one/two retries into each VOP and its lookups,
checks reference/lock cleanup, replacement of existing targets, reload, and
readiness after both successful and interrupted retries.

**MEASURED (HOST):** `python3 -m unittest discover -s tests/orbis -p test_sce_regmgr.py`
passes all 38 tests. The pinned-flags module build passes at
`/private/tmp/openprospero-s28-review-build/orbis/orbis.ko`.
`tools/check.sh kernel` returns 3 because the sandbox cannot acquire
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/image.lock`; the full kernel gate
remains unvalidated. Beads access is denied. No commit or S24 run was made.
