# ADR-002 — Personality as a separate `sysentvec`

Status: accepted 2026-10-18 (owner decision when moved to docs/adr)

## Decision

Orbis and Prospero have their own syscall tables, types and conversions.

## Consequences

The native FreeBSD ABI stays untouched, so the shell and diagnostic tools always work.

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
- [01 System and layers](../architecture/01-system.md).
