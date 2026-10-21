# M0: pinned sources and build reproducibility (`op-bmr.40`)

Status: done (M5 Pro, macOS, TCG). Labels: **MEASURED** (measured), **READ** (read in the
source), **ASSUMED** (assumed).

**Summary (MEASURED):** two kernel builds from a clean obj give byte for byte the same 2592
files (`kernel`, `kernel.full`, `kernel.debug`, every `*.ko`, `*.ko.full`, `*.ko.debug`), also
from a repository checkout at a different path. Two images from the same obj have the same 40 149
files in the stage tree and the same UFS file system; they differ only in GPT identifiers
(disk GUID, GUIDs of the two partitions and two CRC sums), because `mkimg` on macOS takes the UUID
from `uuid_generate_time` and ignores `-t`.

## What is pinned

The file `tools/pins` (to be sourced from the shell) holds:

| Source | Pin | Patches |
|---|---|---|
| FreeBSD `stable/15` (`https://git.freebsd.org/src.git`) | `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7` (2026-10-15 20:44:46 −0700, „MFC: MFV: zlib: Fix buffer overflow bug …”) | `systrace-abi-header`, `macos-libsysdecode-mktables` (macOS only) from `tools/build/patches/` |
| QEMU (`https://gitlab.com/qemu-project/qemu.git`) | `v11.1.2`, `4fc49f46dc95d4a27de2509e7fceb2931e91faeb` | `vhost-user-kick-pipe` (default, ADR-011); `vhost-user-base-reconnect` optional (`QEMU_EXTRA`, `op-5ry.34`) from `tools/qemu/patches/` |

- What is pinned is what the checkouts stand on (READ, `git reflog`): `freebsd-src` has not moved
  from `03d26200a` since the clone of 2026-10-16, `qemu-src` has not moved from `4fc49f4` since the
  clone of 2026-10-17. All builds and tests since then ran from these commits; that this covers the
  last green tests on `main` is ASSUMED (from dates, not from logs).
- State of the checkouts (MEASURED): in `freebsd-src` only the two files of both patches are changed;
  in `qemu-src` `vhost-user-kick-pipe` and `vhost-user-base-reconnect` are applied (build with
  `QEMU_EXTRA`). QEMU from Homebrew on `PATH` is also 11.1.2 (boot and ABI tests use it).

## Checking the pin (after review round 1)

All checks are in `tools/pins`, and `build.sh`, `mkimage.sh`, `build-qemu-macos.sh` and `check.sh`
call them. Errors have names („pin mismatch: …”, „patch error: …”).
`OP_PIN_OVERRIDE=1` turns "pin mismatch" into a warning; it does not turn a patch error into one.

- `pin_check`: checkout at another commit.
- Patches come from named lists (`FREEBSD_PATCHES`, `QEMU_PATCHES`, `QEMU_OPTIONAL_PATCHES`), not from
  `*.patch`: a `.patch` file in the patch directory without a name in `tools/pins` is an error, and so is
  a name without a file. `QEMU_EXTRA` accepts only patches from `QEMU_OPTIONAL_PATCHES`.
- `freebsd_tree_check` (`build.sh` after applying the patches, `mkimage.sh`, `check.sh`): the tree is
  exactly the commit under the pin plus the patches in force on this host, **by content**:
  - files that the patches do not touch: no changes, no untracked files and no ignored files
    (`git status --porcelain --untracked-files=all --ignored=matching`, the real index, so it is fast).
    The tree under the pin has no ignored file at all (MEASURED: 0 `!!` entries, 0.3 s), so every such
    file is an error;
  - files that the patches touch: content equal to that in a temporary index (`GIT_INDEX_FILE`) built
    from the commit under the pin with the patches applied by `git apply --cached`. Comparing only these
    files keeps the check at 0.8 s on the FreeBSD tree (MEASURED); the rest is covered by `git status`;
  - an error of `git apply --numstat` has its own name;
  - both places fail safely: a failed `git show` gives an empty `cmp` stream, that is a difference; a
    path with a space splits into nonexistent names, so the comparison fails (comments in `tools/pins`).
- Checked (MEASURED) on the real tree (passes) and on a small test repository with one patch: a clean
  tree passes; an untracked file, different content of a file from the patch, a changed file outside the
  patches, an ignored file (`*.o` with `.gitignore`), a patch not applied, a patch without a name, a name
  without a file and a broken patch (`--numstat`) each give an error; with `OP_PIN_OVERRIDE=1` pin errors
  give a warning and exit code 0.
