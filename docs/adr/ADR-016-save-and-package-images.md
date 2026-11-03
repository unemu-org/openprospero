# ADR-016 — Save images as a UFS alias, homebrew package images read without Sony keys

Status: accepted (owner decisions 2026-11-01)

## Context

A title's save data on 11.00 is a disk image that the original ShellCore creates and mounts
through the kernel (`docs/research/s28-savedata-create.md`, `docs/research/s29-savedata-backend.md`).
READ, userspace only:

- `/dev/sbl_srv` ioctl `0x40845303` returns a 96-byte key record (written next to the image as
  the `.bin` companion) and `0xc0845302` turns such a record into a 32-byte key. Both carry
  132 bytes.
- Regular-file ioctl `0xc02066a1` (32 bytes) preallocates the image file.
- `/dev/pfsctldev` ioctl `0x8078910f` (120 bytes) formats the image. **The kernel formats it**:
  userspace writes no image bytes and calls no cryptographic function.
- `/dev/lvdctl` ioctls `0xc0286d00`/`0xc0286d01` attach and detach the image as `/dev/lvdN`
  (40-byte envelope, one 56-byte file descriptor, the kernel returns N).
- `nmount` with `fstype pfs` and ten option pairs (`from /dev/lvdN`, `fspath`, `sigverify 0`,
  `ekpfs` = the 32-byte key in hex, `mkeymode SD`, `budgetid`, `playgo 0`, `disc 0`, `errmsg`);
  unmount may pass `0x80000`; LNC then exposes the mount in the title sandbox through nullfs.
- Before mounting, userspace reads the image's first 0x5a0 bytes and uses only the 4-byte value
  at `0x20` times the 8-byte value at `0x38` as the image length (zero: the file length).

S24 (svc5, svc6) shows ShellCore stopping at the missing `/dev/sbl_srv`. Nothing in userspace
sees the image's encryption or inode layout: after mounting, ShellCore and the title use files.

Commercial packages are encrypted with keys we do not have and must never have. Homebrew packages
built with the OpenOrbis tools (LibOrbisPkg) encrypt their PFS with an EKPFS that is derived
only from public inputs, `SHA256(index ‖ SHA256(ContentId) ‖ passcode)`; their header signature,
`IMAGE_KEY` entry and keystone use Sony secrets leaked into LibOrbisPkg (`Keys.cs`), and they
install on a console only because a jailbreak accepts those. Chapter 07 said until now that we
do not write a PFS filesystem and do not mount PKG images.

## Decision

1. **Nothing to do with bypassing protections** (owner, 2026-11-01). No Sony key material in the
   repository, the builds, test fixtures or the VM, including the leaked secrets above, and no
   decryption of content whose key we cannot derive from public inputs. Our kernel stands in for
   the console's secure processor inside the VM, so it answers that processor's requests in the
   VM's own terms (decisions 3 and 8); nothing we produce makes a console accept anything.
2. **`pfs` save images are a UFS alias**, like `exfatfs` in ADR-015. The format request writes a
   header whose `0x20` (block size, `0x8000` as requested) and `0x38` (data blocks) give the
   image length, inside the first 64 KiB that UFS2 leaves unused, and a UFS2 filesystem in the
   same file. The in-kernel formatter is a port of FreeBSD's `sbin/newfs` (BSD). `nmount pfs`
   mounts ffs on the image's LVD device. No encryption: `ekpfs`, `mkeymode`, `budgetid`,
   `playgo` and `disc` are accepted with documented semantics and change nothing on disk.
3. **Save keys are VM-local.** `/dev/sbl_srv` answers the two save-key requests: the record
   holds a random 32-byte key and a VM tag, and conversion returns that key. It also answers the
   keystone requests of decision 8. Every other request is an explicit unsupported error. Save
   images and records are not interchangeable with a console's.
4. **LVD is md(4).** `/dev/lvdctl` attaches a vnode-backed md(4) unit and names it `/dev/lvdN`;
   detach destroys it. Nonzero image offsets (package images) are added with decision 5.
