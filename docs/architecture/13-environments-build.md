# 13 — Environments, build and repository

## Goal

One kernel build and one VM image for the Mac (TCG), and the same kernel booted bare-metal on the AMD BC-250 board for integration tests and CI (owner decision 2026-10-21); since 2026-10-26 the Legion (Ryzen, Proxmox/KVM) is back as a bridge test host until the BC-250 is ready (ADR-003 amendment). Bare metal uses the same kernel with a different set of drivers, without a separate branch.

## Decisions

- **Build:** `tools/build/build.sh`, that is the upstream `tools/build/make.py` with `KERNCONF=OPENPROSPERO` and `KERNCONFDIR` pointing to `kernel/conf` in this repository. It works on macOS and Linux, with the LLVM toolchain of the same version as the base compiler (`stable/15`: LLVM 21). No own build system. On hosts other than FreeBSD, buildworld needs `-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP` (makefs, mkimg). macOS needs one host patch (`tools/build/patches/macos-libsysdecode-mktables.patch`), kept until it is accepted upstream. A full build on the Mac M5 Pro: about 20 minutes (S08).
- **Pinned sources and reproducibility (op-bmr.40, `docs/research/m0-pin-sources.md`).** `tools/pins` pins the commit of FreeBSD `stable/15`, the version and commit of QEMU, and the named lists of patches. `build.sh`, `mkimage.sh` and `build-qemu-macos.sh` refuse a different commit, a tree with changes other than the patches (a comparison of contents, including untracked and ignored files) and a module outside `kernel/sys/modules/<name>`; `OP_PIN_OVERRIDE=1` gives a warning, and `check.sh` then reports UNPINNED. The build runs with `WITH_REPRODUCIBLE_BUILD` and `SOURCE_DATE_EPOCH` from the commit time of the pin; our modules map the path `kernel/sys` with the same flag as `kmod.mk`. Result (MEASURED): two clean kernel builds give 2 592 identical files, also from a different checkout path and a different `MAKEOBJDIRPREFIX`. The image differs only in GPT GUIDs, because `mkimg` on macOS ignores `-t` for UUIDs; the file system is identical. Buildworld was not compared twice (disk space).
- **The VM image loads `orbis.ko` at boot** (`orbis_load="YES"` in `loader.conf`, op-s98.13), so after `tools/qemu/run.sh` the Sony binaries from `/root/orbis` run without `kldload`. The DTrace modules (`systrace_orbis`, `sdt`) remain manual (`kldload systrace_orbis sdt`), as by default in FreeBSD.
- **One command:** `tools/check.sh [all|kernel|orbis --only …]` does the pin check, the contracts check, build, image, `smoke.py` and `tests/orbis/run.py`, a summary on one screen and exit code 0 only on full success. The tests and the command list are packed before the only image build; smoke and Orbis boot the same image. Before a merge, the check follows chapter 12 (the full gate for any change to code, tests, tools or the build); `check.sh orbis --only …` gives only a `PARTIAL` result for work on a change (chapter 12). Stage times: `timings.tsv`; profile of steps and checks: `profile.json`; measurements in `docs/research/gate-speed.md`. Test results from the guest go through the second serial port (COM2), to which only the `script(1)` session with the tests writes; the console serves for typing commands and detecting panics. Each step has frames with a random session marker, and the kernel messages are cut by the tests from `dmesg -a` between their own markers (op-57b, `docs/research/console-results.md`). The lock `$MAKEOBJDIRPREFIX/image.lock` protects `check.sh` from a second `check.sh` (separately run `run.sh`, `smoke.py`, `run.py` only checks the QEMU process test); a step that leaves processes behind is an error. Limitation: `SIGKILL` of `check.sh` itself leaves the lock as stale, and the message names the process group to check.
- **Image:** QCOW2 from a clean build without root privileges (`installworld -DNO_ROOT`, makefs, mkimg; as `release/tools/vmimage.subr`), created in CI with the smoke test `tools/qemu/smoke.py` after every build. Boot to the shell in TCG on the Mac: about 15 s.
- **CPU:** a pinned Zen 2 model and a pinned machine version, matched to the BC-250's Zen 2 CPU as closely as TCG allows: `-cpu EPYC-Rome-v1` with explicitly disabled features that TCG does not support, and `-machine pc-q35-<version>`. The alias `EPYC-Rome` alone does not guarantee the same CPUID: it resolves depending on the QEMU version and machine type, and TCG silently removes 11 features (`fxsr-opt`, `misalignsse`, `osvw`, `topoext`, `perfctr-core`, `clzero`, `ibpb`, `amd-stibp`, `nrip-save`, `xsavec`, `xsaves`; S08, QEMU 11.1.2). The list of disabled features is the metric of the "CPU instruction gap". The exact string is fixed after the BC-250's CPUID is recorded (S08b (`op-5ry.23`), `op-bmr.4`). Disabling `misalignsse` in CPUID does not disable the MM mode on real hardware (BC-250 bare metal or KVM), because the processor still honours it; TCG never honours it. `xsavec`, `xsaves` and `clzero` do not occur in the modules of PS4 11.00 or PS5 7.00, and the kernel saves the context through `xsaveopt`, so their absence in TCG has no effect (S19).
- **QEMU:** stock on Linux; on macOS our own build (`--target-list=x86_64-softmmu
  --enable-vhost-user --disable-vhost-net --enable-slirp`) with the patch from `tools/qemu/patches/`, needed for the GPU transport: every S24 run with `--opgpu-no-draw` (the T2/T5 boot with the `opgpu` runtime) uses this build. Boot and ABI tests work on QEMU from Homebrew. Build recipe: `tools/qemu/build-qemu-macos.sh` (pinned version, patch from `tools/qemu/patches/`), and `run.sh` selects this build with `QEMU_VHOST=1`. A fix for upstream is ready in `tools/qemu/patches/upstream/`.
