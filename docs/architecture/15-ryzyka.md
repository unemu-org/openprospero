# 15 — Ryzyka i spiki

Celem spików jest to, żeby architektura nie zmieniła się w trakcie budowy w sposób, który wymusza
przerabianie połowy systemu. Każda decyzja z tego katalogu, która
może się okazać błędna, ma spike, który ją sprawdza **zanim** zależy od niej kod.

## Jak spiki chronią architekturę

1. **Każda ryzykowna decyzja ma spike, który może ją obalić.** Tabela niżej mapuje decyzję na spike,
   skutek porażki i plan B. Decyzja bez spika to decyzja, której ryzyko oceniliśmy jako niskie.
2. **Najpierw spiki o największym zasięgu.** Spike, którego porażka zmienia granicę między dużymi
   częściami systemu (kernel ↔ userspace, protokół GPU), idzie przed spikiem, którego porażka zmienia
   jeden plik.
3. **Zmiany zamykamy za stabilnymi granicami.** Trzy granice traktujemy jako kontrakty od pierwszego
   dnia: tablica syscalli personality, protokół urządzenia GPU i format `contracts/`. Jeśli spike
   obali decyzję po jednej stronie granicy, druga strona się nie zmienia.
4. **Spike kończy się zmianą dokumentu.** Wynik trafia do rozdziału architektury albo do ADR. Dopiero
   wtedy kod może zależeć od decyzji.

## Fundamenty

Spiki dzielą cztery narzędzia (fundamenty, też w beads). Budujemy je raz, przed spikami, i zostają w projekcie jako
infrastruktura testów.

| # | Fundament | Używają | Zostaje jako |
|---|---|---|---|
| F1 | Eksperymenty różnicowe (`op-5ry.1`) | S01–S07, S13, S15 | Testy referencyjne |
| F2 | Mapa interfejsów kernela (ATL-88) (`op-5ry.2`) | S01–S03, S05, S06, S13, S15, S18 | Źródło `contracts/` |
| F3 | Laboratorium kernela (`op-5ry.3`) (zawiera S08 i S17) | S04, S05, S07, S18 | Zalążek M1 |
| F4 | Odtwarzacz zrzutów PM4 (`op-5ry.4`) | S01, S10, S11 | Testy regresji `opgpu` |

## Mapa ryzyka

Zasięg: **duży** — zmienia granicę między częściami systemu albo dodaje ruchomą część;
**średni** — zmienia jeden rozdział; **mały** — zmienia dane albo środowisko.

