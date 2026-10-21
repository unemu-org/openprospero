# 12 — Testy

## Cel

Każdy kontrakt ma test, który da się uruchomić w obrazie VM jednym poleceniem, a każde zachowanie Sony
ma test referencyjny na konsoli. Testy sprawdzają zgodność zachowania, nie podobieństwo kodu.

## Decyzje

- **Dwa poziomy uruchamiania.** Na hoście jeden runner, `tests/orbis/run.py` (tylko stdlib, jak
  `tools/qemu/smoke.py`): buduje dodatki obrazu, bootuje VM, steruje nią przez konsolę szeregową i
  zbiera wynik; to on idzie do CI. W gościu testy mają docelowo postać ATF/Kyua z bazy FreeBSD;
  checki z F3 żyją na razie w runnerze i przechodzą do ATF, gdy będzie ich więcej (bead w M1).
- **Programy testowe Orbis przed M2** buduje `tests/orbis/build.py`: własny crt, `sce.ld`, `e_type`
  Sony i `PT_SCE_PROCPARAM`, bez importów. `orbis-elf.py` z orbsdk potrzebuje pełnego linku orbsdk
  (PT_INTERP, PLT, importy), czyli działającego dynlib, więc wchodzi od M2 (F3).
- **Eksperymenty F1 to ten sam plik ELF payloadu na konsoli i w VM.** Payload budujemy dokładnie
  regułami ps4-abi (`tests/orbis/build.py` daje bajtowo ten sam plik co `ps4-abi run --no-send`).
  W VM uruchamia go `exp-loader`; konwencja rejestrów BinLoadera na wejściu payloadu jest dziś
  założeniem i czeka na pomiar na PS4.
- **Testy różnicowe względem konsoli** przez `ps4-abi-console-run`: payload wysłany do GoldHEN
  BinLoader (port 9090), wynik z klogu (port 3232), zapisany ze znacznikami commitu i firmware.
  Ten sam plik C daje wynik na konsoli i w OpenProspero; porównujemy teksty.
- **Wyrocznia loadera:** unemups4 ładuje ten sam moduł; porównujemy relokacje, symbole, TLS i
  kolejność inicjalizacji.
- **Wyrocznie GPU:** zrzuty PM4 z konsoli i interpreter GCN z unemups4; korpus mesa-ps4 i VK-GL-CTS.

| Poziom | Co | Gdzie |
|---|---|---|
| Unit | Konwersje, dekodery, generator kontraktów | Host |
| ABI | Syscalle, TLS, sygnały, loader, dynlib | Obraz VM: TCG na Macu, KVM w CI |
| Integracja | Procesy, IPC, usługi, GPU | KVM na Legionie; GPU także Mac |
| Referencja | Zgodność z konsolą | PS4 11.00 (harness istnieje), PS5 7.00 (S14) |

## Bramka pełna i wybór testów

**Przed każdym merge obowiązkowo uruchamiamy `tools/check.sh all`.** Częściowy przebieg służy
wyłącznie pracy nad zmianą; jego sukces nie zastępuje pełnej bramki.

`tests/orbis/run.py --only ipmi`, `--only ipmi_client.c`, `--only 594` lub `--only dynlib_load_prx`
wybierają grupę, obraz albo rekord kontraktu (numer lub nazwa). Flagę można powtarzać; runner
rozszerza wybór o przygotowanie sesji i zależności wyroczni. `tools/check.sh orbis --only 594`
sprawdza przypięcia i kontrakty, buduje przyrostowo, tworzy jeden obraz z testami i uruchamia
wybrane grupy. Raport jest oznaczony `PARTIAL`, bez dodatkowego bootu smoke.
`tools/check.sh kernel` uruchamia tylko przypięcia, kontrakty i build kernela, bez obrazu,
smoke i testów Orbis; również raportuje `PARTIAL`.

