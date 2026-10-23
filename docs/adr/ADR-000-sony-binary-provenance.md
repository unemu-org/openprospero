# ADR-000 — Origin of Sony binaries

Status: accepted 2026-10-18 (owner decision when moved to docs/adr)

## Context

These are the same dumps that orbdata measures (groups `ps4/firmware/11.00` and `ps5/firmware/7.00` in the store). A dump is a decrypted ELF. The current dumps do not keep the SELF metadata (authinfo).

## Decision

Original modules come only from dumps of our own consoles: PS4 on 11.00 and PS5 on 7.00. Decrypting SELF is not part of the project, and Sony binaries never enter the repository.

## Consequences

If M4.6 needs SELF metadata (authinfo), the dumping process has to be extended.

## Re-evaluation

When a firmware other than the frozen ones is needed.

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
- Chapters that refer to this ADR: [README](../architecture/README.md) (reference firmware), [04 Loader and dynlib](../architecture/04-loader-dynlib.md).

## Amendment 2026-10-19 (owner decision, op-s98.1)

The loader also accepts a narrow **fake SELF** profile from OpenOrbis: an unencrypted homebrew container that only wraps an ELF. The kernel reads its segments with range validation; nothing is decrypted, and an encrypted (retail) SELF is rejected with `ENOEXEC`. The rule „decrypting SELF is not part of the project” and the ban on Sony binaries in the repository remain unchanged; fake SELF test files are generated at build time from our own ELFs.

## Amendment 2026-10-23 (owner decision, op-mol.26)

**No retail kernel inspection.** The project never dumps, reads, disassembles or searches a retail PS4 or PS5 kernel. That includes looking in it for data tables such as the RegMgr initial values. OpenProspero reproduces kernel behaviour only by observing it from outside:

- syscall results from read-only console probes that the owner runs (`ps4-abi run`, `tests/experiments/`);
- the userspace modules that call the kernel, as orbdata measures them and as research notes read them (chapter 11).

The simulation improves as these observations accumulate. A fact that only the kernel image could provide stays OPEN in the research note until a black-box probe settles it. The reason is the clean-room provenance of the personality kernel: it must not depend on reading Sony's kernel. The rules above (dumps of our own consoles only, no SELF decryption, no Sony binaries in the repository) are unchanged. Userspace modules from those dumps remain the reference that research reads.
