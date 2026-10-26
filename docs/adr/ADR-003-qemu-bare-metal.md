# ADR-003 — QEMU as development platform, bare metal as a constraint

Status: proposed (proposal ready for acceptance); clarification after S09 accepted 2026-10-17

Date: 2026-10-17 (clarification)

## Decision

QEMU is used for development and CI. No component may depend on QEMU: our own devices are virtio specifications with a backend in a separate host process (vhost-user). We implement bare metal in M8 on one reference AMD configuration.

## Clarification after S09 (accepted 2026-10-17)

On Linux we use stock QEMU. On macOS Homebrew has no vhost-user, so the GPU transport requires our own QEMU build with `--enable-vhost-user` and one 3-line patch from the ADR-011 register, until upstream accepts it. This is not a maintained fork: no change beyond this patch; the device is the stock `vhost-user-test-device-pci`.

## Amendments

- 2026-10-18: bare metal is M8 (roadmap v3; the plan text had M7 from version 2).
- 2026-10-21 (owner decision): the real test machine is the AMD BC-250 board (Zen 2 + RDNA 2), booted
  bare-metal, instead of KVM on the Legion. Integration tests and CI run on it; the Mac QEMU TCG VM
  stays the development platform and runs the daily gate. The rule that no component may depend on
  QEMU is unchanged. Open: the GPU role of the BC-250 (S08b `op-5ry.23`).
- 2026-10-26 (owner decision): the Legion (Ryzen, Proxmox/KVM) returns as a bridge test host for
  faster gate and S24 runs under KVM until the BC-250 is ready; the BC-250 stays the target test
  machine. The T2/T5 boot needs our vhost-user QEMU build (`tools/qemu/build-qemu-macos.sh`; a Linux
  build follows with the Legion setup).

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
- [01 System and layers](../architecture/01-system.md), [13 Environments, build and repository](../architecture/13-environments-build.md) (bare metal in M8).
- Spike S09 (`op-5ry.13`): [s09-vhost-user-macos.md](../research/s09-vhost-user-macos.md).
- [ADR-011](ADR-011-hooks-and-patches.md) (patch register).
