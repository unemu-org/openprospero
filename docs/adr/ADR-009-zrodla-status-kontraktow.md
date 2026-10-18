# ADR-009 — Źródła definicji i status kontraktów

Status: przyjęte 2026-10-18 (decyzja właściciela przy przeniesieniu do docs/adr)

## Kontekst

OrbAtlas zapisuje fakty, a wybory robi konsument (ps4-abi decision-17).

## Decyzja

Status `implemented` żyje w OpenProspero: plik kontraktów w repozytorium wskazuje fakt OrbAtlas po
NID albo numerze syscalla oraz commit orbdata, który go potwierdził.

## Konsekwencje

`observed` i `verified` wynikają z rodzaju dowodu w orbdata (measured, hardware, names), a nie z
osobnego pola.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- [11 Kontrakty i źródła danych](../architecture/11-kontrakty.md), [README architektury](../architecture/README.md).
- ps4-abi decision-17 (w OrbAtlas).
