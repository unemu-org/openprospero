# Architektura OpenProspero

Ten katalog opisuje docelowy kształt systemu, rozdział po rozdziale. Plan techniczny (milestone'y,
ADR-y, backlog) żyje w dokumencie „OpenProspero — plan techniczny v3”; tutaj jest to, **do czego
dążymy** i **dlaczego tak**. Każda niewiadoma, która może zmienić kształt rozdziału, ma własny spike
w beads (epic `op-5ry`), a mapa ryzyka w [15-ryzyka.md](15-ryzyka.md).

## Zasada nadrzędna: jak najmniej ruchomych części (ADR-010)

Ruchoma część to wszystko, co może się zepsuć niezależnie od reszty: osobny proces, osobny protokół,
osobny format danych, osobny build, osobna kopia tej samej wiedzy. Każda z nich wymaga testów,
wersjonowania i diagnostyki. Dlatego:

1. **Najpierw mechanizm, który FreeBSD już ma.** Jail, nullfs, devfs, `procctl(PROC_REAP_ACQUIRE)`,
   DTrace, `sysentvec`, `imgact`, ATF/Kyua, `make buildkernel`. Własny kod piszemy dopiero, gdy
   mechanizm FreeBSD nie pokrywa kontraktu Sony.
2. **Kontrakt odtwarzamy tam, gdzie Sony go umieściło.** Jeśli libkernel oczekuje syscalla, robi to
   kernel. Nie dokładamy procesu pośredniczącego, który musi być zsynchronizowany z kernelem.
3. **Jeden protokół na jedną granicę.** Grafika ma jeden protokół między kernelem a runtime GPU,
   niezależny od transportu (virtio w QEMU, kanał lokalny na bare metal).
4. **Jedno źródło każdego faktu.** Fakty o ABI są w orbdata (OrbAtlas), stan implementacji jest
   w `contracts/` tego repozytorium. Nic nie jest przepisywane ręcznie w dwóch miejscach.
5. **Jeden backend na jedną warstwę.** Jeden renderer (Vulkan), jeden runtime GPU, jedna
   konfiguracja kernela, jeden obraz VM.
6. **Brak to błąd, nie sukces.** Każde nieobsłużone wywołanie, urządzenie albo usługa daje wpis
   diagnostyczny i błąd, który zwróciłby oryginalny system. Nie ma cichych stubów.

## Inwentarz ruchomych części (docelowy)

| Część | Rodzaj | Dlaczego musi istnieć |
|---|---|---|
| Kernel OPENPROSPERO (fork FreeBSD stable/15) | binarium | Fundament; personality żyje w `sys/compat/*` |
| `sys/compat/orbis`, `sys/compat/prospero` | kod kernela | Kontrakty ABI Sony |
| Nadzorca (`opsupervisor`) | proces | Uruchamia init Sony w jailu i trzyma drzewo procesów |
| Runtime GPU (`opgpu`) | proces | Tłumaczenie PM4/GCN na Vulkan; poza kernelem z powodu złożoności |
| Protokół urządzenia GPU | specyfikacja | Jedyna granica kernel ↔ runtime GPU |
| `contracts/` | dane w repo | Status `implemented` kontraktów (ADR-009) |
| Obraz VM (QCOW2) | artefakt | Jedno środowisko dla Maca, Legiona i CI |

Wszystko poza tą tabelą wymaga uzasadnienia w rozdziale albo w ADR. Usługi otwarte (M6) dochodzą jako
procesy zastępujące oryginalne, nie jako nowa warstwa.

## Jakość kodu w repozytorium

