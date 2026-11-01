# S29.4 — Kernel save-image formatter

Implementation for op-hdt.39, 2026-11-01, branch `t3/savedata`.
ADR-016 decision 2 selects this VM-local UFS alias. No retail kernel input,
Sony bytes, keys, binaries, disassembly, or console/VM experiments were used.

## Evidence and admission

**READ:** [S29 backend](s29-savedata-backend.md#image-allocation-and-formatting)
records ShellCore's open of `/dev/pfsctldev` with flags zero, followed by input
ioctl `0x8078910f`, 120 bytes. `sce_pfsctl.h` gives that exact layout with
compile-time offset/size assertions. In particular length is at `+0x08`, the
rounded scalar at `+0x10` is zero, and the options at `+0x68` are
`1,0,1,1,1,0,0,0`. The last eight bytes contain a user pathname pointer. The
key at `+0x48` is opaque. The S29 note records that a zero key is also possible.

**ASSUMED:** Admit exactly this ShellCore shape: all documented zero fields
must be zero, `+0x30 = 0x400`, `+0x38 = 0x8000`, and the three following words
are `1,3,1`. Other shapes, including nonzero optional byte `+0x6e`, return
`EINVAL` before pathname access or image writes. Any 32 key bytes are accepted.
The node is `0444 root:wheel`; its access mode must be read-only (native kernel
`FREAD`, corresponding to userspace flags zero). Other access modes return
`EINVAL`. Every device entry checks the Orbis sysvec; native and Prospero
callers return `EPERM`, including an inherited descriptor after native exec.
Open-file references prevent module unload. Unknown ioctl identities, sizes,
and directions return `ENOTTY` with the shared rate-limited diagnostic. Reads
return `ENODEV`, writes `ENOTTY` (ASSUMED stream policy).

**READ:** `vn_open` uses the actual caller's credentials and namei namespace;
`UIO_SYSSPACE` describes the copied string, not a credential or jail-root
change. The image is opened `FWRITE`, without create or truncate. There is no
prison0 credential bridge. A mount write hold is acquired without a vnode
lock, then an exclusive vnode lock covers checking the file size and all
format writes and fsync. Close releases the opened vnode on success or error.
A non-regular vnode, size mismatch, or length not divisible by 32768 is
refused. Active md backing images or text return `EBUSY`. Native open, copy,
write, fsync and close errors propagate; a short write returns `EIO`.

**ASSUMED:** Preallocation is the caller's responsibility, as in the READ
allocation/format sequence. Exact `va_size` is checked; there is no portable
vnode query proving that every backing extent was allocated by the earlier
`0xc02066a1`. The caller must not concurrently attach or independently modify
the image. Formatting is destructive and not a transaction; an error is not
reported as success, and the caller must discard or reformat a failed image.

## Port and filesystem layout

**READ:** The source is FreeBSD `sbin/newfs/mkfs.c` at the project pin
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`, read from the local FreeBSD tree.
Its complete BSD-3-Clause copyright/license header is retained in
`kernel/sys/compat/sce/sce_ufs_mkfs.c`. Native on-disk structures/macros come
from `ufs/ufs/{dinode,dir}.h` and `ufs/ffs/fs.h`, not copied layout definitions.
The small internal API is `sce_ufs_mkfs(vp, length, td)`: a locked, writable
regular vnode, exact preallocated length, caller thread, integer errno result.
All state is per invocation, so distinct images do not share formatter state.

**ASSUMED implementation parameters:** UFS2, 32768-byte blocks, 4096-byte
fragments, 512-byte accounting sectors, density two fragments per inode
(newfs `NFPI=2`), minfree 8%, maxcontig 1, no clustering summaries. The geometry
retains newfs's packing toward at least four cylinder groups, its map-size
limit with the eight-byte compatibility fudge, and its final-group adjustment.
Very small images use fewer groups. The minimum is 262144 bytes (eight blocks),
including FreeBSD's superblock validation minimum `8 * fs_frag` fragments.
Unrepresentable inode counts return `EFBIG` rather than changing the fixed
density. No filesystem bytes are written on geometry/size validation failure.

**Kept from newfs:** superblock parameter calculations and maximum-file-size
formula; cylinder-group superblock/map/inode/data boundaries; free-fragment
maps, fragment-run counts, reserved inode bits, per-group summaries and totals;
backup superblocks; `fsinit`/`makedir`/`iput` reduced to the single root inode and
`.`/`..` directory entries. Root is inode 2, uid/gid 0, mode 0755, link count 2,
512-byte directory length in one allocated 4096-byte fragment.

**Dropped or reduced:** CLI/device probing, partition labels and offsets,
UFS1, dynamic block/fragment/density tuning, `.snap`, group lookup, random inode
generations, cluster allocation maps, SUJ, GEOM journal, TRIM,
labels, MAC labels, metadata check hashes, libufs disk I/O, forked CG workers,
progress output, dry-run and fault-injection CLI options, and the optional boot
recovery record. All inode tables are initialized to zero with deterministic
generation zero (rather than lazily initializing two blocks with random
generations). Filesystem id and creation timestamps are the only variable
metadata. No encryption is performed; keys and mount options are never stored.
Free data blocks retain their preallocated contents, as with newfs; formatting
is not a secure erase. The determinism check compares reformats of the same
backing contents, excluding filesystem ids and with fixed shim timestamps.

**READ / ASSUMED (op-hdt.40 review N4):** The ADR-016 unclean-stop amendment
enables soft updates without journaling. Like pinned `sbin/newfs/mkfs.c` with
`Uflag` (`newfs -U`), the formatter sets `fs_flags |= FS_DOSOFTDEP`, leaves
FS_SUJ clear, and starts with zero fs_pendingblocks/fs_pendinginodes. Those
counts already come from the zeroed per-format superblock; non-journaled soft
updates need no journal inode or other format-time allocation. The host
inspector checks the exact flags and both zero counts on the primary and all
backups. Native ffs permits an unclean read-write mount, warns and rebuilds
summaries; blocks/inodes leaked by a crash await fsck, an accepted gap. Images
previously formatted without soft updates must be reformatted. No forced
mount or retrofit of old images is added.

**READ:** UFS2 leaves the first 64 KiB for boot use. The formatter zeroes that
area, then writes exactly the two fields needed by
[S29's pre-mount reader](s29-savedata-backend.md#image-fields-consumed-before-mounting):
u32 `0x8000` at `0x20`, u64 `length / 0x8000` at `0x38`. Every other byte of the
first `0x5a0` is zero. The primary UFS2 superblock starts at byte 65536; its
magic is `0x19540119`, and its size/provider size span the entire file with no
partition offset. Backups use `cgsblock`. An initial `FS_BAD_MAGIC` primary
marks formatting in progress; final metadata, backups and the valid primary
are written before `VOP_FSYNC(MNT_WAIT)` and successful return. All writes use
`vn_rdwr(UIO_WRITE, ..., IO_NODELOCKED)` on that same vnode. No buffer-cache
metadata manipulation, external formatter process or additional module exists.

## Host measurements and guest coverage

**READ calculation:** [S28](s28-savedata-create.md#ordered-server-and-creation-path) records the
requested save blocks becoming bytes and a 32 MiB allowance in space checking.
For the requested ShellCore fixture, this task explicitly includes that
allowance in the formatted image: `96 * 32768 + 32 * 1024 * 1024 = 36700160`
bytes, exactly 35 MiB, 1120 blocks or 8960 fragments. This fixture does not
claim that every retail format request includes the space-check allowance.

**MEASURED (host):** The production formatter runs through a `vn_rdwr` shim
using `pwrite` into a temporary regular file, with ASan/UBSan. Header bytes,
primary/backup superblocks, root metadata/entries, inode/free maps, fragment
runs, summary counts, and their consistency are checked independently.

| Image length (bytes) | CG count | Fragments per CG | Inodes per CG | CG bytes | First data fragment |
|---:|---:|---:|---:|---:|---:|
| 262144 (minimum) | 1 | 64 | 128 | 4096 | 48 |
| 36700160 (ShellCore fixture) | 4 | 2248 | 1152 | 4096 | 112 |
| 36732928 (uneven last group) | 4 | 2248 | 1152 | 4096 | 112 |
| 1073741824 (1 GiB) | 4 | 65544 | 32896 | 16384 | 2096 |

**MEASURED (host):** Validation mutates every fixed request byte; unknown
commands include all other encoded lengths/directions. Tests check Orbis-only
admission, open modes, lifecycle rollback/native exec, path-copy/open/size/type
errors, mount-write interruption, active-md refusal, every write failing or
returning short, and fsync/close errors. Different keys produce identical disk
bytes after normalizing filesystem ids. Real FreeBSD kernel-header compilation
and both guest-probe builds are covered.

**Guest tests supplied, not executed:** `tests/orbis/images/mkfs.c` creates an
exclusive jail-local file, preallocates with `0xc02066a1`, opens control with
flags zero and formats it. `tests/orbis/mkfs_guest.sh` then runs in prison0:
`fsck_ffs -n` on the image, `mdconfig` vnode attachment, read-write UFS mount,
checks root ownership/mode and the empty directory, writes and reads a file,
unmounts/detaches and runs `fsck_ffs -n` again. Traps clean up owned resources.
The native probe tests `EPERM` in prison0 and the Sony jail. The runner,
image builder, devfs rules and device contract are wired.

The N4 regression in `nmount_guest.sh` separately formats through ShellCore,
runs `fsck_ffs -n` on the fresh image, and patches the primary superblock at
65536 from prison0: one zero byte at fs_clean's offset 209. The host inspector
asserts that field offset against the pinned native struct fs. The PFS probe
then attaches without reformatting, mounts with flags zero and writes/reads a
file, before its existing persistence, force-unmount and read-only passes.
The fresh-image fsck checks in `mkfs_guest.sh` remain in place. Guest filesystem
acceptance remains unmeasured here because VM/console commands were forbidden.

**MEASURED initial formatter validation (before the N4 correction):**

| Exact command | Pass | Fail |
|---|---:|---:|
| `python3 -m unittest discover -s tests/orbis -p test_mkfs.py -v` | 8 | 0 |
| `python3 -m unittest discover -s tests/orbis -p test_lvd.py -v` | 14 | 0 |
| `python3 -m unittest discover -s tests/orbis -p test_sbl_srv.py -v` | 5 | 0 |
| `python3 -m unittest discover -s tests/orbis -p test_file_allocate.py -v` | 7 | 0 |
| `python3 -m unittest discover -s tests/orbis -p test_sce_preload.py -v` | 1 | 0 |
| `python3 tools/contracts/contracts.py check` | 1 gate | 0 |
| `python3 tests/vhost/build_nodraw.py --out /private/tmp/s29-mkfs-modules` | 2 modules | 0 |
| `git diff --check` | 1 gate | 0 |

The module outputs are `/private/tmp/s29-mkfs-modules/orbis/orbis.ko` and
`/private/tmp/s29-mkfs-modules/opgpu/opgpu.ko`. Existing guest build helpers emit
Python ResourceWarnings for unclosed files; the builds and tests pass. The
host-only use of the full FreeBSD headers also emits two unused static helper
warnings. No Beads command, commit, push, VM or console command was run;
`sce_lvd.c` and all prohibited paths were left untouched.

**MEASURED (N4 correction):** `python3 tests/orbis/test_mkfs.py` passed 8 tests,
zero failures, including exact soft-update flags and pending-count assertions
for each image geometry. The complete op-hdt.40 review command/results table
is in [s29-nmount-pfs.md](s29-nmount-pfs.md).