- **Machine roles:**

  | Machine | Role |
  |---|---|
  | MacBook Pro M5 Pro, QEMU TCG | Kernel development, ABI and loader tests (M0–M2), GPU runtime with a window (M5) |
  | Legion (Ryzen, Proxmox/KVM; also hosts the owner's private Forgejo and its runner) | Bridge test host for gate and S24 under KVM (2026-10-26), until the BC-250 runs CI |
  | AMD BC-250 board (Zen 2 + RDNA 2), bare metal | CI, M3+ integration on real hardware; GPU role to be decided (S08b `op-5ry.23`) |
  | PS4 11.00 | Orbis reference |
  | PS5 7.00 | Prospero reference |
  | AMD PC (M8) | Bare metal; AMD CPU and GPU supported by drm-kmod |

- **One repository** with the directory `kernel/` (FreeBSD fork as a submodule or a separate repo, once the size starts to get in the way).
- **Bare metal:** UEFI boot, the same kernel; GPU runtime with a local transport (chapter 09). SSE4a instructions (`extrq`, `insertq`, `movntss`, `movntsd`) are on AMD; on Intel they would require emulation in the `#UD` handler, outside the scope of the reference configuration.

## Repository layout

```
openprospero/
├── kernel/                 our kernel code over pinned FreeBSD stable/15 (tools/pins): sys/compat/{sce,orbis},
│                           sys/dev/virtio/opgpu, sys/modules, conf
├── runtime/policies/       authinfo policy compiled into the kernel (tools/contracts)
├── graphics/               runtime/ (opgpu), pm4, drawstate, gcn, gcn-spirv, surface, tiling, protocol/,
│                           transport/vhost (later transport/local, agc/ for M7)
├── config/                 devfs rules, Sony tree mtree
├── contracts/              contract status, orbdata.lock
├── tests/                  host runner, Orbis test programs, console experiments, oracles
├── tools/                  build, qemu, contracts, diagnostics
└── docs/                   architecture/, adr/
```

Not built yet: `runtime/supervisor/` (opsupervisor, ADR-010 amendment) and `services/` (open services,
M6). The upstream is the owner's private Forgejo (`origin`); beads sync over `refs/dolt/data` on the
same remote (CLAUDE.md, Git).

## Developer setup

Editors that use clangd (Zed, VS Code, Emacs, Vim) need `compile_commands.json` at the checkout root; without it clangd knows no kernel types, not even `uint64_t`. After a build (`tools/check.sh` or `tools/build/build.sh kernel`) run:

```
python3 tools/dev/compile_commands.py
```

The script adds no build step and no build system (ADR-010): it only reads what the existing builds use. The kernel modules get the newest compile line of each source from `$MAKEOBJDIRPREFIX/check/*/build.log` (or `--log`), rewritten to this checkout and its module obj dir (`machine/`, `opt_*.h`, `vnode_if.h`); a checkout that was never built borrows another worktree's obj dir. The guest images, the S04 dynlib test and the experiments get the flags of `tests/orbis/build.py` (imported, not copied); `tests/experiments/host` gets the flags of a configured exp-host CMake directory; the host harness fragments of `tests/orbis/host` get the shim and kernel source prefix of their `test_*.py`, written to `.cache/clangd/op-host/`. Paths follow the script's own checkout, so it works in every worktree (`--root` indexes another checkout). It prints what it skipped (missing ps4-abi, Mesa, staged world or build log); run it again after adding a source file or a fresh build. `compile_commands.json` and `.cache/clangd` are ignored by git. The repository's `.clangd` removes `-Werror` in the editor only (clangd skips function bodies of headers in its preamble, so static helpers look unused) and turns off the include-cleaner hints that do not fit FreeBSD headers. Rust under `graphics/` is for rust-analyzer.

## What we do not do

- We do not build the kernel in a TCG VM; the build runs natively on the host (macOS or Linux).
- We do not keep a separate kernel for the Mac VM and the BC-250.

## Unknowns

- Boot on the BC-250 bare metal, its console and result channel, pinning of the QEMU CPU model to its CPUID: S08b (`op-5ry.23`), `op-bmr.4`. Build from macOS and boot in TCG: S08 (`op-5ry.12`), closed.
- vhost-user on macOS: S09 (`op-5ry.13`), closed; it works with our own QEMU build and one patch (chapter 09, ADR-011).

## Amendment 2026-11-02 (op-gjz.6): dev loop and the Legion KVM runner

A title or kernel change no longer needs a full S24 boot per test. `tests/orbis/syscore_explore.py dev up` boots the
S24 VM once, logs in by following ShellUI's own markers (recovery dialog, LoginMgr event watch, user selection,
account confirmation) and keeps the VM running; `dev deploy` exports a title tree read-only through QEMU 9p and
FreeBSD p9fs and relaunches it through the original LNC; `dev reload-kernel` replaces `orbis.ko` with a clean (or,
after 30 s, forced and diagnosed) shutdown and a fresh boot; `dev logs` and `dev down` complete the set. Stopping a
running title uses the original ForceKillApp; until Orbis syscall 652 exists (op-q8o.7) the dev tool falls back to a
labelled prison0 SIGKILL of exactly that title's process. This is test tooling only and never personality behaviour
(`docs/research/t4-dev-stop.md`).

The runner also works on Linux hosts with KVM (xorriso for the guest ISO, Proxmox's stock QEMU with
`vhost-user-test-device-pci`, no macOS patch). The owner's Legion hosts it in a dedicated LXC with a hard memory cap,
low CPU priority and exactly one VM at a time with an 8 GiB guest; images, modules and the decrypted firmware are
copied from the Mac, where everything is still built. Measured 2026-11-02 on Legion (opgpu no-draw): `dev up` 94 s to a
logged-in home screen, `dev deploy` 8 to 18 s, `dev reload-kernel` 140 s; the same S24 title run takes about 15 minutes
under TCG on the Mac. The Mac remains the target for drawing runs (MoltenVK).

## Sources

- OpenProspero technical plan v3, section "Environments and hardware".
