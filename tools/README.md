# Board builds and gates

`tools/check.sh all --vm-host bc250` sends the current committed HEAD to the
BC-250 and runs the entire gate there: pins, keys, contracts, world/kernel,
image preparation, smoke and Orbis. The Mac creates a Git bundle, sends source
and collects evidence; it does no build, image preparation or local pin check.
A local `tools/check.sh all` still runs natively on the current host.

```sh
tools/check.sh all --vm-host bc250 --dry-run
tools/check.sh all --vm-host bc250
python3 -B tools/gate_remote.py dev up --celeste --window
python3 -B tools/gate_remote.py dev fps --seconds 120
python3 -B tools/gate_remote.py dev backend
python3 -B tools/gate_remote.py dev down
```

`dev up` defaults to GPU sync profiling off, including when an existing board
environment exports `OPGPU_PROFILE_SYNC`. Use `dev up --profile-sync` to enable
it for diagnostic runs; it affects frame rate. Backend restarts and kernel
reloads preserve the session mode. The `profile_sync` boolean is recorded in
remote dev status and `options.json`, retained under
`~/op-private/runs/dev-*/` after `dev down`. Compare FPS only between runs with
the same mode; older archives without this field have an unknown mode.

Gate and `dev up`/`dev backend` require a clean worktree, including untracked
files. `--allow-dirty` explicitly sends **committed HEAD only**, excluding local
changes. It does not test uncommitted changes. Source is a complete Git bundle,
including contracts and build patches, checked out detached at the verified SHA
in the fixed `~/op-gate/src` checkout. Only this managed checkout is replaced and
cleaned between runs. External checkouts and private inputs are never mirrored.
Both gate and dev reserve `~/op-gate/vm.lock` before transfers or checkout changes.

## Board environment

The first checkout copies `tools/board-env.sh` to `~/op-gate/env.sh` if that file
does not exist. Every board build and dev command sources that Bash file. Edit
it **on the board** for host settings; later checkouts preserve it. Review the
template when updating an existing environment. The fish login shell is handled
by explicitly running SSH commands through Bash. SSH uses `BatchMode=yes`.

The template selects the existing pinned FreeBSD checkout at
`~/src/orbkit-dev/freebsd-src` and persistent objects at `~/src/orbkit-dev/obj`.
Keep both paths fixed: FreeBSD object paths include the source path, so changing
it loses incremental builds. The native gate applies and verifies the registered
FreeBSD patches in its pins step; build.sh uses the same helper. The Linux host
patches include `<sys/stat.h>` for mtree and a GNU-date fallback for newvers.sh.
No date shim or scratch FreeBSD checkout is needed. The LLVM fallback in build.sh
and mkimage.sh recognizes both Debian's `/usr/lib/llvm-21/bin` and Arch's
`/usr/lib/llvm21/bin`; an explicit `LLVM_BINDIR` wins.

Firmware comes from `~/src/orbkit-dev/obj/ps4fw-11.00/11.00`, never the old
`~/op-private/fw` path. The file also holds SDK/ABI/toolchain locations, .NET
settings, Cargo target cache, KVM/QEMU and display settings. These settings are
read on the board, not copied from the Mac environment.

The host needs Python 3 (with tomllib), Git, rsync, user systemd with lingering,
read/write access to `/dev/kvm`, distribution QEMU/qemu-img, xorriso, Rust/Cargo
with `x86_64-unknown-freebsd` and cached locked dependencies, LLVM/Clang/lld 21,
Lua 5.4, CMake, bc, time and the usual FreeBSD Linux cross-build dependencies.
The prepared SDK, ABI, orbdata, kit, compat and x86jit checkouts must already
exist at the configured paths and pins. On the current Arch board the official
LLVM tools need `libxml2-legacy`; OpenOrbis PkgTool needs `openssl-1.1` and
`DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1`. Provisioning these inputs is separate
from the transport; the tools do not install packages or modify sibling sources.

