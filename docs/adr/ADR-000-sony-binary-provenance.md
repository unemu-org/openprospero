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
