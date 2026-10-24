# Application sandbox console and deci terminals

2026-10-24. Scope: the application devfs made by the Sony nmount adapter.
This note proposes chapter 07 text; it does not change an ADR or architecture
chapter. No original firmware or title was run for this change.

## Evidence

- **MEASURED OpenProspero, S24 r59-602:**
  `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/r59-602/trace.txt`,
  lines 6391–6393: child 1080, `SceSysCore.elf`, successfully calls
  `chdir("/")`, then `open("/dev/deci_stdin", 0)` returns errno 2 (ENOENT).
  The application has entered its inner chroot. This is evidence of a missing
  pathname, not evidence that the existing jail terminal transport is broken.
- **READ repository:** `tools/build/orbis-console.sh` creates two jail-owned
  nmdm pairs and four user symlinks in the outer jail's devfs at startup.
  User symlinks belong to one devfs mount and do not appear in LNC's freshly
  mounted application devfs. `sce_mount.c` already passes the jail ruleset
  when mounting that devfs with temporary mount credentials.
- **READ pinned FreeBSD**
  `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`:
  `sys/fs/devfs/devfs.h:struct devfs_rule` and
  `sbin/devfs/rule.c:rulespec_intok` provide hide/unhide, uid/gid/mode and
  included rulesets. There is no rule action to create a link.
- **READ pinned FreeBSD:** `sys/fs/devfs/devfs_vnops.c:devfs_symlink`
  implements `VOP_SYMLINK`, checks `PRIV_DEVFS_SYMLINK`, creates a mount-local
  `DE_USER` entry, covers an existing non-user entry of the same name and
  applies the mount's rules to the new entry. Removal uncovers the old cdev
  without changing its hidden state. `make_dev_alias` would instead create
  a global device alias and cannot replace the host's existing console name.
- **MEASURED retail, existing evidence:**
  `tests/experiments/t2_dev_list.expected` records console mode 0600 and deci
  modes 0666. Choosing nmdm backing and symlinks remains the existing host
  implementation policy, not a claim about retail's underlying transport.

## Decision under ADR-010

Use native `VOP_SYMLINK` on the locked root vnode of each newly mounted
application devfs, before publishing the mount. Four fixed, relative links
use the same endpoints as the existing Sony jail lifecycle policy:

| Sandbox name | Existing jail endpoint | Target mode |
|---|---|---|
| `console` | `nmdm-orbis-sony-consoleA` | 0600 |
| `deci_stdin` | `nmdm-orbis-sony-deciA` | 0666 |
| `deci_stdout` | `nmdm-orbis-sony-deciA` | 0666 |
| `deci_stderr` | `nmdm-orbis-sony-deciA` | 0666 |

**ASSUMED policy:** the fixed `sony` pair names are shared with
`orbis-console.sh` and `config/devfs.orbis.rules`; this is the existing
single-Sony-jail configuration. Supporting another jail naming policy would
require updating those together. No guest-supplied target is accepted.

Rulesets cannot create links in the pinned source. A userspace hook would
need an additional notification and ordering mechanism between LNC's mount
and the child's chroot/open, or a new syscall interface. The synchronous
mount adapter already owns the exact vnode and rollback path, so it is the
smallest place to finish constructing the filesystem. No daemon, driver,
protocol, source patch or new terminal pair is needed.

The helper runs while the adapter holds its temporary mount credentials,
before `v_mountedhere`, the mount list and `vfs_mounted` publication. It
returns each native symlink error; the existing post-mount rollback unmounts
the unpublished filesystem, releasing earlier links with it. Nullfs mounts
do not call the helper. No destination is resolved again by pathname.

Ruleset filtering and target modes remain authoritative on every mount.
No B-side unhide occurs. The console link covers the hidden host console
cdev; `console type tty hide` continues to hide that cdev after link removal
and ruleset reapplication. Opening the relative links reaches the existing
A sides and existing drains, with the existing separation between console
controlling-terminal lifetime and deci stdio lifetime.

## Validation

The `app_sandbox` fixture mounts devfs through Orbis 378 along with app0 and
the word/library view. Its Sony system child uses Orbis 61 and `chdir("/")`,
opens console read-write, deci stdin read-only and deci stdout/stderr
write-only, and writes three distinct markers. The synthetic dynamic Sony
executable repeats these operations after exec. B sides, host memory and
the root disk must return ENOENT from inside the chroot.

The guest shell compares each sandbox target's device number, owner, group
and mode with the outer jail's node, checks that none is the host console,
and checks visibility after `applyset`, removal of the console link and a
second `applyset`. It requires exactly two copies of each marker in fresh
bytes from the appropriate console/deci drain logs. Mount cleanup includes
only successfully journaled mounts, including partial failure paths.

