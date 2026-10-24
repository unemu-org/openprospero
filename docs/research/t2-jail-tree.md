# T2 — retail root directories in the Sony jail

2026-10-24; branch `t2/jailtree`, base `main` f82fe55. No retail kernel read.
**READ** is original 11.00 Sony userspace, described in our own words;
**MEASURED** identifies a retail capture or an OpenProspero run explicitly;
**ASSUMED** identifies implementation policy or missing evidence.

## Evidence and limits

The retail root inventory is `t2_fs_inventory.expected` in commit b04a924,
also supplied at
`/private/tmp/claude-501/-Users-mikolajmikolajczyk-src-orbkit-dev-openprospero/79716b22-7283-4e55-b511-c8b33921e104/scratchpad/t2_fs_inventory.expected`.
**MEASURED retail:** it prints directory-entry types, lstat modes and sizes.
Despite the task's description, neither this file nor its probe prints uid/gid
or statfs/mount information. The probe's `root` prefix means an entry of `/`,
not its owner. Consequently **ownership 0:0 is ASSUMED**, and **plain persistent
directories, including `/system_tmp`, are ASSUMED**. A small st_size does not
establish tmpfs. No available READ on this launch route establishes a tmpfs
mount for those sources. Obtain uid/gid and statfs on retail to replace these
assumptions; do not call the configured owners measured.

S24 input is `obj/s24/runs/r55-devfs/{trace,terminal}.txt` in the main workspace.
ShellCore input is `obj/ps4fw-11.00/11.00/system/vsh/SceShellCore.elf`.
SHA-256 fingerprints:

| Input | SHA-256 |
|---|---|
| r55 trace.txt | `c94adbec1e8334726f3f9dc4ec11ead296193cefa5837898cc32c20d6333a781` |
| r55 terminal.txt | `947c4cc8ef805e891d4760a6bb843cb2d9ce2b411e48d5d57250c8a00be966d5` |
| ShellCore ELF | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |

## Launch sources (READ)

NPXS20001 has sandbox type 0 (retail probe recorded in
[t2-fs-sandbox-type.md](t2-fs-sandbox-type.md)); other application flags still
gate individual mounts. Addresses below are image-relative virtual addresses.
`R` below denotes `/mnt/sandbox/NPXS20001_000`; `W` denotes the generated word
subdirectory. Sony's `target` option is the source; `fspath` is the destination.

| Source directory | Destination / condition |
|---|---|
| `/system_ex/app/NPXS20001` | `R/app0`, ProcessStarter's unpacked application view (see t2-nmount) |
| none (devfs) | `R/dev`, initializeMountRoot +0x31efd0 |
| `/system_tmp` | `R/system_tmp`, +0x31f063; helper receives initial flags 0, processMount can augment them |
| `/user/data` | `R/data`, +0x31f102; development-mode branches |
| `/host`, `/hostapp` | matching names under R, +0x31f173/+0x31f1e4; development-mode branches |
| `/preinst/common`, `/preinst/priv` | child directories into `R/W/common` and `R/W/priv` |
| `/preinst2/common`, `/preinst2/priv` | same, next layer |
| `/system/common`, `/system/priv` | same, next layer |
| `/system_data/common`, `/system_data/priv` | same, next layer |
| `/user/common`, `/user/priv` | same, last layer |
| `/user/temp/common_temp` | `R/W/common_temp`, +0x31f7e7 |
| `/system_data/nobackup/temp/sqlite/system` | `R/W/sqlite`, type 0/1, +0x31fba9; types >1 use the sibling `other` instead |
| `/system_data/nobackup/temp/becore` | `R/W/becore`, +0x31fdac |
| `/user/av_contents` | `R/av_contents`, +0x3201cf; another application-kind branch mounts `photo`, `video`, `thumbnails` read-only and `content_tmp/<app>` at `av_contents/content_tmp` |
| `/user/bgft` | `R/bgft`, +0x3202a0; application attribute gate |
| `/user`, `/system_ex` | matching names under R, +0x320310/+0x320380 on that gated branch |
| `/system_ex/common_ex/lib` | `R/W/common_ex/lib`, +0x3206e2 |
| `/system_data/settings` | same suffix under R, +0x3207c2 |
| `/update` | `R/update`, +0x32085e; platform predicate gate |
| `/user/home` | same suffix under R; type 0/1 has a whole-home branch, other modes/attributes select per-user views |

