# ADR-002 — Personality jako osobne `sysentvec`

Status: przyjęte 2026-10-18 (decyzja właściciela przy przeniesieniu do docs/adr)

## Decyzja

Orbis i Prospero mają własne tablice syscalli, typy i konwersje.

## Konsekwencje

Natywne ABI FreeBSD pozostaje nietknięte, więc powłoka i narzędzia diagnostyczne działają zawsze.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- [01 System i warstwy](../architecture/01-system.md).
