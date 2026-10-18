# ADR-005 — Komponenty Sony z zewnątrz, własny kod z ewidencją

Status: przyjęte 2026-10-18 (decyzja właściciela przy przeniesieniu do docs/adr)

## Decyzja

Repozytorium nie zawiera bibliotek ani firmware Sony. Każdy kontrakt ma udokumentowane źródło
wiedzy. Kod zdekompilowany nie trafia do implementacji (szczegóły w sekcji o pochodzeniu kodu).

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”; szczegóły w sekcji planu o pochodzeniu kodu.
- [11 Kontrakty i źródła danych](../architecture/11-kontrakty.md).