QEMU pins are per host in `tools/pins`: macOS keeps `QEMU_TAG=v11.1.2` and its
patched source build; Linux checks the distribution binary against
`QEMU_KVM_TAG=v11.1.4`, with no QEMU source checkout, patches or commit check.
There is no TCG fallback on the board. The guest CPU masks and embedded reference
identity/topology stay the common profile.

The world preflight reports `reuse`, `incremental`, or `cold: <FreeBSD reason>`.
It evaluates the pinned FreeBSD epoch/options checks without running their
cleanup. `reuse` skips buildworld only for a successful stamp with the same
FreeBSD HEAD, applied patch content hashes and full evaluated option list.
An absent or old stamp alone needs at most an incremental build. Existing
schema 1/2 stamps are readable. Kernel builds keep FreeBSD's dependency rules.

Run only the preflight on the board after the updated source is present:

```sh
bash -c 'cd "$HOME/op-gate/src" && source "$HOME/op-gate/env.sh" && OP_ALLOW_COLD=0 tools/build/build.sh preflight'
```

A cold prediction exits nonzero and prints FreeBSD's exact reason, the changed
options where applicable, and the roughly 75-minute BC-250 budget. Only cold
builds require `OP_ALLOW_COLD=1` or `--allow-cold`; incremental/reuse do not.
`tools/build/build.sh all --allow-cold` and `tools/check.sh all --allow-cold`
explicitly permit the cold path. Preflight itself runs no world/kernel target
and never updates FreeBSD's saved epoch/options markers or the completion stamp.

## Gate evidence and recovery

By default, gate evidence returns to `$MAKEOBJDIRPREFIX/check/<run-id>/` on the
Mac: `check.log`, `source-commit`, `exit-status`, and `logs/` containing
`timings.tsv`, each gate step's log and Orbis evidence. The board retains the
same archive at `~/op-gate/<run-id>/`. Prepared payloads and firmware-bearing
staging trees are removed before the exit marker appears; only logs/metadata
are fetched. The native gate's exit code is returned unchanged (including 3 for
image/board in use, 4 for unpinned and 5 for skips). Transport/evidence failures
return failure.

Use `python3 -B tools/gate_remote.py --host bc250 --timeout 21600` to set the
whole-job deadline, including the cold build; six hours is the default. `--out`
selects a fresh local archive directory, and `--run-id` selects the board run ID.
All dry runs avoid file writes and subprocess/network operations; an explicit
prepared `dev --image-dir` may inspect the existing local image read-only.

A systemd unit owns each long job. Its stop hook uses a private copy of the
helper from that run, so a later checkout cannot change cleanup code. Gate uses
`op-gate-<run-id>.service`; dev uses `op-dev-<run-id>-session.service`.
An ungraceful client loss can leave the unit running. Inspect the unit and the
reservation before recovery:

```sh
ssh -o BatchMode=yes bc250 "bash -c 'systemctl --user status UNIT'"
ssh -o BatchMode=yes bc250 "bash -c 'systemctl --user stop UNIT'"
```

A stale or interrupted reservation is refused. A disconnect before unit
submission can leave a source bundle and reservation; inspect its owner and
confirm no build or VM is running before manual recovery. Never remove a live
owner's lock or signal an unrelated QEMU.

## Dev image cache

Normal `dev up` computes the image input key on the board and builds world,
kernel and image there on a miss. The two-entry cache is
`~/op-gate/images/<key>/`; `last-good` points to the latest successful entry.
The key covers kernel/runtime/image recipes, contract locks, toolchain overrides
and firmware identity/size/mtime. Graphics or host helper edits keep the image
key. Complete artifacts are validated before publication, and a failed rebuild
preserves the prior image and pointer. `--rebuild-image` forces a board rebuild.
`--image-dir DIR` remains an explicit option for uploading an already prepared
image; it never triggers a Mac build.

The backend is built with Cargo on the board after image selection. `dev backend`
stops the current guest, checks out the new committed source in the same fixed
checkout, rebuilds the backend and restarts the session with its saved image and
options. It does not rebuild the image. `reload-kernel PATH/orbis.ko` still
uploads an explicitly supplied module. `down` preserves cached images and
archives session evidence under `~/op-private/runs/`; it does not delete private
input trees.