| Decyzja (rozdział) | Spike | Jeśli hipoteza upadnie | Plan B | Zasięg |
|---|---|---|---|---|
| Kernel nie interpretuje PM4; jeden protokół GPU (09) | S01 | **Potwierdzone z doprecyzowaniem:** kernel dekoduje tylko pakiety IB z ioctla i maskuje ich śmieciowe bity; dochodzi sterownik `dce` i strona doorbell dla compute | Sterownik `gc` emuluje tę część; protokół przenosi gotowe pakiety | duży |
| Dynlib w kernelu (04) | S04 | **Potwierdzone:** libkernel nie ma kodu relokacji, kernel Sony robi to w 599; prototyp ~1,2 tys. linii | Helper w userspace za tym samym kontraktem syscalli | duży |
| IPMI Sony na mechanizmach FreeBSD; usługi dla tytułu (08) | S22 (`op-5ry.57`) | IPMI wymaga zachowań kernela spoza `sys/compat` albo tytuł potrzebuje całego łańcucha SysCore/ShellCore | Hak w kernelu (ADR-011) albo pełny start usług Sony | duży |
| Init Sony bez PID 1, pod nadzorcą (08) | S15 | Init wymaga PID 1 albo cech, których jail nie daje | Init jako PID 1 w osobnej instancji (VM albo jail z `init` Sony) | duży |
| Runtime GPU z unemups4 (09) | S11 | **Potwierdzone z refaktorem** (2–3 tys. linii w unemups4); trójkąt renderuje się poza emulatorem na MoltenVK | Nowa warstwa wejścia; dekoder i rekompilator z unemups4 zostają | średni |
| Direct memory na obiektach `vm` (05) | S02 | Semantyka wymaga zmian w `vm` | Nazwany hak w `vm` z ADR | średni |
| Strona 16 KiB w `sys/compat` (05) | S07 | **Potwierdzone:** adaptery 477, 73, 74, 202 i auxv, bez zmian w `vm` | Nazwany hak w `vm` z ADR | średni |
| Equeue = kqueue (06) | S03 | **Potwierdzone:** kqueue + namedobj; filtry Sony w wolnym slocie −12 bez zmian w drzewie (do potwierdzenia w M3) | Własny obiekt zdarzeń w `sys/compat/sce` albo hak w `kern_event.c` (ADR-011) | średni |
| Drzewo plików = jail + nullfs (07) | S18 | Kod Sony zależy od zachowań, których nullfs nie daje | Warstwa ścieżek w personality (wzór `kern_alternate_path`) | średni |
| Spójność pamięci w runtime (09) | S10 | Koszt hashowania i kopii jest za duży | Ochrona zapisu stron eksportowana przez kernel | średni |
| Loader PS5 jako gałąź `imgact_sce` (14) | S12 | **Potwierdzone:** 12 różnic, wszystkie w parserze jednego obrazu; format per obraz | Osobny `imgact_prospero` | średni |
| DTrace jako jedyny tracing (10) | S17 | **Potwierdzone** z hakiem `SYSTRACE_ABI_HEADER` (ADR-011) | Sondy SDT ręcznie w adapterach | mały |
| Mac jako host M5 (13) | S09 | **Potwierdzone z zastrzeżeniem:** własny build QEMU z vhost-user i 3-liniową łatką (ADR-011) | Główna pętla M5 na Legionie bez okna | mały |
| Build przez `make.py` na hoście (13) | S08 | **Potwierdzone na macOS** (jedna łatka hosta); Linux: S08b | VM-ka buildowa FreeBSD na Legionie | mały |
| Ten sam CPUID w TCG i KVM (13) | S08b | Przypięty ciąg `-cpu` nie wyrówna CPUID | Rozszerzona lista wyłączonych cech | mały |
| Semantyka instrukcji GCN w interpreterze i rekompilatorze (09, 12) | F1 compute na PS4 | Interpreter i rekompilator zgodne ze sobą, ale nie ze sprzętem | Przypadki z konsoli jako jedyne źródło prawdy; do tego czasu wyniki z przewodnika ISA oznaczone jako niepotwierdzone | średni |
| Fale 64 na GPU hosta (09) | port 8 (pomiar MoltenVK) | **Potwierdzone ograniczenie:** M5 ma podgrupy 32, 64 nie da się wymusić; korpusy prawie nie używają operacji całofalowych | Emulacja w compute (dwie podgrupy + pamięć grupy, ×2,6), poza compute nazwany błąd albo interpreter | średni |
| Zmiennoprzecinkowe zachowanie i kompilator GPU hosta (09) | S21 | **Potwierdzone:** host spłaszcza denormale f32, nie ma f64, kompilator AGX wywraca się powyżej ~135 żywych wartości (gry do 216) | Drabina: natywnie → rejestry w tablicy (×3,3–6,0) → nazwany błąd; denormale f32 przez soft float; f64 nazwany błąd; pełna szybkość na hoście z innym GPU (Legion) | średni |
| Shader gościa zapętlony albo wrogi zawiesza GPU hosta (09) | port 8c (review adwersarialny) | **Potwierdzone:** tłumaczenie jest wierne, więc pętla bez końca w GCN to pętla bez końca na hoście; model per linia v1 sam tworzył takie pętle (usunięte w v2) | Watchdog dyspozycji w wykonawcy (op-3yj.4): limit czasu albo licznik iteracji, nazwany błąd zamiast zawieszenia | średni |
| Linie fali bez wyścigu na tych samych bajtach (09) | port 8d (R-M5, R-M6) | **Przyjęte (ASSUMED):** na hoście wywołania fali nie mają kolejności między sobą, w sprzęcie każda linia czyta przed zapisem dowolnej; shader z takim wyścigiem dałby inny wynik | Wersja ścisła reguły (zapis po zapisie i zapis po odczycie innej linii to nazwany błąd), koszt dziś 0 programów; pytanie do konsoli (F1) | średni |
| Grupa robocza compute to jedna fala (09) | port 8d (R-M7) | **Kontrakt wykonawcy:** bariera nad falą wymaga grupy roboczej dokładnie 64 wywołań; gra z większą grupą nie pasuje | Odczyt skalarny w programie z zapisem w większej grupie to nazwany błąd; luzowanie R-M7: op-3yj.6 | mały |
| A Sony process writes any sysctl through 202 (03) | op-5xv.8 (review), op-gf6.24 | **Closed by the jail (2026-10-21):** a Sony image runs only in a jail (exec in prison0 refused), where a write needs `CTLFLAG_PRISON` or `CTLFLAG_ANYBODY`; probes `sysctl-write`/`sysctl-hostname` give `EPERM` (`docs/research/m3-sony-jail.md`) | — | średni |
| Jail shares host file contents; host devices must be hidden (07) | op-gf6.24, op-gf6.27 | **Device exposure addressed by step 1b:** distinct nullfs root `/jails/sony`, separate devfs, ruleset 100 (base jail ruleset 4 plus only `dmem[0-2]`). Probes require `ENOENT` for read-only opens of `mem`, `kmem`, `io`, `vtbd0` and `gpt/rootfs` in Sony, successful native opens, and absence of every VM disk. Securelevel alone cannot block reads. **Still accepted until op-gf6.20:** host file contents remain shared and writable (`PRIV_VFS_*`) | op-gf6.20: supervisor's full tree, `/system` read-only; op-gf6.25: title uid. Step 1b gate evidence: `docs/research/m3-sony-jail.md` | średni |
| Sony libraries need a privilege the jail denies (03, 07) | op-gf6.24, op-gf6.21 | A live call fails `EPERM` where the console succeeds (candidates: mlock in libSceFont/libSceAvcap/libScePsm, settime in libSceRtc) | One `allow.*` parameter in `tools/build/jail.conf` with the measurement as reason | mały |
| Testy ABI w TCG są wiarygodne (12, 13) | S19 | **Potwierdzone** poza trybem MXCSR.MM (tylko KVM) | Te testy tylko na KVM | mały |
| Klasy numerów syscalli (03) | S06, S13 | Więcej numerów ma semantykę Sony | Więcej adapterów; granica się nie zmienia | mały |
| Lista inicjalizacji (03, 04) | S05 | **Potwierdzone w VM:** prawdziwy libkernel 11.00 dochodzi do `main` (30 kroków, 43 numery); otwarta polityka importu bez eksportu | Więcej pracy w M3; architektura bez zmian | mały |
| Polityki z authinfo (08) | S16 | **Częściowo:** na dysku tylko authid; pełne authinfo wymaga zmiany narzędzia do dumpów (syscall 607) | Polityki z jawnych założeń w `runtime/policies/authinfo.toml` | mały |
| Harness PS5 (12) | S14 | Brak loadera payloadów na 7.00 | Testy referencyjne PS5 tylko statycznie | mały |