**MEASURED host**, scratch `/private/tmp/op-sandboxdeci`:

- `TMPDIR=/private/tmp python3 -m unittest discover -s tests/orbis`:
  **601 tests, OK, five skips**. The five application-sandbox host tests
  also pass after correcting the fixture's ownership assertion below.
- `TMPDIR=/private/tmp python3 -m unittest discover -s tools/contracts`:
  **112 tests, OK**.
- `python3 tools/contracts/contracts.py check`: **365 syscalls, 34 structs,
  OK**. `git diff --check`: passed.
- All **44** module translation units compile and link using the existing
  OPENPROSPERO build flags and read-only pinned source/build inputs.
  Tested `orbis.ko` SHA-256:
  `30170fc1c14f23b0da727104aa7c8ca697652398988bab5c34d33fce8e4c87b1`.

**MEASURED FreeBSD VM**, QEMU 11.1.2, TCG, eight CPUs. A disposable qcow2
overlay of the existing base image was updated with that module and newly
built fixtures using a scratch UFS payload disk. No shared build/source or
base image was modified. The QEMU wrapper removes the user network device
and uses `-nic none` for this offline fixture.

```sh
TMPDIR=/private/tmp \
  IMAGE=/private/tmp/op-sandboxdeci/openprospero.qcow2 \
  QEMU=/private/tmp/op-fs-sandbox/qemu-offline.py PERSIST=1 \
  python3 tests/orbis/run.py --out /private/tmp/op-sandboxdeci \
    --no-build --no-image --only app_sandbox --only nmount --only console
```

The sandbox check reports:

```text
sandbox-terminal: console 122:600:0:4
sandbox-terminal: deci_stdin 124:666:0:4
sandbox-terminal: deci_stdout 124:666:0:4
sandbox-terminal: deci_stderr 124:666:0:4
sandbox: terminal identities, modes and hidden host console PASS
OP-SANDBOX-CONSOLE
OP-SANDBOX-CONSOLE
OP-SANDBOX-STDOUT
OP-SANDBOX-STDERR
OP-SANDBOX-STDOUT
OP-SANDBOX-STDERR
sandbox: Sony console and deci markers reached jail drains PASS
app-sandbox-rc=0
```

Device numbers are this VM run's identities, not ABI constants. Native nmdm
targets are root:tty (0:4) in both views. The first VM run caught an incorrect
fixture expectation of group 0; the corrected check compares ownership
between views and independently requires the retail modes. The kernel
implementation was unchanged. Initial evidence is retained in `first-*`
logs and `debug-console.log` under the scratch directory.

**Final clean-overlay result: 17/17 checks passed**, including both sandbox
checks, nmount confinement/lifecycle and the console drain/controlling-tty
regressions. Exit **5** is the runner's expected successful partial result;
this is not the full merge gate. No panic, fatal trap or lock-order reversal
was found in the console or result log. Final evidence is
`/private/tmp/op-sandboxdeci/{vm-run.log,checks.txt,results.log,console.log}`.
The reused-overlay intermediate run passed the sandbox checks but hit an
existing nmount fixture `via-0` symlink left from its earlier invocation;
the final run used a fresh overlay. Its intermediate evidence remains in
`reused-overlay-*` logs. After VM exit, both the scratch qcow2 and UFS disks
were deleted; logs, build commands and small fixture artifacts remain.

## S24 re-run — supervisor to fill

No S24 integration result is claimed here. The supervisor should record the
new run directory and the child trace after chroot: the three deci opens
must succeed, the child must reach exec, and any subsequent failure must
have its own evidence. A passing synthetic fixture does not establish ShellUI
startup, graphics or full T2 acceptance.

## Proposed chapter 07 text

> **Application sandbox console and deci terminals (2026-10-24).** LNC's
> application devfs uses the jail's ruleset and receives four mount-local
> symlinks before the nmount adapter publishes it. `/dev/console` points to
> the jail's existing console nmdm A side (0600); `/dev/deci_stdin`,
> `/dev/deci_stdout` and `/dev/deci_stderr` point to its existing deci A side
> (0666). They share the jail's drains and terminal lifetimes. B sides and
> the host console remain hidden, including after removal of the console
> symlink. The pinned FreeBSD rules cannot create links, so the adapter uses
> native `VOP_SYMLINK` on the held, unpublished devfs root and rolls back the
> mount if initialization fails. This adds no driver, pair or userspace
> hook (ADR-010). Research and fixture evidence:
> `docs/research/t2-sandbox-deci.md`, the `app_sandbox` group in
> `tests/orbis/run.py`. S24 integration: supervisor to fill.
