# 13 — Environments, build and repository

## Goal

The Mac has an amd64 TCG image for the daily gate and an arm64 HVF image for drawing and
performance work (ADR-018). M7a-1 boots native FreeBSD on arm64 and preloads `orbis.ko`; Sony
exec waits for XI (M4). The amd64 kernel also boots bare-metal on the AMD BC-250 for integration
and CI. Since 2026-10-26 the Legion (Ryzen, Proxmox/KVM) is the bridge test host until the
BC-250 is ready (ADR-003 amendment). Both architectures use one pinned source tree.

## Decisions

- **Build:** `tools/build/build.sh [--arch amd64|arm64]` wraps upstream `tools/build/make.py`.
  amd64 is the default (`KERNCONF=OPENPROSPERO`). arm64 selects `TARGET=arm64 TARGET_ARCH=aarch64`
  and `KERNCONF=OPENPROSPERO_ARM64`. `KERNCONFDIR` points to this repository's `kernel/conf`.
  The arm64 configuration includes `OPENPROSPERO` and adds `COMPAT_FREEBSD10`; amd64's
  configuration is unchanged. Both build `orbis`, `systrace_orbis` and `opgpu` through
  `LOCAL_MODULES`. It works on macOS and Linux with LLVM 21, matching `stable/15`.
  On hosts other than FreeBSD, buildworld needs `-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP` (makefs,
  mkimg). macOS needs `tools/build/patches/macos-libsysdecode-mktables.patch` until upstream
  accepts it. The object trees are `$MAKEOBJDIRPREFIX$FREEBSD_SRC/amd64.amd64` and
  `$MAKEOBJDIRPREFIX$FREEBSD_SRC/arm64.aarch64`; their kernel directories are
  `sys/OPENPROSPERO` and `sys/OPENPROSPERO_ARM64`. Images default to `$MAKEOBJDIRPREFIX/image`
  and `$MAKEOBJDIRPREFIX/image-arm64`. A full amd64 build on the Mac M5 Pro takes about 20 min
  (S08). MEASURED M7a-1 incremental arm64 build: world 52 s, kernel 10 s; image 75 s.
  These are incremental timings, not clean-build estimates (audit result, section 8).
- **Pinned sources and reproducibility (op-bmr.40, `docs/research/m0-pin-sources.md`).** `tools/pins` pins the commit of FreeBSD `stable/15`, the version and commit of QEMU, and the named lists of patches. `build.sh`, `mkimage.sh` and `build-qemu-macos.sh` refuse a different commit, a tree with changes other than the patches (a comparison of contents, including untracked and ignored files) and a module outside `kernel/sys/modules/<name>`; `OP_PIN_OVERRIDE=1` gives a warning, and `check.sh` then reports UNPINNED. The build runs with `WITH_REPRODUCIBLE_BUILD` and `SOURCE_DATE_EPOCH` from the commit time of the pin; our modules map the path `kernel/sys` with the same flag as `kmod.mk`. Result (MEASURED): two clean kernel builds give 2 592 identical files, also from a different checkout path and a different `MAKEOBJDIRPREFIX`. The image differs only in GPT GUIDs, because `mkimg` on macOS ignores `-t` for UUIDs; the file system is identical. Buildworld was not compared twice (disk space).
- **Both VM images preload `orbis.ko`** (`orbis_load="YES"` in `loader.conf`, op-s98.13,
  M7a-1), together with dependencies `sem.ko` and `mqueuefs.ko`. Late `kldload orbis` is refused
  on both architectures to keep the Sony activator ahead of native ELF. On amd64, Sony binaries
  from `/root/orbis` run after boot. arm64 refuses Sony exec with `ENOEXEC` until XI (M4).
  DTrace modules (`systrace_orbis`, `sdt`) stay manual (`kldload systrace_orbis sdt`).
