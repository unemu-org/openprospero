# Decyzje architektoniczne (ADR)

ADR-y zostały pierwotnie rozstrzygnięte w dokumencie [„OpenProspero — plan techniczny
v3”](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6); od teraz zapisem decyzji są te pliki, a
zmiana wymaga nowego ADR albo sekcji z poprawką i datą.

| ADR | Tytuł | Status | Decyzja | Plik |
|---|---|---|---|---|
| 000 | Pochodzenie binariów Sony | przyjęte 2026-10-18 | Moduły Sony tylko z dumpów z własnych konsol (PS4 11.00, PS5 7.00); nigdy w repozytorium | [ADR-000](ADR-000-pochodzenie-binariow-sony.md) |
| 001 | FreeBSD 15 (stable/15) jako baza | przyjęte 2026-10-18 | Kernel śledzi stable/15 i jest rebase'owany na kolejne wydania 15.x | [ADR-001](ADR-001-freebsd-15-baza.md) |
| 002 | Personality jako osobne `sysentvec` | przyjęte 2026-10-18 | Orbis i Prospero mają własne tablice syscalli; natywne ABI FreeBSD nietknięte | [ADR-002](ADR-002-personality-sysentvec.md) |
| 003 | QEMU jako platforma developerska, bare metal jako ograniczenie | proponowane; doprecyzowanie przyjęte 2026-10-17 | Żaden komponent nie zależy od QEMU; na Macu własny build QEMU z jedną łatką | [ADR-003](ADR-003-qemu-bare-metal.md) |
| 004 | Kontrakt dynlib | przyjęte (potwierdzone w S04) | Dynlib działa w kernelu, tak jak u Sony | [ADR-004](ADR-004-kontrakt-dynlib.md) |
| 005 | Komponenty Sony z zewnątrz, własny kod z ewidencją | przyjęte 2026-10-18 | Brak bibliotek Sony w repozytorium; każdy kontrakt ma źródło wiedzy | [ADR-005](ADR-005-komponenty-sony-ewidencja.md) |
| 006 | Kolejność personality | przyjęte (wariant A) | Orbis w M1–M3, Prospero od M4 | [ADR-006](ADR-006-kolejnosc-personality.md) |
| 007 | Licencje | przyjęte | BSD dla kernela i własnych komponentów | [ADR-007](ADR-007-licencje-bsd.md) |
| 008 | unemups4, oracles i sigprobe | przyjęte 2026-10-17 | Runtime GPU z kodu unemups4, przenoszony do `graphics/` na BSD z review każdego fragmentu | [ADR-008](ADR-008-unemups4-oracles-sigprobe.md) |
| 009 | Źródła definicji i status kontraktów | przyjęte 2026-10-18 | Status `implemented` żyje w OpenProspero; fakty w OrbAtlas | [ADR-009](ADR-009-zrodla-status-kontraktow.md) |
| 010 | Minimum ruchomych części | przyjęte | Każda ruchoma część wymaga uzasadnienia; własne procesy to tylko `opsupervisor` i `opgpu` | [ADR-010](ADR-010-minimum-ruchomych-czesci.md) |
| 011 | Haki i łatki poza naszym kodem | przyjęte | Zmiany w FreeBSD poza `sys/compat` tylko jako nazwane haki z rejestru | [ADR-011](ADR-011-haki-i-latki.md) |

## Decyzje bez osobnego ADR

Tabela podsumowania z planu, według obszaru.

| Obszar | Decyzja | Dlaczego |
|---|---|---|
| Baza kernela | FreeBSD 15, gałąź stable/15 | Zgodność ABI zapewnia personality; nowa baza daje drm-kmod, virtio, poprawki bezpieczeństwa i cross-build |
| CPU | x86-64, profil Zen 2 | Natywna architektura PS5; profil ujawnia brakujące instrukcje |
| Emulacja | Stock QEMU | Urządzenia własne jako virtio + backend vhost-user, bez forka |
| Kolejność ABI | Orbis w M1–M3, Prospero od M4 (przyjęte) | Wykorzystuje istniejące dane, orbsdk i PS4 na 11.00 |
| Usługi | Oryginalne Sony na początek | Nie reimplementujemy całego userspace |
| Grafika | Translacja w userspace hosta; GNM (M5) przed AGC (M7) | Izolacja, wydajność, przenośność; cała istniejąca wiedza i testy GPU dotyczą GNM |
| Backendy GPU | Vulkan wszędzie, MoltenVK na macOS | Jeden backend, kod z unemups4 (ADR-008); natywny Metal tylko po pomiarach M5.6 |
| Hardware | QEMU teraz, bare metal w M8 | Bare metal to ograniczenie projektowe, nie równoległy cel |
| RE | Interoperacyjność z ewidencją pochodzenia | OrbAtlas korzysta z dekompilacji; nazywamy to wprost |
| Licencja | BSD dla kernela i własnych komponentów | ADR-007 |
| Status kontraktów | implemented w OpenProspero | OrbAtlas zapisuje fakty, wybory robi konsument (ADR-009) |
| unemups4 | Wyrocznia loadera i baza backendu GPU (przyjęte 2026-10-17)[^unemups4] | Dojrzały frontend GNM i backend Vulkan; licencja do zmiany przez autora (ADR-007, ADR-008) |

[^unemups4]: Status jak w ADR-008. Tabela w planie nadal miała „(propozycja)”.
