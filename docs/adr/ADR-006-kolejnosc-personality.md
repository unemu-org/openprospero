# ADR-006 — Kolejność personality (przyjęty wariant A)

Status: przyjęte (wariant A)

## Kontekst

Dla Orbisa istnieją dane OrbAtlas, orbsdk, harness konsolowy i cała dotychczasowa wiedza GPU (GNM).
Wspólny jest mechanizm (sysentvec, exec, dynlib), ale nie format modułów: moduły PS5 7.00 nie mają
`PT_SCE_DYNLIBDATA` i używają innych tagów DT (M4.0).

## Decyzja

Orbis jest pierwszą personality w M1–M3, a Prospero dochodzi od M4.

Odrzucony wariant B: Prospero od początku. Dla PS5 7.00 nie ma tabeli syscalli ani materiału o AGC,
a decyzja „GNM przed AGC” wymaga działającego Orbisa.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
