# ADR-009 — Sources of definitions and contract status

Status: accepted 2026-10-18 (owner decision when moved to docs/adr)

## Context

OrbAtlas records facts, and the consumer makes the choices (ps4-abi decision-17).

## Decision

The status `implemented` lives in OpenProspero: the contracts file in the repository points to the OrbAtlas fact by NID or syscall number, and to the orbdata commit that confirmed it.

## Consequences

`observed` and `verified` follow from the kind of evidence in orbdata (measured, hardware, names), not from a separate field.

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
- [11 Contracts and data sources](../architecture/11-contracts.md), [Architecture README](../architecture/README.md).
- ps4-abi decision-17 (in OrbAtlas).
