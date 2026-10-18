# ADR-001 — FreeBSD 15 (stable/15) jako baza

Status: przyjęte 2026-10-18 (decyzja właściciela przy przeniesieniu do docs/adr)

## Kontekst

Gałąź stable/15 FreeBSD jest wspierana do 31 grudnia 2029. Pojedyncze wydanie żyje krótko, np. 15.1
do 31 marca 2027. FreeBSD 12 odpada: ma już ABI po ino64, więc nie daje przewagi, i jest bez
wsparcia.

## Decyzja

Kernel bazuje na gałęzi stable/15 FreeBSD. Fork śledzi stable/15 i jest rebase'owany na kolejne
wydania 15.x, a nie przypięty do jednego releng.

Opcja COMPAT_FREEBSD11 jest wpisana jawnie do konfiguracji OPENPROSPERO, bez polegania na GENERIC.

## Konsekwencje

Stare wersje syscalli (`freebsd11_stat`, `freebsd11_getdirentries` itd.) z `COMPAT_FREEBSD11` są
wykorzystywane przez personality tam, gdzie kontrakt się zgadza.

FreeBSD 11.4 zostaje izolowaną VM-ką referencyjną do testów różnicowych.

## Ponowna ocena

Gdy testy ABI wykażą zachowanie, którego nie da się odtworzyć w personality bez zmian poza
`sys/compat/*`.

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- [02 Kernel bazowy](../architecture/02-kernel.md).