Kody wyjścia runnera i bramki: `5` oznacza sukces częściowego przebiegu (`run.py --only`,
`check.sh orbis --only` lub `check.sh kernel`), a `1` niepowodzenie także przy częściowym
przebiegu. Tylko `check.sh all` (także domyślne wywołanie), bez wyboru testów i na przypiętych
źródłach, może zwrócić `0` po wykonaniu całej bramki. Kolejność pierwszeństwa w `check.sh`:
`129/130/143` dla HUP/INT/TERM, `3` dla zajętego obrazu, `1` dla niepowodzenia, `4` dla
`UNPINNED`, `5` dla częściowego sukcesu. Przy udanym częściowym przebiegu z `OP_PIN_OVERRIDE=1`
raport to `PARTIAL UNPINNED`, a kod to `4`: brak zaufania do przypięć źródeł ma pierwszeństwo
przed częściowym sukcesem jako ostrożniejszy status niezerowy. Pełny `run.py` i
`run.py --prepare-only` nadal zwracają `0` po sukcesie.

Pełny runner nadal wymaga, żeby przeszedł nazwany check **każdego żywego rekordu**. Częściowy
sprawdza tylko rekordy grup objętych wyborem, zapisuje w `coverage.json` listy `evaluated`,
`not_evaluated` i `unmet` oraz `full=false`; nie raportuje pełnego pokrycia. Nieznany lub
nieuruchamialny wybór jest błędem. Grupy i zależności: `tests/orbis/run.py`, pomiary:
[gate-speed](../research/gate-speed.md).

Polecenia i ich ramki trafiają przez `IMAGE_EXTRA` do obrazu przed jego jedynym buildem. Host
wpisuje krótkie `f3 <nr>`; komendy są wykonywane w tej samej powłoce logowania na pty, z nowym
nonce dla sesji. COM2 pozostaje jedynym źródłem wyników, konsola nadal wykrywa panikę, a granice
i integralność wycinków dmesg są sprawdzane tak jak wcześniej. `profile.json` zapisuje fazy,
każdy krok i moment oceny każdego checka; `check.sh` zapisuje czasy etapów w `timings.tsv`.

## Prawda o semantyce shaderów

Źródłem prawdy o semantyce instrukcji GCN jest PS4, nie żaden emulator ani interpreter. Harness
konsolowy (F1) uruchamia na PS4 małe compute shadery GCN przez GNM: przypadek testowy to kod programu,
początkowe rejestry i pamięć oraz wynik zapisany z konsoli. Ten sam plik przypadku odtwarza interpreter
GCN (`graphics/gcn`) i rekompilator GCN → SPIR-V na hoście; oba muszą dać wynik z konsoli. Do czasu
pomiaru na konsoli oczekiwane wyniki pochodzą z przewodnika ISA Sea Islands i są oznaczone jako
niepotwierdzone; niejasności przewodnika trafiają na listę pytań do konsoli. Interpreter unemups4 służy
tylko jako materiał do review.

## Wiarygodność TCG

Testy ABI w TCG są miarodajne dla SSE4a (`extrq`, `insertq`, `movntss`, `movntsd`) w przypadkach
zdefiniowanych przez AMD; kod Sony 11.00 i 7.00 używa tylko takich (S19). Testy, które zależą od
trybu misaligned SSE (MXCSR.MM, bit 17), od niezdefiniowanych wyników SSE4a albo od #GP przy zapisie
zarezerwowanych bitów MXCSR, idą tylko na KVM: TCG przyjmuje MM bez błędu i go ignoruje. Kod Sony sam
nie włącza MM; początkowa wartość MXCSR na konsoli czeka na pomiar.

## Czego nie robimy

- Nie mierzymy postępu liczbą syscalli. Metryki: pokrycie kontraktów testami, etap startu procesu,
  pokrycie zależności usług, luki instrukcji CPU.
- Nie uzależniamy testów od działającego GUI.

## Niewiadome

- Harness PS5: S14 (`op-5ry.18`).

## Źródła

- ps4-abi-console-run `docs/console-experiments.md`; orbsdk `tools/orbis-elf.py`.
- ps4-mesa-docs `cts.md`; unemups4 `tools/ps4-gnm-scrape`.
