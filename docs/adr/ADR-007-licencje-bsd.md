# ADR-007 — Licencje (przyjęte: BSD)

Status: przyjęte (BSD)

## Decyzja

Kernel zachowuje licencję BSD z FreeBSD. Własne komponenty userspace (usługi, runtime GPU,
narzędzia) też są na BSD, spójnie z bazą. Kod przejmowany z unemups4 dostaje od autora licencję BSD.

## Konsekwencje

Audyt zależności obowiązuje dla wszystkich komponentów.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- [09 Grafika](../architecture/09-grafika.md).
- [ADR-008](ADR-008-unemups4-oracles-sigprobe.md).