The ten common/private entries are the actual mount table at **+0x139a5b0**,
walked at +0x31f2c5..+0x31f514 in 16-byte entries. For type 0 both common
and private entries are included. The +0x3198a0 helper opens each source,
enumerates directory children, and nullfs-mounts those children under the
corresponding word/common or word/priv destination. Missing enumeration
roots do not imply a request to mount invented contents. Empty `/preinst2`
therefore does not justify inventing `/preinst2/common` or any child assets.

**Correction to earlier research:** +0x31f2f6 tests the common/private table's
private flag, not a USB/root table flag as t2-fs-sandbox-type.md describes.
The separate +0x139a490 table contains `/backup`, `/restore`, `/parent`,
`/user`, `/system_data`, `/system_ex`, `/av_contents`, `/usb0` through `/usb7`,
`/disc`, `/sce_sbx`, `/mnt`. Its inspected consumer at +0x31540d calls
the recursive cleanup helper +0x316130 with a depth. These names appear
in r55's failed-launch cleanup. Their presence is **not** evidence of an
nmount source request for every name. None of `/backup`, `/restore`,
`/parent`, `/av_contents`, `/usb0`..`/usb7`, `/disc`, `/sce_sbx` is a measured
retail root entry; none is provisioned here. Retail `/usb` is a different name.

For completeness, the remainder of initializeMountRoot (+0x320872..+0x32261c)
has feature/title/attribute-gated source paths beyond the base type-0 setup:
`/parent/app0`, `/user/appmeta`, `/system/vsh/sce_video_service`,
`/user/data/sce_omsk`, `/user/temp`, `/user/music_player_service`, `/user/system`,
`/system_ex/vsh_asset`, `/mnt/rnps`, `/system_ex/rnps`,
`/system_data/httpcache/nobackup/<selected-name>`,
`/system_data/priv/system_log/debug/log`, and per-user directories under
`/user/home/<user>` (including `webbrowser`, `webkit/webbrowser`, `ime/user_dic`).
Development overrides can also use `/hostapp/system/common` and
`/hostapp/system/priv`. These are conditional READ source candidates, not
additional measured NPXS20001 requests or authority to fabricate subtrees.

## Complete r55 missing-root census (MEASURED OpenProspero)

The failure-only trace contains **286** `orbis_nmount` failures, all six
iovecs, flags 4, ENOENT; the terminal contains **286** identical reports
for `/system_tmp` → `R/system_tmp` (first terminal:168, trace:5663).
The destination mkdir succeeds at trace:5662. Thus the final flags-4 request
is measured. **READ:** processMount +0x3171d9 calls a source/destination
path-policy helper (+0x2ec7f0), then ORs its result into the incoming flags
at +0x317224; initial helper flags are not necessarily final syscall flags.
Successful app0/devfs requests are not enumerated by this failure-only probe.
No later LNC source is reached before this failure on these attempts.

| Missing retail root / relevant trace lines | Failure |
|---|---|
| `/eap_user`, :1439 | open `/eap_user/data/sce_coredumps`, ENOENT |
| `/system_tmp`, :1494, :5663 | unlink `mdbg0_dbgp`, then nullfs source lookup |
| `/system_data`, :2263..2283 | mkdir/open `TRASH`, rename old becore/temp and nobackup/temp, mkdir nobackup/temp; ShellCore only creates the root at :2286 |
| `/hostapp`, :5288 | open `updater_config.json`, ENOENT |
| `/update`, :5300 | open `updateinfo.bin`, ENOENT |

The other roots in ENOENT path records already exist or are alias/fallback
names: `/data`, `/dev`, `/mnt`, `/preinst`, `/system`, `/system_ex`, `/user`,
and `//priv`, `//common`. `/preinst` failures name missing font files;
root creation cannot supply them. The latter two are sandbox library-search
fallbacks, absent from the retail root inventory, so are not created.
All `/mnt/sandbox/...//backup`, `//restore`, `//parent`, `//user`,
`//system_data`, `//system_ex`, `//av_contents`, `//usb0`..`//usb7`, `//disc`,
`//sce_sbx`, `//mnt` and generated-word open failures belong to sandbox
cleanup, not missing host top-level directories. Missing device nodes,
databases, fonts and JSON files stay missing; this change fabricates none.

## Image policy and measured modes

`config/sony-tree.mtree` is installed by `tools/build/sony-tree.sh`, called
from mkimage **after** IMAGE_EXTRA. It creates empty directories, preserves
supplied firmware/state, and replaces duplicate base METALOG entries so
makefs sees one authoritative mode and numeric owner for each path.