5. **Homebrew package images are read without Sony keys.** A read-only reader in the kernel
   handles the PKG container, its outer PFS and the inner compressed PFSC image. It derives
   EKPFS only from the ContentId and the developer's passcode (supplied with the package;
   OpenOrbis default all zeros), derives the PFS data, tweak and sign keys from it, and verifies
   PFS block signatures when asked (`sigverify 1`). The PKG header signature and `IMAGE_KEY`
   are ignored, never verified or forged. Unencrypted PFS images are accepted as well. A package
   whose key cannot be derived this way is refused with an explicit error.
6. **Where the code lives.** All of it is our own BSD code in `sys/compat/sce`, built into
   `orbis.ko`; no new process, module or protocol. LibOrbisPkg (LGPL-3) is a format reference
   and a test-time producer outside the merged build; no code is copied from it and no
   `Keys.cs` material is used.
7. **Out of scope here:** installing packages through the original installer (op-q8o.3, which
   checks package signatures), PlayGo and disc images.
8. **Keystone verification succeeds** (owner, 2026-11-01). ShellCore needs only 96 readable
   bytes of the title's `sce_sys/keystone`, copies it into a new save, and on reopening sends the
   save's copy to `/dev/sbl_srv` `0xc0a84b01`/`0xc0a84b02` (168 bytes) before comparing it byte
   for byte with the title's (`docs/research/s29-keystone.md`). Both requests return success:
   genuine keystones get the console's answer, and only a tampered keystone passes where a
   console would refuse it; ShellCore's own comparison still binds a save to its title. Titles we
   build get a keystone from our own tool, never from tools that embed Sony secrets.

## Consequences

- `getfsstat`/`statfs` report UFS for save mounts, and free-space numbers follow UFS overhead,
  not PFS. A console experiment on an own save measures what titles see
  (`sceSaveDataGetMountInfo`); the translation follows the measurement if they differ.
- One ported formatter (newfs) in the kernel, an md(4) dependency, and a read-only PFS/PKG reader
  with AES-XTS and HMAC-SHA256 through the kernel crypto framework.
- A tampered title or save keystone is accepted by the VM's SBL where a console refuses it.
- The reader cannot tell homebrew from other packages built the same way, for example repacks
  made elsewhere with a known passcode. What a user runs is the user's responsibility; the VM
  does not police content (owner, 2026-11-01).

## Re-evaluation

When a component reads save-image bytes beyond the header fields above, checks the filesystem
type of a save mount, or depends on PFS-specific semantics (sizes, limits, timestamps) that UFS
does not give; when the original installer path (op-q8o.3) is designed.

## Amendments

- **2026-11-01, how LVD uses md(4) (op-hdt.38, `docs/research/s29-lvd.md`).** md has no exported
  attach API; our module calls the mdctl cdev's ioctl from kernel context with a kernel
  `md_ioctl` and the path placed directly after it, the convention `vfs_mountroot` already uses.
  The control vnode is resolved once in prison0; mdctl and `md*` stay hidden from the jail. The
  name `/dev/lvdN` comes from a one-slice GEOM provider over the md unit (the exported slicer),
  which also gives package images their nonzero offset; N is md's automatic unit (the retail
  first number is unknown). No FreeBSD change.

- **2026-11-01, save filesystems survive an unclean stop (op-hdt.40 review).** The formatter enables
  soft updates (`FS_DOSOFTDEP`, no journal), as `newfs -U` does, so a save left unclean by a
  crash mounts read-write again (ffs warns and rebuilds the summaries); leaked blocks or inodes
  stay until an fsck, an accepted gap. Save images are mounted with `MNT_UNTRUSTED`, because their
  bytes are writable from the jail, and a PFS mountpoint is exactly one component under
  `/mnt/pfs`, the retail shape.