- `REPRODUCIBLE` accepts only 0 or 1.
- `SOURCE_DATE_EPOCH`: the value and its source are printed („pin <commit>”, „caller”, „override
  tree HEAD”, when the commit under the pin is not in the tree). A value from the caller that differs from
  the commit time under the pin gives a warning. **Intended:** the source remains the commit time under the
  pin even when the tree is overridden, because the date in the version string is the date of the base
  tree, and changes on top of it change the results anyway.
- `check.sh` extracts the version field from `qemu-system-x86_64 --version` (or `$QEMU`) and compares it
  with `=` to the version under the pin (MEASURED: Homebrew 11.1.2 passes; fake outputs with "version
  10.0.0" and "version 11.1.20" give FAIL in the pins step; an earlier pattern match without an end let
  11.1.20 through). **Limit:** the version is checked, not the commit or the patches the binary was built
  from.
- New target `build.sh kernel-toolchain`: host tools that `buildkernel` needs, for an obj tree with the
  kernel only.

## Reproducibility: settings

Only stock FreeBSD mechanisms (ADR-010), READ from the sources under the pin:

- `WITH_REPRODUCIBLE_BUILD` (default in `build.sh`; `REPRODUCIBLE=0` turns it off): `sys/conf/kern.opts.mk`
  lists it as off by default, but in a build through `buildkernel` the default "yes" from
  `share/mk/bsd.opts.mk` applies (MEASURED below); an explicit option removes this dependency. When on, it
  removes the user, the host and the path from the version string (`sys/conf/newvers.sh`) and paths from
  the debug data (`kern.post.mk`, `kmod.mk`, `bsd.debug.mk`).
- `SOURCE_DATE_EPOCH`: by default the commit time of HEAD of the FreeBSD tree (under the pin 1792122286),
  as `Makefile.inc1` does for packages; `newvers.sh` takes the date from it.
- Image: `makefs -T "$SOURCE_DATE_EPOCH"` (inode times, superblock time and the `random()` seed for
  `di_gen`, `usr.sbin/makefs/ffs.c`) and `mkimg -t "$SOURCE_DATE_EPOCH"` (GPT UUIDs,
  `usr.bin/mkimg/uuid.c`). On macOS `-t` does not work for UUIDs (MEASURED below).

## Reproducibility measurements (MEASURED, M5 Pro)

Sizes: the main obj tree 11 GiB (world + kernel; kernel obj 2.7 GiB, `tmp` 1.3 GiB), `obj/image`
11 GiB (raw 6.0, qcow2 2.4, stage 2.4). Kernel-only tree (`obj/m0-pin-a`, removed after the
measurements): `kernel-toolchain` 83 s and 169 MiB, after `buildkernel` 2.8 GiB. Before each build the
kernel obj was removed completely (a clean kernel obj). The tools from `kernel-toolchain` were shared,
as was the compiler.

| Build | Settings | Time | Comparison result |
|---|---|---|---|
| base1 | stock (`build.sh` from 4b9d103: no explicit `WITH_REPRODUCIBLE_BUILD`, no `SOURCE_DATE_EPOCH`) | 114 s | — |
| base2 | `REPRODUCIBLE=0` (`-DWITHOUT_REPRODUCIBLE_BUILD`) | 104 s | all 2592 files differ from base1 |
| rep1 | `WITH_REPRODUCIBLE_BUILD` and `SOURCE_DATE_EPOCH` | 101 s | against base1 only `kernel`, `kernel.full`, `kernel.debug` differ |
| rep2 | as rep1 | 109 s | **all 2592 files as in rep1** |
| rep3 | as rep1 and the mapping of the repository path in the modules (below) | 127 s | against rep2 only 3 modules outside the tree (`.ko`, `.full`, `.debug`) differ |
| rep4 | as rep3, from a copy of `kernel/` and `tools/` at another path | 126 s | **all 2592 files as in rep3** |

What turned out:

- **Stock is already almost reproducible.** `REPRODUCIBLE_BUILD` is on by default in
  `share/mk/bsd.opts.mk` and this setting reaches the kernel build (READ). MEASURED: the modules from
  base1 have `/usr/src/...` paths from `-ffile-prefix-map`, so the default "no" from
  `sys/conf/kern.opts.mk` does not work in this build. base2 shows what the option gives: without it
  every file contains obj and source paths, and the modules differ in Build ID (`--build-id=sha1`
  computed from the content with these paths). `build.sh` now passes it explicitly, so as not to depend
  on the default value.