Kod powstaje dwiema drogami: jako prototyp w spiku (żeby odpowiedzieć na pytanie) albo jako kod
docelowy (port z review albo implementacja milestone'u). Prototyp, który zostaje, jest **utwardzany w
miejscu**, a nie pisany od nowa: przechodzi review linia po linii z logiem znalezisk w `docs/research/`,
tak samo jak kod przenoszony z unemups4. **Kod prototypowy nie zalicza Definition of Done żadnego
milestone'u**, dopóki nie przejdzie review.

Od S02 (decyzja właściciela 2026-10-17) kod spików **nie jest mergowany** do `main`: zostaje na gałęzi
`spike/<klucz>`, a do `main` idą tylko notatka badawcza, zmiana architektury i eksperymenty na konsolę.
Tabela niżej opisuje kod zmergowany wcześniej.

| Katalog | Stan | Utwardzanie |
|---|---|---|
| `graphics/{tiling,pm4,drawstate,surface,gcn}` | docelowy (port ADR-008, dwa review, wyrocznie AddrLib/Mesa/LLVM) | — |
| `kernel/sys/compat/{orbis,sce}`: sysvec, syscalle, `imgact_sce`, 601, `sce_vm`, `sce_event` | docelowy (utwardzony `op-5xv.6`, log `docs/research/harden-personality.md`) | — |
| `kernel/sys/compat/sce/sce_dynlib*` | docelowy (utwardzony `op-s98.7`, dwa review, log `docs/research/harden-dynlib.md`) | testy drugiej rundy `op-s98.8` przed DoD M2; funkcje M2 w `op-s98.1`, `op-s98.2`, `op-s98.6` |
| `kernel/sys/compat/sce/sce_dbg.c` | docelowy (utwardzony `op-5xv.6`) | — |
| `kernel/sys/dev/virtio/opgpu`, `graphics/transport/vhost` | docelowy (utwardzony `op-bmr.25`, dwa review, log `docs/research/harden-opgpu.md`) | — |
| `graphics/protocol/SPEC.md` | wersja 1 (`op-bmr.25`) | `HELLO` i wyjątek GPU w M5 |
| `graphics/tools/replay`, `graphics/third_party`, `graphics/tools/link-unemups4.sh` | do usunięcia (S11; zależy od checkoutu unemups4) | usunąć po porcie wykonawcy i backendu |
| `kernel/conf`, `tools/`, `tests/` (runnery, eksperymenty, diagnostyka) | infrastruktura | review przy pierwszej zmianie, która ich dotyka |
| `runtime/policies` | dane w repo (`op-gf6.5`, review Sol, kod Claude Opus) | polityka authinfo kompilowana do kernela przez `tools/contracts`; wpisy `fixture:`/`assumed:` |
| `contracts/`, `tools/contracts` | docelowy (`op-5xv.1`, trzy rundy review, log `docs/research/m1-contracts.md`) | — |
| `tests/experiments/host` | infrastruktura testowa (`op-5ry.55`, review Claude, kod GPT-6.1-Sol) | aplikacja PS4 (TMPS10054) uruchamiająca eksperymenty jako zwykły proces gry; buduje się zestawem właściciela poza repozytorium |

## Rozdziały

| # | Rozdział | Milestone |
|---|---|---|
| 01 | [System i warstwy](01-system.md) | całość |
| 02 | [Kernel bazowy](02-kernel.md) | M0 |
| 03 | [Personality ABI](03-personality.md) | M1, M4 |
| 04 | [Loader i dynlib](04-loader-dynlib.md) | M2 |
| 05 | [Pamięć](05-pamiec.md) | M3, M5 |
| 06 | [Procesy, wątki, sygnały, zdarzenia](06-procesy-watki.md) | M3 |
| 07 | [Pliki i urządzenia](07-pliki-urzadzenia.md) | M3 |
| 08 | [Init, usługi i IPC](08-uslugi-ipc.md) | M4, M6 |
| 09 | [Grafika](09-grafika.md) | M5, M7, M8 |
| 10 | [Diagnostyka i tracing](10-diagnostyka.md) | M3+ |
| 11 | [Kontrakty i źródła danych](11-kontrakty.md) | M1+ |
| 12 | [Testy](12-testy.md) | całość |
| 13 | [Środowiska, build i repozytorium](13-srodowiska-build.md) | M0, M8 |
| 14 | [Prospero](14-prospero.md) | M4, M7 |
| 15 | [Ryzyka i spiki](15-ryzyka.md) | całość |

## Konwencje

- Każdy rozdział ma sekcje: **Cel**, **Decyzje**, **Elementy**, **Interfejsy**, **Czego nie robimy**,
  **Niewiadome** (z identyfikatorami spików w beads), **Źródła**.
- „Fakt” w tych dokumentach ma źródło (repozytorium, plik, pomiar). Bez źródła to hipoteza i jest tak
  nazwana.
- Firmware referencyjny: PS4 11.00, PS5 7.00 (ADR-000).
