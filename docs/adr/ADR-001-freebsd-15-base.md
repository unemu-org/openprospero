# ADR-001 — FreeBSD 15 (stable/15) as base

Status: accepted 2026-10-18 (owner decision when moved to docs/adr)

## Context

The FreeBSD stable/15 branch is supported until 31 December 2029. A single release is short-lived, e.g. 15.1 until 31 March 2027. FreeBSD 12 is out: it already has the post-ino64 ABI, so it gives no advantage, and it is unsupported.

## Decision

The kernel is based on the FreeBSD stable/15 branch. The fork tracks stable/15 and is rebased onto subsequent 15.x releases, not pinned to a single releng.

The COMPAT_FREEBSD11 option is set explicitly in the OPENPROSPERO configuration, without relying on GENERIC.

## Consequences

Old syscall versions (`freebsd11_stat`, `freebsd11_getdirentries`, etc.) from `COMPAT_FREEBSD11` are used by the personality where the contract matches.

FreeBSD 11.4 stays as an isolated reference VM for differential tests.

## Re-evaluation

When ABI tests show behaviour that cannot be reproduced in the personality without changes outside `sys/compat/*`.

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
- [02 Kernel base](../architecture/02-kernel.md).
