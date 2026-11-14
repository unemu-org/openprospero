# Architecture decisions (ADR)

The ADRs were originally settled in the document [“OpenProspero — technical plan v3”](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6); from now on these files are the record of decisions, and a change requires a new ADR or a section with an amendment and a date.

| ADR | Title | Status | Decision | File |
|---|---|---|---|---|
| 000 | Origin of Sony binaries | accepted 2026-10-18 | Sony modules only from dumps of our own consoles (PS4 11.00, PS5 7.00); never in the repository | [ADR-000](ADR-000-sony-binary-provenance.md) |
| 001 | FreeBSD 15 (stable/15) as base | accepted 2026-10-18 | The kernel tracks stable/15 and is rebased onto subsequent 15.x releases | [ADR-001](ADR-001-freebsd-15-base.md) |
| 002 | Personality as a separate `sysentvec` | accepted 2026-10-18 | Orbis and Prospero have their own syscall tables; native FreeBSD ABI untouched | [ADR-002](ADR-002-personality-sysentvec.md) |
| 003 | QEMU as development platform, bare metal as a constraint | proposed; clarification accepted 2026-10-17 | No component depends on QEMU; on macOS our own QEMU build with one patch | [ADR-003](ADR-003-qemu-bare-metal.md) |
| 004 | Dynlib contract | accepted (confirmed in S04) | Dynlib runs in the kernel, as at Sony | [ADR-004](ADR-004-dynlib-contract.md) |
| 005 | Sony components from outside, own code with a register | accepted 2026-10-18 | No Sony libraries in the repository; every contract has a source of knowledge | [ADR-005](ADR-005-sony-component-register.md) |
| 006 | Personality order | accepted (variant A) | Orbis in M1–M3, Prospero from M4 | [ADR-006](ADR-006-personality-order.md) |
| 007 | Licenses | accepted | BSD for the kernel and own components | [ADR-007](ADR-007-bsd-licenses.md) |
| 008 | unemups4, oracles and sigprobe | accepted 2026-10-17 | GPU runtime from unemups4 code, ported into `graphics/` under BSD with review of each piece | [ADR-008](ADR-008-unemups4-oracles-sigprobe.md) |
| 009 | Sources of definitions and contract status | accepted 2026-10-18 | Status `implemented` lives in OpenProspero; facts in OrbAtlas | [ADR-009](ADR-009-contract-sources-status.md) |
| 010 | Minimum of moving parts | accepted | Every moving part requires a justification; own processes are only `opsupervisor` and `opgpu` (2026-10-26: `opsupervisor` not built; the original mini-syscore starts the Sony stack, ADR-015) | [ADR-010](ADR-010-minimum-moving-parts.md) |
| 011 | Hooks and patches outside our code | accepted | Changes to FreeBSD outside `sys/compat` only as named hooks from the register | [ADR-011](ADR-011-hooks-and-patches.md) |
| 012 | How Sony firmware enters a system | accepted | One zip/tar.gz archive with the console tree, checked against a hash manifest; below 11.00 refused, above 11.00 accepted with warnings and binary-free reports; firmware on its own read-only disk | [ADR-012](ADR-012-sony-firmware-intake.md) |
| 013 | Sony process state across fork and exec | accepted 2026-10-21 | Address-space state is a shared or copied object that follows the `vmspace`; identity is copied; handle tables start empty; `rfork(RFMEM)` spawn supported | [ADR-013](ADR-013-sony-state-across-fork.md) |
| 014 | Titles start only through the original firmware | accepted 2026-10-23 | The firmware launcher starts titles; direct `jexec` of a title is a kernel test tool, not evidence of retail behaviour; titles without the firmware are deferred | [ADR-014](ADR-014-titles-through-firmware-launcher.md) |
| 015 | Retail storage layout for the original mini-syscore | accepted 2026-10-25 (amended 2026-10-26) | The VM presents retail-named partition providers; the original mini-syscore mounts them; `exfatfs` is a UFS alias; writable partitions start as a fresh console | [ADR-015](ADR-015-retail-storage-layout.md) |
| 016 | Save images and homebrew package images | accepted 2026-11-01 | No Sony keys; our kernel answers the VM secure-processor requests (keystone verification succeeds); `pfs` save images are a UFS alias with VM-local save keys and md(4) LVD; homebrew PKG/PFS read-only with EKPFS from ContentId and passcode only | [ADR-016](ADR-016-save-and-package-images.md) |
| 017 | Titles use a VM trophy library | accepted 2026-11-03 | Title processes that load libSceNpTrophy get our own module through a one-row loader substitution (ShellCore and ShellUI keep Sony's file); calls succeed after the retail argument checks, nothing is stored, no keys; a recorded shortcut until the package route with a development identity | [ADR-017](ADR-017-vm-trophy-library.md) |
| 018 | Sony userspace translated in-process on an arm64 kernel on the Mac | accepted 2026-11-04 | On Apple Silicon the kernel runs as arm64 under HVF and x86jit translates Sony userspace inside each process through one versioned interface (XI); system modules AOT per firmware on a VM-local cache disk, titles JIT; x86jit upstream at a pin, Orbis code in runtime/orbis-xlate/; amd64 stays the correctness reference (the native oracle), the gate and the only path on x86 hosts; stop rule on Celeste no-draw flips on the Mac | [ADR-018](ADR-018-arm64-translated-userspace.md) |
| 019 | GPU-resident, asynchronous rendering on unified memory | accepted 2026-11-11 | Owner policy: 60 fps over byte-exact guest RAM. Ordered asynchronous GPU execution with a completion service (labels faithful; direct GPU labels only after qualification), attachments resident in native images and converted on the GPU on demand, stale CPU reads of attachments accepted until access guards, dirty tracking instead of compares, scanout from GPU images, concurrent context lanes; faithful/resident/verify global modes, no per-title policies | [ADR-019](ADR-019-gpu-resident-async-rendering.md) |
| 020 | Guest write tracking through a carried QEMU HVF patch | accepted 2026-11-14 | A private QEMU dirty tracker over GPU-subscribed guest-physical granules, protect-then-harvest at submit ingress, console race semantics, backend version ledger; unknown means faithful | [ADR-020](ADR-020-guest-write-tracking-qemu.md) |

## Decisions without a separate ADR

Summary table from the plan, by area.

| Area | Decision | Why |
|---|---|---|
| Kernel base | FreeBSD 15, stable/15 branch | ABI compatibility is provided by the personality; a new base gives drm-kmod, virtio, security fixes and cross-build |
| CPU | x86-64, Zen 2 profile | PS5's native architecture; the profile exposes missing instructions |
| Emulation | Stock QEMU (see ADR-003 amendments: our own macOS build with patches, a vhost-user build for `opgpu`) | Own devices as virtio + vhost-user backend, without a fork |
| ABI order | Orbis in M1–M3, Prospero from M4 (accepted) | Uses existing data, orbsdk and PS4 on 11.00 |
| Services | Original Sony at the start | We do not reimplement the whole userspace |
| Graphics | Translation in host userspace; GNM (M5) before AGC (M7) | Isolation, performance, portability; all existing GPU knowledge and tests concern GNM |
| GPU backends | Vulkan everywhere, MoltenVK on macOS | One backend, code from unemups4 (ADR-008); native Metal only after measurements in M5.6 |
| Hardware | QEMU now (Mac TCG; Legion KVM bridge host since 2026-10-26), bare metal on the BC-250 (H1) | Bare metal is a design constraint, not a parallel target |
| RE | Interoperability with a provenance register | OrbAtlas uses decompilation; we name it directly |
| License | BSD for the kernel and own components | ADR-007 |
| Contract status | implemented in OpenProspero | OrbAtlas records facts, the consumer makes choices (ADR-009) |
| unemups4 | Loader oracle and GPU backend base (accepted 2026-10-17)[^unemups4] | Mature GNM frontend and Vulkan backend; license to be changed by the author (ADR-007, ADR-008) |

[^unemups4]: Status as in ADR-008. The table in the plan still had “(proposal)”.