- **One command:** `tools/check.sh [all|kernel|orbis --only …]` does the pin check, the contracts check, build, image, `smoke.py` and `tests/orbis/run.py`, a summary on one screen and exit code 0 only on full success. The tests and the command list are packed before the only image build; smoke and Orbis boot the same image. Before a merge, the check follows chapter 12 (the full gate for any change to code, tests, tools or the build); `check.sh orbis --only …` gives only a `PARTIAL` result for work on a change (chapter 12). Stage times: `timings.tsv`; profile of steps and checks: `profile.json`; measurements in `docs/research/gate-speed.md`. Test results from the guest go through the second serial port (COM2), to which only the `script(1)` session with the tests writes; the console serves for typing commands and detecting panics. Each step has frames with a random session marker, and the kernel messages are cut by the tests from `dmesg -a` between their own markers (op-57b, `docs/research/console-results.md`). The lock `$MAKEOBJDIRPREFIX/image.lock` protects `check.sh` from a second `check.sh` (separately run `run.sh`, `smoke.py`, `run.py` only checks the QEMU process test); a step that leaves processes behind is an error. Limitation: `SIGKILL` of `check.sh` itself leaves the lock as stale, and the message names the process group to check.
- **Image:** QCOW2 from a build without root privileges (`installworld -DNO_ROOT`, makefs,
  mkimg; pattern `release/tools/vmimage.subr`). The amd64 gate runs `tools/qemu/smoke.py`;
  boot to its shell in TCG on the Mac takes about 15 s. `tools/build/mkimage.sh --arch arm64`
  creates `image-arm64`, with a GPT `efi/efiboot0` partition containing a 64 MiB FAT32 ESP.
  `EFI/BOOT/BOOTAA64.EFI` is the staged `boot/loader.efi`. `TZ=UTC makefs -T` uses
  `SOURCE_DATE_EPOCH`, with `volume_id=1`, to fix FAT timestamps and the serial. This is a
  reproducibility measure, not a measured arm64 image identity result. The arm64 image is
  native FreeBSD only; retail firmware staging is refused.
- **arm64 HVF boot:** `tools/qemu/run.sh --arch arm64` uses `qemu-system-aarch64`, `virt`,
  `-accel hvf`, `-cpu host`, 4 GiB RAM and 8 vCPUs by default. UEFI uses a read-only code pflash
  and a fresh copy of the vars template beside the image on every start. `EFI_CODE` and
  `EFI_VARS` override the templates beside the QEMU prefix. One PL011 console uses stdio.
  `RESULTS` and `RESULTS_CONTROL` are refused until the second PL011 is measured for M7a's
  arm64 gate stage. MEASURED M7a-1: the manual checks and clean shutdown finished at 5 s
  kernel uptime; firmware-to-shell latency was not separately timed. arm64 build
  reproducibility is not claimed: the dirty tree's version string retains user/host metadata.
- **CPU:** a pinned Zen 2 model and a pinned machine version, matched to the BC-250's Zen 2 CPU as closely as TCG allows: `-cpu EPYC-Rome-v1` with explicitly disabled features that TCG does not support, and `-machine pc-q35-<version>`. The alias `EPYC-Rome` alone does not guarantee the same CPUID: it resolves depending on the QEMU version and machine type, and TCG silently removes 11 features (`fxsr-opt`, `misalignsse`, `osvw`, `topoext`, `perfctr-core`, `clzero`, `ibpb`, `amd-stibp`, `nrip-save`, `xsavec`, `xsaves`; S08, QEMU 11.1.2). The list of disabled features is the metric of the "CPU instruction gap". The exact string is fixed after the BC-250's CPUID is recorded (S08b (`op-5ry.23`), `op-bmr.4`). Disabling `misalignsse` in CPUID does not disable the MM mode on real hardware (BC-250 bare metal or KVM), because the processor still honours it; TCG never honours it. `xsavec`, `xsaves` and `clzero` do not occur in the modules of PS4 11.00 or PS5 7.00, and the kernel saves the context through `xsaveopt`, so their absence in TCG has no effect (S19).
  **Decision O6 (owner, 2026-11-06):** `tools/qemu/amd64-cpu.txt` holds the default for every amd64 VM: `-cpu EPYC-Rome-v1,-fxsr-opt,-misalignsse,-osvw,-topoext,-perfctr-core,-clzero,-ibpb,-amd-stibp,-nrip-save,-xsavec,-xsaves` with `-machine pc-q35-11.1`, checked against QEMU 11.1.2. TCG and KVM request the same feature set; `CPU=` replaces the whole string. S24 appends its measured retail family/model/stepping. The BC-250 CPUID match stays with S08b (`op-5ry.23`) and `op-bmr.4`.
  **Reference CPU in the gate (2026-11-16, `op-xe1.26.7.18`):** the translated-userspace runtime embeds one reference CPUID and stops at startup (exit 70) when the VM's CPUID differs from it (`runtime/orbis-xlate/profiles/README.md`). `tests/orbis/run.py` therefore sets `CPU` and `SMP` for every orbis VM from the `cpu=` and `topology=` fields of `runtime/orbis-xlate/profiles/reference.meta`. An explicit `CPU=` or `SMP=` still wins. The gate needs no hand-set CPU string.