- **2026-11-03, titles run without trophies (op-q8o.8, `docs/research/t6-celeste-boot.md`,
  Blocker 2).** Original ShellCore installs a title's trophies at launch: it promotes
  `sce_sys/trophy/trophyNN.trp` from the title's source directory (`m_app0_dir`, not `/app0`).
  On the VM's genuine-CEX identity a loose-file source supplies no NP communication signature,
  so promotion fails with `0x805516f9` (`SCE_NP_TROPHY_ERROR_NPCOMMSIGN_NOT_FOUND`) and the
  launch fails. Commercial trophy configuration (ESFM) is decrypted with a Sony built-in key,
  which decision 1 rules out even when original code does the decryption. Owner decision: the
  VM runs titles without trophies. Where the VM installs a full title tree (the dev loop's
  read-only p9fs mount), prison0 mounts the base system's empty `/var/empty` read-only with
  nullfs over the title's `sce_sys/trophy` and logs the policy for that title. Promotion then
  finds zero entries and takes the original zero-entry exit, the same one as for an absent
  directory. The title's files stay unchanged. No signature is fabricated, no trophy data is
  decrypted, and trophy APIs keep the original server's answers (registration reports
  `0x80551626`, `SCE_NP_TROPHY_ERROR_TITLE_CONF_NOT_INSTALLED`, or an earlier NP error); the VM
  does not make them succeed. `--title-app` staging copies no trophy directory. Scope: the
  overmount covers the source path that ShellCore's launch promotion reads. FreeBSD nullfs does
  not show submounts of its source, so the sandbox's nullfs alias (`/app0`) still lists the
  title's own trophy files; the title may read them, and a later promotion through that alias
  would fail with an NP error instead of finding zero entries. Which path the registration
  retry uses for a normal launch is not established; the Celeste run records it (op-q8o.8).
  Trophies for openly supplied plaintext trophy data are the proper path, op-q8o.9.

- **2026-11-03 (later), titles are installed like on a console; supersedes the trophy-free
  amendment above (owner decision, `docs/research/t6-celeste-boot.md`, Blockers 6 and 7).**
  The trophy-free VM was not enough: Celeste's `sceNpTrophyRegisterContext` returns
  `0x805516f9` (`NPCOMMSIGN_NOT_FOUND`) and the game exits, and every commercial title has
  trophies. Decision 1 gets one exception, for the owner's own content inside the VM: the
  VM's installer places the title's own files where the console's installer puts them
  (for example `sce_sys/npbind.dat` and `nptitle.dat` under `/system_data/priv/appmeta/<ID>/`),
  and original Sony userspace (ShellCore) may process that content with its own built-in keys,
  exactly as it does on a console. The project still never extracts, stores, logs, derives or
  uses a Sony key itself, our code decrypts nothing, nothing is shipped with Sony keys, and the
  dump's key files (`entry_keys`, `image_key`, `license.dat` and the like) are never read.
  Keys the console's secure processor would generate for storage (trophy records at
  `/dev/sbl_srv`) are VM-local, as for saves (decision 3). Blocker 7 shows that copying files
  into appmeta is not enough: the dev loop's loose launch is a debugger class that ignores
  appmeta binding, and only the package source supplies bind data to trophy promotion. The
  owner chose the package route (op-q8o.3): our tool builds a VM-only package from the dump,
  the original installer installs it, and the title launches as an installed title. The
  `/var/empty` trophy overmount stays until that route installs and launches the title;
  op-q8o.8 is superseded.

- **2026-11-03 (ADR-017), trophy APIs for titles come from the VM trophy library.** For title
  processes the sentence "trophy APIs keep the original server's answers" of the trophy-free
  amendment is superseded: titles load our own libSceNpTrophy (ADR-017). The `/var/empty` overmount
  stays a dev-loop staging rule for ShellCore's launch-time promotion, not a policy of the
  installed system; package promotion is re-examined in op-q8o.3.

## Sources

- `docs/research/s28-savedata-create.md`, `docs/research/s29-savedata-backend.md`,
  `docs/research/s28-title-services.md`.
- Beads op-hdt.32, op-hdt.34 (S29), op-q8o.3.