| Retail directory names (MEASURED) | Permissions (MEASURED) |
|---|---|
| `adm app_tmp data eap_user eap_vsh hdd host hostapp mnt preinst preinst2 system system_ex update usb` | `0777` |
| `system_data system_tmp user` | `0755` |
| `dev` | `0555`; existing filtered devfs, managed separately |

All 18 ordinary retail root directories are provisioned, including those
not reached in r55, to keep the root census explicit. `user/data` remains
the existing SysCore mountpoint (0755 and owner 0:0 **ASSUMED**, not part of
the top-level measurement). No retail regular file is synthesized. Existing
firmware subtrees come only from IMAGE_EXTRA; application-created descendants
retain their own metadata. No TRASH/database/nested source content is seeded.

`orbis-jail.sh` still mounts `/` read-write at `/jails/sony`, with its existing
filtered devfs. Directories therefore reside in the image's stateful UFS
underlay, not in the covered `/jails/sony` mountpoint. Removing/recreating
the jail does not discard `/system_data` or any other state. This also leaves
`/system_tmp` persistent for now (**ASSUMED fallback**). There is no tmpfs
mount, new mount cleanup rule, new filesystem, or kernel path translation.
The existing shared-root limitation described in chapter 07 still applies.

## Validation

Host: `test_jail_tree` runs the real installer against an empty staging tree,
checks independent inventory modes, empty directories, numeric METALOG
ownership, replacement of `/mnt` metadata, and preservation of firmware/state
on a second invocation. `test_jail_mounts` now models the image underlay
before testing lifecycle rollback and persistence. The selectable `jail_tree`
VM group runs `jail_tree_guest.sh` **inside sony**, using native stat to check
directory type, exact permissions and configured numeric owners without mkdir.

**MEASURED host:** 54 tests in `test_jail_tree`, `test_run`, `test_selection`,
and `test_nmount` passed; all 13 `test_jail_mounts` tests passed, and the
expanded data/system_data persistence case passed again after its update.
`python3 tools/contracts/contracts.py check`, shell syntax checks, and
`git diff --check` passed.

VM scratch is `/private/tmp/t2-jailtree.IhHC0c`. A direct mkimage install
could install world but stopped at `installkernel`: `install: orbis.ko:
No such file or directory` for this worktree's unbuilt module object path.
For the focused run, the existing main-workspace `obj/image/stage` was
copied into scratch, then the **current mkimage configuration/IMAGE_EXTRA,
sony-tree installer, makefs and mkimg steps** were executed there. The existing
installed kernel/world were reused; no kernel rebuild is claimed. The copied
stage includes firmware and needs IMAGE_SIZE=10g (6g is too small). Build
commands and diagnostics are in `mkimage.log`, `assemble.sh`, `assemble.log`.
The current test payloads and packed plan were built in scratch.

Focused command:

```sh
IMAGE=/private/tmp/t2-jailtree.IhHC0c/focused/openprospero.qcow2 \
  python3 tests/orbis/run.py --out /private/tmp/t2-jailtree.IhHC0c/run \
  --no-build --no-image --only jail_tree --only nmount
```

**MEASURED FreeBSD VM:** all **11/11** selected checks passed, including
the in-jail layout and nmount aliases/refusals/lifecycle. Runner exit **5**
means a passing partial run, not a full merge gate. The guest powered off
normally (uptime 1m1s). Logs and `run/checks.txt` remain in the scratch
directory; disk images and copied staging trees were deleted after shutdown.

S24 re-run — supervisor to fill

The focused layout VM test is not an S24 ShellUI launch; no claim is made
that this resolves the next missing nested directory, content or mount option.

## Proposed chapter 07 text (not applied)

> The image provides the measured retail top-level directories before Sony
> startup. Their permissions come from the 11.00 root inventory; ownership
> 0:0 is currently assumed because the inventory did not capture owners.
> `/system_data` and the other directories live in the writable filesystem
> beneath the jail's nullfs root and survive jail recreation. `/system_tmp`
> is provisionally a plain directory too: the available evidence does not
> establish its retail backing filesystem. No database, asset, or application
> content is invented. ShellCore builds its application views with its own
> nullfs/devfs requests, including `/system_tmp` and common/private child
> views. See `docs/research/t2-jail-tree.md` for source paths, evidence limits,
> the r55 failure census and verification.