- **QEMU:** stock on Linux; on macOS our own build (`--target-list=x86_64-softmmu
  --enable-vhost-user --disable-vhost-net --enable-slirp`) with the patch from `tools/qemu/patches/`, needed for the GPU transport: every S24 run with `--opgpu-no-draw` (the T2/T5 boot with the `opgpu` runtime) uses this build. Boot and ABI tests work on QEMU from Homebrew. Build recipe: `tools/qemu/build-qemu-macos.sh` (pinned version, patch from `tools/qemu/patches/`), and `run.sh` selects this build with `QEMU_VHOST=1`. A fix for upstream is ready in `tools/qemu/patches/upstream/`.
  `QEMU_TARGET=aarch64 tools/qemu/build-qemu-macos.sh` uses `aarch64-softmmu` with
  `--disable-pvg` on macOS. One builder handles both targets; the arm64 prefix defaults to
  `qemu-aarch64`. Its HVF availability check lists compiled support; the manual boot proves
  HVF runs on the host. The optional EnTSO patch and probe stay outside M7a-1.
- **Machine roles:**

  | Machine | Role |
  |---|---|
  | MacBook Pro M5 Pro, QEMU TCG / HVF | amd64 TCG: daily gate and native ABI reference. arm64 HVF: drawing and performance target; M7a-1 native boot only until XI (M4) |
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
- One source tree serves amd64 TCG/KVM and BC-250 bare metal, and the arm64 HVF VM.
  The two kernel configurations and images are the ADR-018 exception.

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

## Amendment 2026-12-04 (op-49p.12): board build host and cold-build guard

The BC-250 board is now the Linux build host for remote gate and dev runs; the
Mac only orchestrates. One fixed managed repository checkout receives committed
HEAD by Git bundle and checks it out detached at the verified SHA. Dirty trees
are refused unless `--allow-dirty` explicitly selects committed HEAD alone.
One fixed pinned FreeBSD checkout and persistent object root preserve incremental
builds: FreeBSD's object path contains the physical source path. External
checkouts, toolchains and private inputs are provisioned on the board. The
persistent board environment is seeded once from `tools/board-env.sh` and is
preserved on subsequent runs.

