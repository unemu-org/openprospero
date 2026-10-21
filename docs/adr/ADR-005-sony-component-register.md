# ADR-005 — Sony components from outside, own code with a register

Status: accepted 2026-10-18 (owner decision when moved to docs/adr)

## Decision

The repository contains no Sony libraries or firmware. Every contract has a documented source of knowledge. Decompiled code does not enter the implementation (details in the section on the origin of code).

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”; details in the plan's section on the origin of code.
- [11 Contracts and data sources](../architecture/11-contracts.md).