- **The only stock difference between two builds is the date in the kernel version string.** base1 has
  `FreeBSD 15.1-STABLE #0 stable/15-03d26200a599-dirty: Mon Oct 19 03:19:38 CEST 2026`, and rep1 has the
  date from `SOURCE_DATE_EPOCH`: `Fri Oct 16 03:44:46 UTC 2026`, which is the commit time under the pin.
  `SOURCE_DATE_EPOCH` removes this difference. The "-dirty" marker stays, because the FreeBSD tree has
  patches applied; this is a constant state, not a difference between builds.
- **Repository path in modules outside the tree.** `orbis.ko` contained in `__FILE__` (KASSERT,
  panic) the full path of the checkout (`…/.worktrees/openprospero-m0-pin/kernel/sys/modules/orbis/
  ../../compat/sce/imgact_sce.c`), and the `.debug` files of all three modules too; `kmod.mk`
  maps `SYSDIR`, the kernel build directory and the module's `.OBJDIR`, but not `kernel/sys` of this
  repository (READ, `sys/conf/kmod.mk`).
  - Fix: one file `kernel/sys/modules/Makefile.inc`, which `bsd.init.mk` includes for every module
    from here (stock: the module's `../Makefile.inc`), with the same flag as `kmod.mk`:
    `-ffile-prefix-map=${.CURDIR:H:H}=/usr/src/openprospero/kernel/sys` under
    `MK_REPRODUCIBLE_BUILD`. `kmod.mk` already maps `.OBJDIR` and the kernel build directory, so I do
    not add them a second time.
  - The prefix `/usr/src/openprospero/kernel/sys` imitates `/usr/src/sys`, which `kmod.mk` gives the
    FreeBSD tree: the panic message still says which tree the file comes from, and the fixed path does
    not depend on the checkout.
  - After it, none of the three modules or their `.debug` files contains the checkout path, and a build
    from another path gives the same bytes (rep4).
  - `${.CURDIR:H:H}` is `kernel/sys` only for a module lying directly in `kernel/sys/modules`. The
    `module_check` in `tools/pins` verifies this, called by `build.sh` and `mkimage.sh`: each `LOCAL_MODULES`
    entry must be a name without `/`, a directory (not a symlink) with a file `kernel/sys/modules/<name>/Makefile`,
    otherwise a named error „module error: …” (MEASURED: on a copy of the tree, `sub/deep`, `..` and a
    nonexistent module give an error before `make`; a module directory as a symlink gives an error;
    `LOCAL_MODULES=a/b tools/build/mkimage.sh` with a prefix in a temporary directory exits with code 2
    before writing anything).
  - **Fix for round 2:** the guard in `Makefile.inc` (`${.CURDIR:H:tA} != ${.PARSEDIR:tA}`) was a
    tautology and is removed. `bsd.init.mk` includes `${.CURDIR}/../Makefile.inc`, so `.PARSEDIR` is always
    `${.CURDIR}/..`; a module two levels deeper does not include this file at all (it gets its own
    `../Makefile.inc` or none), so it gets neither the map nor an error. My round 2 test („MEASURED with
    `bmake`”) was faulty: the deeper test module included this file explicitly through
    `${.CURDIR}/../../Makefile.inc`, which the stock build never does.
  - A clean kernel build with another `MAKEOBJDIRPREFIX` (196 s, round 2) gave all 2592 files as rep3,
    including `orbis.ko` (MEASURED); removing the guard does not change the compile flags.
  - After moving the flag to `Makefile.inc` (review round 1): a kernel build with another
    `MAKEOBJDIRPREFIX` (`obj/m0-pin-b`, `kernel-toolchain` and `buildkernel` together 198 s) gives all
    2592 files as rep3 (MEASURED), so neither the obj path nor the move of the flag changes anything.
- Sums from rep2, under the pin, before the path mapping: `kernel`
  `20405a221f730f917f8502ba7da5df953ab2da9f593ada0a8b36dbc5b2952f48` (the mapping does not change it,
  rep3 and rep4 have the same sum). Modules outside the tree have different sums after the mapping,
  independent of the path.

**Image.** Four runs of `mkimage.sh` from the same obj, to `obj/image`, without a working VM; each
replaced the previous one and only the sums remained; 63 s each.

- Stage tree: the same 40 149 files (sha256 of each). Installworld, installkernel,
  distribution and the added image files give the same result.
- `openprospero.raw` (6 GiB): only two blocks of 64 KiB out of 98 306 differ, the first and the last,
  i.e. the primary and the backup GPT table.
  - Different bytes: the header CRC (LBA 1 + 16), the disk GUID (LBA 1 + 56), the CRC of the entry table
    (LBA 1 + 88) and the unique GUIDs of both partitions (LBA 2 + 16 and LBA 2 + 144). In the GUIDs the
    time part of the UUID (`time_low`) differs, as well as `clock_seq` and `node`.
  - The UFS file system (`makefs -T`) is byte for byte the same.
- Cause (READ, `usr.bin/mkimg/uuid.c`): on macOS `osdep_uuidgen` calls `uuid_generate_time`. The `-t`
  flag works only in the Linux/FreeBSD branch: there the time comes from `-t`, and the rest from
  `random()` without a seed.
  - On Linux and FreeBSD the GUIDs should therefore be constant: ASSUMED, not measured, because I did not
    build an image there.
  - There is no stock option on macOS. The `unit_testing` mode of `mkimg` is a test option, not for images.
  - The difference stays named: GPT GUIDs and their CRCs.
- `openprospero.qcow2` differs as a consequence of the difference in raw.

**What I did not compare:** two buildworld runs from a clean obj (two world trees are 22 GiB with
15–23 GiB of free space). The identical stage tree between runs shows only that installation from the same
obj is stable, not that buildworld itself is reproducible.

**State of `obj/image` after the measurements:** the image without `IMAGE_EXTRA` (from the last run of
`mkimage.sh`). `tests/orbis/run.py` builds its own image from scratch anyway.

## One command: `tools/check.sh`

- Steps: the pin check (FreeBSD; QEMU with the version on `PATH`), `build.sh all|kernel`,
  `mkimage.sh`, `tools/qemu/smoke.py`, `tests/orbis/run.py`; a summary on one screen, exit code 0 only
  when everything passed; after the first error the rest is skipped. Logs in
  `$MAKEOBJDIRPREFIX/check/<date>/`.
- `kernel` mode: only pins (without the QEMU version) and `build.sh kernel`; no image and no boot. It takes
  the lock in the same way as `all` (round 2 review): `build.sh` applies the patches to the FreeBSD tree and
  writes to the shared obj, so two runs at once would race.
- Exit code: 0 only when everything passed on the sources under the pin; 1 on a step error; 3 when the
  image is busy; 4 („UNPINNED”) when everything passed but with `OP_PIN_OVERRIDE=1` (a run with an override
  is never a clean PASS; MEASURED: `OP_PIN_OVERRIDE=1 check.sh kernel` gives 4); 129/130/143 on HUP/INT/TERM.
- Lock (both modes): a symbolic link `$MAKEOBJDIRPREFIX/image.lock` whose target is the owner's pid and the
  process start time (`LC_ALL=C ps -o lstart`, trimmed on both sides), so a reused pid is recognised as a
  dead lock. `LC_ALL=C` in both places: the default locale gives „pon. 19 paź …”, and C gives „Mon Oct 19 …”,
  so without it a live owner would look dead when the processes have different locales. Created atomically;
  when the owner releases it between a failed `ln` and a `readlink`, one retry. Refused when a live owner
  holds it, or when a QEMU process uses the image from `$MAKEOBJDIRPREFIX/image`. The script does not take
  over a dead lock: it names it and exits; a person removes it.
- Signals (round 2 review):
  - Without job control, `/bin/sh` (bash 3.2) runs background jobs with SIGINT ignored, so INT to a step did
    nothing, and `wait` waited until the end of the build with the lock held. Now `set -m`: each step has its
    own process group and the default SIGINT (MEASURED: a step in a group other than `check.sh`;
    `signal.getsignal(SIGINT)` in a step is `default_int_handler`, not 1).
  - INT/TERM/HUP: TERM to the step's group (`kill -TERM -- -$pgid`), KILL after 5 s, then exit with code
    130/143/129; the lock is released only by the EXIT trap. The traps are set before `ln`.
  - A signal between the step's fork and `child=$!` is held until the pid is known, and then handled.
  - Found in a test (MEASURED): a signal right after a successful `ln`, and before the flag „lock taken”
    was set, left the lock behind. The flag is removed: `unlock` releases the lock when its target is the pid
    and start time of this process.
  - Round 3 (final review): a second INT during the 5 s grace period left the run unfinished (a step ignoring
    TERM kept running and the lock stayed; MEASURED by the reviewer). Now `stop()` at the start ignores further
    INT/TERM/HUP, sends TERM to the step's group, KILL after 5 s from a watchdog in its own group, waits for the
    step (`wait` also collects the leader zombie, through which `kill -0` on the group was true and every stop
    took the full 5 s), and exits with the code of the first signal.
  - Steps read `/dev/null`: with job control, a background step that reads the terminal would stop on
    SIGTTIN.
  - There are no job-control notifications in the summary (MEASURED on a stub), so nothing silences them.
  - **Limit:** SIGKILL of `check.sh` (or a crash) runs no cleanup: the step's group keeps running, and the lock
    looks dead (dead pid). The pgid of the last step is in `$MAKEOBJDIRPREFIX/image.lock.step`. The number can
    outlive the group and be reused, so the message about a dead lock gives the `kill` line only when the group
    exists, together with its processes (pid, start time, command from `ps`), so that a person can check it; when
    the group does not exist, it says that removing the two files is enough. The person kills the group and
    removes the files. SIGKILL during the 5 s grace period also leaves a running KILL watchdog: harmless, it sends
    a signal only to the group that is ending. The same is stated in `check.sh --help`.
  - A step that ends with code 0 but leaves processes in its group is FAIL („left processes in group N”, the
    process list in the step log); the group is then ended (TERM, KILL after 5 s). Real steps leave nothing
    (MEASURED: a full PASS run, no step reported left processes, and no `qemu-system` runs after it).
- **Limit:** the lock and the QEMU process test protect `check.sh` runs only against each other. `run.sh`,
  `smoke.py` and `run.py` run separately do not take the lock, and the QEMU test sees only a VM that is already
  running. The same is stated in `check.sh --help`.
- Checked (MEASURED, with its own obj prefix in a temporary directory):
  - live owner (pid and matching start time): exit code 3, „in use by check pid …”;
  - the same live pid with another start time (reused pid): „stale lock”, code 3;
  - dead pid: „stale lock”, code 3, the lock stays;
  - a process with `qemu-system` and the image path in its arguments: code 3;
  - TERM to `check.sh` during the `build` step (25 s after the start, `make.py` running): code 143, lock released,
    no build process with this prefix was left (round 1);
  - with a step that catches nothing (a script with `sleep`), on a copy of `check.sh` with stubs for the pins
    (round 2): INT, TERM and HUP to `check.sh` give 130, 143 and 129; INT to the whole group of `check.sh`
    (as Ctrl-C from the terminal, `kill -INT -<pgid>`) gives 130; each time the lock released and no step
    process left;
  - race: 80 runs with TERM at a random moment 0–90 ms after the start (before the lock, between `ln` and the
    step, in the fork): 80 times code 143, no lock and no step process (before the flag was removed: at 10 ms
    the lock stayed); after round 3 repeated: 80 of 80, also without the file `image.lock.step`;
  - round 3, with a normal step: INT, TERM, HUP and INT to the group end in 0.0 s (earlier the full 5 s), codes
    130/143/129/130;
  - round 3, with a step ignoring TERM: INT; INT and INT; INT, INT and INT; INT and TERM; INT twice to the group
    (further signals every 1 s): each case ends after 5.0 s (KILL after the grace period) with code 130, lock
    released, no step process, no `check.sh` process, no file `image.lock.step`;
  - round 4: a step that leaves `sleep 61` in the background and ends with code 0: „FAIL (left processes in
    group N)”, in the log `sleep 61` with start time, `sleep 61` ended, lock and `.step` file removed; the signal
    tests and the 80 race runs repeated with the same result; after SIGKILL the message with a live group names
    its processes (`/bin/sh …/build.sh kernel`, `sleep 287`) and the `kill` line, and after killing it says
    „process group N is gone; remove only …”;
  - round 3, SIGKILL of `check.sh` during a step: the lock stays with the dead pid, the step runs,
    `image.lock.step` has its pgid; the next `check.sh` says „stale lock …” and „its last step ran
    in process group <pgid> … kill -TERM -- -<pgid>, then remove …”; `kill -TERM -- -<pgid>`
    ends the step;
  - after a normal end (an error in the pins step, the rest „SKIP”): lock released.
- Full run (MEASURED, shared `obj`, incremental): `pins` 1 s, `build all` 60 s,
  `mkimage` 77 s, `smoke` 19 s, `orbis` 146 s (56 checks PASS); total 303 s, exit code 0. After the
  changes of review round 1: `pins` 0 s, `build all` 58 s, `mkimage` 67 s, `smoke` 19 s, `orbis`
  138 s (56 PASS); total 282 s, exit code 0. After the changes of review round 2: `pins` 0 s, `build all`
  56 s, `mkimage` 62 s, `smoke` 18 s, `orbis` 135 s (56 PASS); total 271 s, PASS. After round
  3: `pins` 1 s, `build all` 55 s, `mkimage` 64 s, `smoke` 18 s, `orbis` 135 s (56 PASS); total
  273 s, PASS; then `check.sh kernel` on the shared obj (the real module list accepted): 9 s,
  PASS. After round 4: `pins` 1 s, `build all` 55 s, `mkimage` 62 s, `smoke` 19 s, `orbis` 134 s
  (56 PASS); total 271 s, PASS, no processes left.