The [ADR-011 amendment of 2026-12-04](../adr/ADR-011-hooks-and-patches.md#amendments)
authorizes the two Linux host build fixes (mtree's missing stat include and the
GNU-date fallback) and per-host QEMU pins. macOS retains its patched source
build at `QEMU_TAG`; Linux verifies its distribution binary against
`QEMU_KVM_TAG` (11.1.4), without a QEMU source/patch requirement. The board uses
KVM without a TCG fallback. These host differences do not introduce a second
guest CPU profile.

`tools/build/world-state.py` reports `reuse`, `incremental`, or `cold` before
world builds; the native gate preflights before contracts and payload preparation.
It predicts FreeBSD's own clean decision from the pinned `depend-cleanup.sh`
epoch and saved `.src_opts`, using evaluated source options and FreeBSD's ignore
filter without executing cleanup. It also respects the build's clean and
dependency-cleanup controls. A predicted cold build is refused with
`OP_COLD_WORLD`, the reason (and option diff where applicable), object/source
paths and an approximately 75-minute uncached board budget. Permission is per
invocation: `OP_ALLOW_COLD=1` or `--allow-cold`, including on the remote gate;
it should not be persisted in the board environment.

A minimal `.op-world.json` completion stamp records verified FreeBSD HEAD,
ordered patch content hashes and the full evaluated option list. Matching inputs
and required artifacts permit skipping buildworld; `all` still runs FreeBSD's
incremental buildkernel, including local modules. A missing, stale or unreadable
stamp alone selects incremental buildworld, not a cold build. Failure removes
reuse eligibility; success publishes a stamp only when artifacts exist and
inputs remain unchanged. Pin overrides run buildworld without publishing a reuse
stamp. A build lock refuses concurrent use. Optional `OP_CCACHE=1` uses FreeBSD's
native compiler-cache integration with a persistent cache outside the object
root; it neither grants cold-build permission nor guarantees cache hits.
See [tools/README.md](../../tools/README.md) for setup, preflight and recovery.

## Amendment 2026-12-04 (op-49p.11): shared TCG/KVM CPU profile

The O6 CPU decision above is amended by the shared
`tools/qemu/amd64-cpu.txt` profile. Alongside the existing removals, it adds
`-rdseed,-monitor,-x2apic,-vme,-svm,kvm=off,tcg-cpuid=off,guest-phys-bits=0,level=0xe`.
Mac TCG and BC-250 KVM use `pc-q35-11.1` and the reference topology (eight cores,
one thread per core, one package); S24 adds its family/model/stepping identity.
Disabling accelerator-private CPUID leaves, fixing guest physical-width reporting
and using a zero terminal basic leaf align otherwise different TCG/KVM replies.
Disabling KVM identification also removes guest kvmclock use, so clock validation
remains necessary.

Translator admission reports every refused CPUID/XCR0 mismatch before exit 70.
For inactive XSAVE components (D/n, n >= 2, absent from both reference user and
supervisor supported masks), only the reference tuple or all zeros is admitted;
translated CPUID receives that admitted host reply, including after exec.
D/0, D/1 and active components remain strict. Arm64 keeps the modeled reference.
The embedded reference and overlay/hash guards remain intact. Board collector
evidence measures inactive zero rows, while the derived effective profile remains
labelled ASSUMED pending validation V; this is not a full guest validation claim.
Provenance and admission details: [profiles/README.md](../../runtime/orbis-xlate/profiles/README.md).

Hiding RDSEED does not yet enforce native #UD in translated execution: the pinned
x86jit engine reports sample failure for that unadvertised instruction. The engine
change remains review debt (`op-49p.15`). The KVM FP and IPMI failures are recorded
in [chapter 12](12-tests.md); CPU admission alone does not establish a full gate pass.

## Amendment 2026-12-05 (op-1y2.25): Linux write-tracker build

The Linux distribution-QEMU default in the op-49p.12 amendment remains valid in
the repository: stock QEMU with tracking off keeps working, and unsupported or
missing transport returns unknown. To use the write tracker, build the carried
`QEMU_KVM_TAG` patch with `tools/qemu/build-qemu-kvm.sh` into a fresh isolated
output root and point `QEMU` at its installed x86_64 binary, with `ACCEL=kvm`.
Never replace /usr/bin and never add a TCG fallback. Each VM gets a fresh private
`OPGPU_TRACK_FILE`, given to both QEMU and the backend.
`OPGPU_WRITE_TRACKING=check` selects the byte oracle; `on` uses the qualified
generations. Owner decision 2026-12-05: the BC-250 environment
(`~/op-gate/env.sh`) runs the patched build with tracking `on` for dev runs and
play; record build-identity.txt and the backend binary hash with measurements.
The board remains the build and execution host; the Mac orchestrates.

## Sources

- OpenProspero technical plan v3, section "Environments and hardware".

## Amendment 2026-12-07 (op-1y2.49): TSC timecounter on the KVM host

Under KVM every HPET read exits to QEMU user space; host traces counted 55,000-77,000 exits/s,
which kept the guest's two system vCPUs busy. The shared CPU profile above stays unchanged
(`kvm=off`, no invariant-TSC or x2APIC change), because it is tied to the translator reference.
Instead the amd64 KVM dev and gate launchers mark the machine with
`-smbios type=1,product=OpenProspero-KVM-TSC`. The image's `boot/loader.conf` sets
`product_vars="smbios.system.product"`, so FreeBSD's loader reads
`boot/loader.conf.d/OpenProspero-KVM-TSC/clock.conf`, which sets `kern.timecounter.invariant_tsc=1`
and `kern.timecounter.smp_tsc=1`. The rc script `op_clock` (`tools/build/guest-clock.sh`, after
sysctl, before the jails) then selects the registered `TSC`/`TSC-low` counter only if FreeBSD's own
SMP synchronisation test admitted it with non-negative quality, and prints
`op-clock: product=... timecounter=...` on every boot. Unmarked launches (Mac TCG, where vCPU TSCs are
not synchronised) keep HPET. Gate batch16b: the KVM orbis VM booted with `timecounter=TSC-low`.