## Fale

| Fala | Co | Warunek wejścia |
|---|---|---|
| 0 | F2 (w orbatlas), F1 część konsolowa, F3 (S08 + S17) | — |
| 1 | **S01, S04, S15** (zasięg duży) | F1, F2, F3 |
| 2 | S11, S02, S07, S03, S18, S12 (zasięg średni); F4 powstaje w S11 | Fala 1 dla obszaru |
| 3 | S10, S06, S05, S13, S16, S14, S09 | F4 dla S10; S14 dla S13 |

S15 wymaga harnessu PS5 tylko w części dynamicznej; część statyczna (z F2) idzie w fali 1.

## Zasady

- Stan, zależności i notatki spików są w beads (epic `op-5ry`); `bd ready` pokazuje, które spiki można zacząć. Fale niżej to widok poglądowy.
- Zamknięcie spika: zmiana w rozdziale architektury albo ADR, potem `bd close <id> --reason "<co zmieniono>"`.
- Hipoteza upadła: plan B jako nowy bead z `--deps discovered-from:<id>` i aktualizacja tabeli w tym rozdziale.

- **Kod spika nie trafia do `main` (decyzja właściciela 2026-10-17, od S02).** Do `main` trafiają
  tylko: notatka w `docs/research/`, zmiana w rozdziale architektury albo ADR i eksperymenty na
  konsolę w `tests/experiments/`. Prototyp zostaje na gałęzi `spike/<klucz>` jako materiał do wglądu,
  a implementację pisze osobne zadanie milestone'u, od początku jako kod docelowy z review.
- Prototypy zmergowane przed tą decyzją (S08, S17, F3, S04, S07, S03, S09, opgpu, S20) zostają i
  przechodzą utwardzenie (tabela „Jakość kodu” w README).
- Fundamenty F1–F4 i infrastruktura testów zostają w repozytorium.
- Spike ma limit czasu. Po jego przekroczeniu zapisujemy, co wiemy, i decydujemy: przedłużyć, przyjąć
  plan B albo przyjąć ryzyko jawnie w ADR.

## Identyfikatory w beads

| Spike | Bead |
|---|---|
| F1 | `op-5ry.1` |
| F2 | `op-5ry.2` |
| F3 | `op-5ry.3` |
| F4 | `op-5ry.4` |
| S01 | `op-5ry.5` |
| S02 | `op-5ry.6` |
| S03 | `op-5ry.7` |
| S04 | `op-5ry.8` |
| S05 | `op-5ry.9` |
| S06 | `op-5ry.10` |
| S07 | `op-5ry.11` |
| S08 | `op-5ry.12` (zamknięty) |
| S08b | `op-5ry.23` |
| S19 | `op-5ry.24` |
| S09 | `op-5ry.13` |
| S10 | `op-5ry.14` |
| S11 | `op-5ry.15` |
| S12 | `op-5ry.16` |
| S13 | `op-5ry.17` |
| S14 | `op-5ry.18` |
| S15 | `op-5ry.19` |
| S16 | `op-5ry.20` |
| S17 | `op-5ry.21` |
| S18 | `op-5ry.22` |
